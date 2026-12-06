//! `cld daemon`: single process, a watcher thread (notify/inotify), a signal thread (sigwait) and
//! the main loop. Cycle every 60 s, and shortly after a watched change or a push (debounced).

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use notify::{RecursiveMode, Watcher};

use crate::aggregate::AggCache;
use crate::db;
use crate::notify as notes;
use crate::paths::Paths;
use crate::pipeline::{self, Core, IngestPlan};
use crate::util;

enum Msg {
    Transcript(PathBuf),
    Source,
    Rescan,
    Trigger,
    Stop,
}

const TICK: Duration = Duration::from_secs(60);
const DEBOUNCE: Duration = Duration::from_secs(2);
const MIN_GAP: Duration = Duration::from_secs(10);
const FULL_RESCAN: Duration = Duration::from_secs(600);

fn signal_set() -> libc::sigset_t {
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGUSR1] {
            libc::sigaddset(&mut set, s);
        }
        set
    }
}

/// Block the handled signals in the calling thread (inherited by threads spawned afterwards).
pub fn block_signals() {
    let set = signal_set();
    unsafe {
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }
}

fn spawn_signal_thread(tx: Sender<Msg>) {
    std::thread::Builder::new()
        .name("signals".into())
        .spawn(move || loop {
            let set = signal_set();
            let mut sig: libc::c_int = 0;
            let r = unsafe { libc::sigwait(&set, &mut sig) };
            if r != 0 {
                continue;
            }
            let msg = if sig == libc::SIGUSR1 { Msg::Trigger } else { Msg::Stop };
            let stop = matches!(msg, Msg::Stop);
            if tx.send(msg).is_err() || stop {
                break;
            }
        })
        .ok();
}

fn make_watcher(tx: Sender<Msg>, projects: PathBuf, desktop: PathBuf) -> Option<notify::RecommendedWatcher> {
    let proj = projects.clone();
    let desk = desktop.clone();
    let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else {
            let _ = tx.send(Msg::Rescan);
            return;
        };
        if ev.need_rescan() {
            let _ = tx.send(Msg::Rescan);
            return;
        }
        if matches!(ev.kind, notify::EventKind::Access(_)) {
            return;
        }
        for p in ev.paths {
            if p.starts_with(&proj) {
                if p.extension().map(|e| e == "jsonl").unwrap_or(false) {
                    let _ = tx.send(Msg::Transcript(p));
                } else if matches!(ev.kind, notify::EventKind::Create(notify::event::CreateKind::Folder)) {
                    let _ = tx.send(Msg::Rescan);
                }
            } else if p.parent() == Some(desk.as_path()) && p.file_name().map(|n| n == "plan-usage-history.json").unwrap_or(false) {
                let _ = tx.send(Msg::Source);
            }
        }
    })
    .ok()?;
    if projects.is_dir() {
        if let Err(e) = w.watch(&projects, RecursiveMode::Recursive) {
            crate::log_warn!("watch projects: {e}");
        }
    }
    if desktop.is_dir() {
        if let Err(e) = w.watch(&desktop, RecursiveMode::NonRecursive) {
            crate::log_warn!("watch desktop dir: {e}");
        }
    }
    Some(w)
}

pub fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("VmRSS:")).and_then(|l| l.split_whitespace().nth(1)?.parse().ok()))
        .unwrap_or(0)
}

fn trim_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::malloc_trim(0);
    }
}

fn config_sig(paths: &Paths) -> Option<(i64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(paths.config_file()).ok().map(|m| (m.mtime_nsec() + m.mtime() * 1_000_000_000, m.size()))
}

pub struct DaemonOpts {
    /// Stop after this many cycles (tests and the real-data run).
    pub max_cycles: Option<u64>,
}

struct State {
    agg: AggCache,
    last_full: Option<Instant>,
    last_sessions: Option<Instant>,
    cycles: u64,
    cfg_sig: Option<(i64, u64)>,
}

/// One daemon cycle.
fn cycle(core: &mut Core, st: &mut State, pending: &mut BTreeSet<PathBuf>, rescan: bool) -> Result<()> {
    let t0 = Instant::now();
    let sig = config_sig(&core.paths);
    if sig != st.cfg_sig {
        core.reload_config();
        st.cfg_sig = sig;
        st.agg.valid = false;
    }
    let full = rescan || st.last_full.map(|t| t.elapsed() >= FULL_RESCAN).unwrap_or(true);
    let initial = !pipeline::initial_import_done(&core.conn);
    let plan = IngestPlan {
        transcripts: if full {
            Some(Vec::new())
        } else if !pending.is_empty() {
            Some(pending.iter().cloned().collect())
        } else {
            None
        },
        desktop_sessions: st.last_sessions.map(|t| t.elapsed() >= FULL_RESCAN).unwrap_or(true),
        force: false,
    };
    pending.clear();
    let mut last_write = Instant::now();
    let rep = {
        let c: &Core = core;
        pipeline::ingest(c, &plan, &mut |_, _| {
            if initial && last_write.elapsed() >= Duration::from_secs(2) {
                if let Ok(d) = pipeline::progress_dashboard(c, util::now(), true) {
                    let _ = pipeline::write_dashboard(&c.paths, &d);
                }
                last_write = Instant::now();
            }
        })
    };
    if full {
        st.last_full = Some(Instant::now());
    }
    if plan.desktop_sessions {
        st.last_sessions = Some(Instant::now());
    }
    let t_ingest = t0.elapsed();
    let now = util::now();
    let mut dirty = rep.transcripts.min_ts;
    if let Some(d) = db::kv_i64(&core.conn, "agg_dirty_from") {
        dirty = Some(dirty.map_or(d, |x: i64| x.min(d)));
        let _ = db::kv_del(&core.conn, "agg_dirty_from");
    }
    let from = core.history_from(now);
    st.agg.refresh(&core.conn, from, now, dirty)?;
    let mut cyc = pipeline::compute(core, now, &st.agg, true)?;
    // A limit reset seen on the meter spends the matching declared grant: compute again so
    // that the dashboard written below no longer proposes it.
    if cyc.engine_err.is_none() && pipeline::record_limit_resets(&core.conn, &cyc.output).unwrap_or(0) > 0 {
        cyc = pipeline::compute(core, now, &st.agg, true)?;
    }
    pipeline::write_dashboard(&core.paths, &cyc.dashboard)?;
    if cyc.engine_err.is_none() {
        let _ = pipeline::log_forecasts(&core.conn, now, &cyc.output);
        pipeline::maybe_tune(&core.conn, now, &cyc.input, &cyc.output);
    }
    if !initial && pipeline::initial_import_done(&core.conn) {
        let n = notes::evaluate(&core.conn, &core.cfg, now, &cyc.input, &cyc.output, &cyc.dashboard);
        if let Err(e) = notes::dispatch(&core.conn, &core.cfg, now, &n) {
            crate::log_warn!("notify: {e:#}");
        }
    }
    db::kv_set(&core.conn, "daemon.last_cycle", &now.to_string())?;
    st.cycles += 1;
    trim_heap();
    if initial || st.cycles <= 2 || t0.elapsed() > Duration::from_secs(2) {
        crate::log_info!(
            "cycle {}: ingest {:.2}s ({} files read, {} lines, {} rows), total {:.2}s, rss {} kB",
            st.cycles,
            t_ingest.as_secs_f64(),
            rep.transcripts.files_read,
            rep.transcripts.lines,
            rep.transcripts.rows_changed,
            t0.elapsed().as_secs_f64(),
            rss_kb()
        );
    }
    Ok(())
}

pub fn run(paths: &Paths, opts: DaemonOpts) -> Result<()> {
    block_signals();
    std::fs::create_dir_all(&paths.state_dir)?;
    if let Some(pid) = pipeline::daemon_pid(paths) {
        if pid as u32 != std::process::id() {
            bail!("un collecteur tourne déjà (pid {pid})");
        }
    }
    util::write_atomic(&paths.pid(), std::process::id().to_string().as_bytes())?;
    let res = run_inner(paths, opts);
    let _ = std::fs::remove_file(paths.pid());
    crate::log_info!("daemon stopped");
    res
}

fn run_inner(paths: &Paths, opts: DaemonOpts) -> Result<()> {
    let mut core = Core::open(paths)?;
    let (tx, rx) = mpsc::channel::<Msg>();
    spawn_signal_thread(tx.clone());
    let mut watcher = make_watcher(tx.clone(), core.cfg.projects_dir(), core.cfg.desktop_dir());
    let mut watching_projects = core.cfg.projects_dir().is_dir();
    crate::log_info!("daemon started (pid {})", std::process::id());
    let mut st = State { agg: AggCache::default(), last_full: None, last_sessions: None, cycles: 0, cfg_sig: config_sig(paths) };
    let mut pending: BTreeSet<PathBuf> = BTreeSet::new();
    let mut rescan = false;
    let mut next_tick = Instant::now();
    let mut due: Option<Instant> = None;
    let mut last_cycle: Option<Instant> = None;
    let wake_at = |next_tick: Instant, due: Option<Instant>, last_cycle: Option<Instant>| {
        let mut wake = next_tick;
        if let Some(d) = due {
            let earliest = last_cycle.map(|l| l + MIN_GAP).unwrap_or(d);
            wake = wake.min(d.max(earliest));
        }
        wake
    };
    loop {
        let timeout = wake_at(next_tick, due, last_cycle).saturating_duration_since(Instant::now());
        match rx.recv_timeout(timeout) {
            Ok(Msg::Transcript(p)) => {
                if pending.len() < 10_000 {
                    pending.insert(p);
                } else {
                    rescan = true;
                }
                due.get_or_insert(Instant::now() + DEBOUNCE);
            }
            Ok(Msg::Source) => {
                due.get_or_insert(Instant::now() + DEBOUNCE);
            }
            Ok(Msg::Rescan) => {
                rescan = true;
                due.get_or_insert(Instant::now() + DEBOUNCE);
            }
            Ok(Msg::Trigger) => {
                let soon = Instant::now() + Duration::from_millis(300);
                due = Some(due.map_or(soon, |d| d.min(soon)));
            }
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if Instant::now() < wake_at(next_tick, due, last_cycle) {
            continue;
        }
        if let Err(e) = cycle(&mut core, &mut st, &mut pending, rescan) {
            crate::log_warn!("cycle failed: {e:#}");
            let _ = db::insert_event(&core.conn, util::now(), "error", &serde_json::json!({"where": "cycle", "message": format!("{e:#}")}), None);
        }
        rescan = false;
        due = None;
        last_cycle = Some(Instant::now());
        next_tick = Instant::now() + TICK;
        // The projects tree may appear later (fresh install): start watching it.
        if !watching_projects && core.cfg.projects_dir().is_dir() {
            watcher = make_watcher(tx.clone(), core.cfg.projects_dir(), core.cfg.desktop_dir());
            watching_projects = true;
        }
        if let Some(m) = opts.max_cycles {
            if st.cycles >= m {
                break;
            }
        }
    }
    drop(watcher);
    Ok(())
}

/// Ask a running daemon for an immediate cycle. Returns false when no daemon runs.
pub fn poke(paths: &Paths) -> bool {
    match pipeline::daemon_pid(paths) {
        Some(pid) => unsafe { libc::kill(pid, libc::SIGUSR1) == 0 },
        None => false,
    }
}

pub fn is_running(paths: &Paths) -> bool {
    pipeline::daemon_pid(paths).is_some()
}
