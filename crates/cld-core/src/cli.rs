//! Command-line interface of `cld`.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use cld_engine::{tr, trs};
use rusqlite::types::ValueRef;

use crate::aggregate::AggCache;
use crate::api;
use crate::config::{self, Config};
use crate::daemon;
use crate::db;
use crate::model::*;
use crate::paths::Paths;
use crate::pipeline::{self, Core, CycleResult, IngestPlan};
use crate::report;
use crate::sources;
use crate::util;

#[derive(Parser)]
#[command(name = "cld", version, about = "Cadence : suivi et prévision du quota Claude")]
pub struct Cli {
    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// Collector daemon (systemd user service on Linux, LaunchAgent on macOS).
    Daemon {
        /// Stop after N cycles (diagnostics).
        #[arg(long)]
        cycles: Option<u64>,
    },
    /// Read one usage push (JSON) on stdin from the Claude mod.
    IngestUsage,
    /// JSON API.
    Api {
        #[command(subcommand)]
        method: ApiCmd,
    },
    /// Three human lines.
    Status,
    /// What /quota shows.
    Report {
        #[arg(long, default_value = "text")]
        format: String,
    },
    /// One line for prompts and status bars.
    Statusline,
    /// Diagnostics.
    Doctor,
    /// Claude Code hooks.
    Hook {
        #[command(subcommand)]
        hook: HookCmd,
    },
    /// Run a cycle now (asks the daemon when it runs).
    Refresh,
    /// Import a source: transcripts, desktop-history, cli-cache, statusline, desktop-sessions, claude-switch, all.
    Import { source: String },
    /// Recompute costs after a price change.
    Recost,
    /// Forecast accuracy on the recorded history.
    Backtest,
    /// Developer helpers.
    Debug {
        #[command(subcommand)]
        what: DebugCmd,
    },
    /// Export the database tables.
    Export {
        #[arg(long, default_value = "csv")]
        format: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Start the Cadence window (detached).
    OpenApp,
    /// Install the latest release from GitHub when it is newer than this one.
    Update {
        /// Only compare the installed and the latest version.
        #[arg(long)]
        check: bool,
        /// Turn the daily automatic update back on.
        #[arg(long, conflicts_with_all = ["check", "disable_auto"])]
        enable_auto: bool,
        /// Turn the daily automatic update off (`cld update` keeps working).
        #[arg(long, conflicts_with = "check")]
        disable_auto: bool,
    },
    /// Check a release's SHA256SUMS against its minisign signature (used by the updater).
    #[command(hide = true)]
    VerifyRelease {
        /// The signed file (SHA256SUMS).
        file: PathBuf,
        /// Its signature (SHA256SUMS.minisig).
        signature: PathBuf,
        /// The release it must belong to: the signature's trusted comment is "cadence vVERSION".
        #[arg(long)]
        version: String,
    },
}

#[derive(Subcommand)]
pub enum HookCmd {
    SessionStart,
}

#[derive(Subcommand)]
pub enum DebugCmd {
    /// Dump the engine input as JSON.
    EngineInput,
}

#[derive(Args, Clone)]
pub struct Range {
    #[arg(long)]
    from: Option<i64>,
    #[arg(long)]
    to: Option<i64>,
}

impl Range {
    fn resolve(&self, now: i64) -> (i64, i64) {
        let to = self.to.unwrap_or(now + 1);
        let from = self.from.unwrap_or(to - 7 * 86_400);
        (from, to)
    }
}

#[derive(Subcommand)]
pub enum ApiCmd {
    Dashboard,
    Breakdown {
        #[command(flatten)]
        range: Range,
        #[arg(long, default_value = "family")]
        by: String,
        #[arg(long)]
        limit: Option<usize>,
    },
    Timeline {
        #[command(flatten)]
        range: Range,
        #[arg(long, default_value = "hour")]
        bucket: String,
    },
    Sessions {
        #[command(flatten)]
        range: Range,
        #[arg(long, default_value = "pts")]
        sort: String,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    Heatmap {
        #[arg(long, default_value_t = 8)]
        weeks: u32,
    },
    Tokens {
        #[command(flatten)]
        range: Range,
    },
    ForecastLog {
        #[arg(long, default_value = "weekly_all")]
        meter: String,
        #[arg(long)]
        window_end: i64,
    },
    Doctor,
    ConfigGet,
    ConfigSet {
        key: String,
        value: String,
    },
    CalendarList,
    CalendarAdd {
        #[arg(long)]
        from: i64,
        #[arg(long)]
        to: i64,
        #[arg(long)]
        regime: String,
        #[arg(long, default_value = "")]
        label: String,
    },
    CalendarRemove {
        id: i64,
    },
    /// Day modes of the current and the next window.
    DayList,
    /// Mark a day as "intense" (à fond), "away" (absent) or back to "normal".
    DaySet {
        /// Local date of the day, YYYY-MM-DD.
        #[arg(long)]
        date: String,
        #[arg(long)]
        mode: String,
    },
    /// Limit resets you hold ("Reset for free" in Claude's usage settings)
    ResetList,
    /// Declare a limit reset you were granted
    ResetAdd {
        /// "weekly" (the whole week back to zero) or a model whose share it gives back: "fable".
        #[arg(long)]
        kind: String,
        /// When it expires: unix seconds, "YYYY-MM-DD" (end of that day) or "YYYY-MM-DD HH:MM".
        #[arg(long)]
        expires: Option<String>,
        #[arg(long, default_value_t = 1)]
        count: u32,
    },
    ResetRemove {
        id: i64,
    },
    /// Plan a reset on a day (the plan of the week then counts it), or clear the plan
    ResetPlan {
        id: i64,
        /// Local date of the day, YYYY-MM-DD.
        #[arg(long)]
        date: Option<String>,
        /// Forget the planned day.
        #[arg(long)]
        clear: bool,
    },
    /// Mark a reset as used (Cadence does it by itself when it sees the meter fall)
    ResetUse {
        id: i64,
        /// Make it usable again.
        #[arg(long)]
        undo: bool,
    },
}

// ---------------------------------------------------------------------------------------------

/// One pass of the pipeline outside the daemon: ingest (when no daemon runs), then compute.
pub fn oneshot(paths: &Paths) -> Result<(Core, CycleResult)> {
    let core = Core::open(paths)?;
    let running = daemon::is_running(paths);
    if !running {
        let first = !pipeline::initial_import_done(&core.conn);
        let rep = pipeline::ingest(&core, &IngestPlan::full(), &mut |d, t| {
            if first && (d % 100 == 0 || d == t) {
                eprint!("{}", tr!("\rimport initial : {d}/{t} fichiers", "\rinitial import: {d}/{t} files"));
            }
        });
        if first {
            eprintln!();
        }
        let _ = rep;
    }
    let now = util::now();
    let mut agg = AggCache::default();
    agg.refresh(&core.conn, core.history_from(now), now, None)?;
    let cyc = pipeline::compute(&core, now, &agg, running)?;
    Ok((core, cyc))
}

fn print_json<T: serde::Serialize>(v: &T) -> Result<()> {
    let mut out = std::io::stdout().lock();
    serde_json::to_writer(&mut out, v)?;
    writeln!(out)?;
    Ok(())
}

pub fn api_error(code: &str, message: &str) -> i32 {
    let v = serde_json::json!({"error": {"code": code, "message": message}});
    println!("{v}");
    1
}

pub fn run_api(paths: &Paths, m: ApiCmd) -> Result<()> {
    let now = util::now();
    match m {
        ApiCmd::Dashboard => {
            let (core, cyc) = oneshot(paths)?;
            if !daemon::is_running(paths) {
                let _ = pipeline::write_dashboard(&core.paths, &cyc.dashboard);
                let _ = pipeline::log_forecasts(&core.conn, now, &cyc.output);
                let _ = pipeline::record_limit_resets(&core.conn, &cyc.output);
            }
            print_json(&cyc.dashboard)
        }
        ApiCmd::Breakdown { range, by, limit } => {
            let core = Core::open(paths)?;
            let (f, t) = range.resolve(now);
            print_json(&api::breakdown(&core, f, t, &by, limit)?)
        }
        ApiCmd::Timeline { range, bucket } => {
            let core = Core::open(paths)?;
            let (f, t) = range.resolve(now);
            if t - f > 800 * 86_400 {
                bail!(trs!("intervalle trop long", "range too long"));
            }
            print_json(&api::timeline(&core, f, t, &bucket)?)
        }
        ApiCmd::Sessions { range, sort, limit } => {
            let core = Core::open(paths)?;
            let (f, t) = range.resolve(now);
            print_json(&api::sessions(&core, f, t, &sort, limit)?)
        }
        ApiCmd::Heatmap { weeks } => print_json(&api::heatmap(&Core::open(paths)?, now, weeks)?),
        ApiCmd::Tokens { range } => {
            let core = Core::open(paths)?;
            let (f, t) = range.resolve(now);
            print_json(&api::tokens(&core, f, t)?)
        }
        ApiCmd::ForecastLog { meter, window_end } => print_json(&api::forecast_log(&Core::open(paths)?, now, &meter, window_end)?),
        ApiCmd::Doctor => print_json(&doctor(paths)?),
        ApiCmd::ConfigGet => print_json(&Config::load(paths)?.to_json()),
        ApiCmd::ConfigSet { key, value } => {
            let c = config::set_key(paths, &key, &value)?;
            daemon::poke(paths);
            print_json(&c.to_json())
        }
        ApiCmd::CalendarList => print_json(&CalendarList { rows: pipeline::calendar_rows(&Core::open(paths)?.conn)? }),
        ApiCmd::CalendarAdd { from, to, regime, label } => {
            let r = api::calendar_add(&Core::open(paths)?, from, to, &regime, &label)?;
            daemon::poke(paths);
            print_json(&r)
        }
        ApiCmd::CalendarRemove { id } => {
            let r = api::calendar_remove(&Core::open(paths)?, id)?;
            daemon::poke(paths);
            print_json(&r)
        }
        ApiCmd::ResetList => print_json(&api::reset_list(&Core::open(paths)?, now)?),
        ApiCmd::ResetAdd { kind, expires, count } => {
            let r = api::reset_add(&Core::open(paths)?, &kind, expires.as_deref(), count, now)?;
            daemon::poke(paths);
            print_json(&r)
        }
        ApiCmd::ResetRemove { id } => {
            let r = api::reset_remove(&Core::open(paths)?, id, now)?;
            daemon::poke(paths);
            print_json(&r)
        }
        ApiCmd::ResetPlan { id, date, clear } => {
            // `--date none` clears too: the app passes every argument as `--key value`
            let day = match (date.as_deref().map(str::trim), clear) {
                (_, true) | (Some("none"), _) => None,
                (Some(d), false) if !d.is_empty() => Some(d.to_string()),
                _ => anyhow::bail!(trs!("donne --date AAAA-MM-JJ, ou --clear pour ne plus le prévoir", "give --date YYYY-MM-DD, or --clear to stop planning it")),
            };
            let r = api::reset_plan(&Core::open(paths)?, id, day.as_deref(), now)?;
            daemon::poke(paths);
            print_json(&r)
        }
        ApiCmd::ResetUse { id, undo } => {
            let r = api::reset_use(&Core::open(paths)?, id, undo, now)?;
            daemon::poke(paths);
            print_json(&r)
        }
        ApiCmd::DayList => print_json(&api::day_list(&Core::open(paths)?, now)?),
        ApiCmd::DaySet { date, mode } => {
            let r = api::day_set(&Core::open(paths)?, &date, &mode)?;
            // the daemon recomputes at once; without it the next `api dashboard` does
            daemon::poke(paths);
            print_json(&r)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Doctor
// ---------------------------------------------------------------------------------------------

fn find_named(dir: &std::path::Path, needle: &str, depth: u32) -> bool {
    if depth == 0 {
        return false;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.contains(needle) {
            return true;
        }
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) && find_named(&e.path(), needle, depth - 1) {
            return true;
        }
    }
    false
}

pub fn doctor(paths: &Paths) -> Result<Doctor> {
    let core = Core::open(paths)?;
    let now = util::now();
    let conn = &core.conn;
    let cfg = &core.cfg;
    let mut checks = Vec::new();
    let mut add = |id: &str, ok: bool, title: &str, detail: String, fix: &str| {
        checks.push(Check { id: id.into(), ok, title: title.into(), detail, fix: if ok || fix.is_empty() { None } else { Some(fix.into()) } })
    };
    let age = |ts: i64| if ts <= 0 { trs!("jamais", "never").to_string() } else { tr!("il y a {}", "{} ago", util::fmt_duration_fr(now - ts)) };
    let qc: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0)).unwrap_or_else(|e| e.to_string());
    let (events, sessions): (i64, i64) = conn.query_row("SELECT (SELECT COUNT(*) FROM usage_event), (SELECT COUNT(*) FROM session)", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
    add(
        "database",
        qc == "ok",
        trs!("Base de données", "Database"),
        tr!(
            "{} · {:.1} Mo · {} requêtes, {} sessions · intégrité {qc}",
            "{} · {:.1} MB · {} requests, {} sessions · integrity {qc}",
            paths.db().display(),
            db::db_bytes(&paths.db()) as f64 / 1e6,
            events,
            sessions
        ),
        trs!(
            "Sauvegarder puis supprimer la base : elle sera reconstruite depuis les fichiers locaux (l'historique de plus de 30 jours serait perdu).",
            "Back up then delete the database: it will be rebuilt from the local files (history older than 30 days would be lost)."
        ),
    );
    let running = daemon::is_running(paths);
    let last_cycle = db::kv_i64(conn, "daemon.last_cycle").unwrap_or(0);
    add(
        "daemon",
        running,
        trs!("Collecteur", "Collector"),
        if running { tr!("actif, dernier cycle {}", "running, last cycle {}", age(last_cycle)) } else { tr!("arrêté (dernier cycle {})", "stopped (last cycle {})", age(last_cycle)) },
        &crate::platform::service_enable_hint(),
    );
    let prog: InitialImport = db::kv_json(conn, "import.progress").unwrap_or_default();
    let done = pipeline::initial_import_done(conn);
    add(
        "initial_import",
        done,
        trs!("Import initial", "Initial import"),
        if done {
            tr!("terminé ({} fichiers)", "done ({} files)", prog.files_total)
        } else {
            tr!("en cours : {} / {} fichiers", "in progress: {} / {} files", prog.files_done, prog.files_total)
        },
        trs!("Patienter : l'import se termine en moins d'une minute, ou lancer « cld import transcripts ».", "Wait: the import finishes in under a minute, or run \"cld import transcripts\"."),
    );
    let files: i64 = conn.query_row("SELECT COUNT(*) FROM ingest_file", [], |r| r.get(0))?;
    let last_ev: i64 = conn.query_row("SELECT COALESCE(MAX(ts), 0) FROM usage_event", [], |r| r.get(0))?;
    add(
        "transcripts",
        cfg.projects_dir().is_dir(),
        trs!("Transcriptions Claude Code", "Claude Code transcripts"),
        tr!("{} · {files} fichiers suivis · dernière requête {}", "{} · {files} files tracked · last request {}", cfg.projects_dir().display(), age(last_ev)),
        trs!("Vérifier claude_dir dans la configuration.", "Check claude_dir in the configuration."),
    );
    let src_last = |s: &str| -> i64 { conn.query_row("SELECT COALESCE(MAX(ts), 0) FROM quota_sample WHERE source = ?1", [s], |r| r.get(0)).unwrap_or(0) };
    let dh = src_last("desktop_history");
    add(
        "desktop_history",
        cfg.desktop_history().exists(),
        trs!("Historique Claude Desktop", "Claude Desktop history"),
        tr!("dernier relevé {} (entier, toutes les 15 min quand Desktop tourne)", "last reading {} (whole numbers, every 15 min while Desktop runs)", age(dh)),
        trs!("Ouvrir Claude Desktop connecté au compte : il écrit plan-usage-history.json.", "Open Claude Desktop signed in to the account: it writes plan-usage-history.json."),
    );
    let m = src_last("mod").max(src_last("mod_idle"));
    let installed = find_named(&cfg.claude_dir().join("plugins"), "cld-help", 4);
    add(
        "mod",
        m > 0 && now - m < 86_400,
        trs!("Module Claude (mesures en direct)", "Claude plugin (live readings)"),
        tr!(
            "dernière mesure {} · module {}",
            "last reading {} · plugin {}",
            age(m),
            if installed { trs!("trouvé dans ~/.claude/plugins", "found in ~/.claude/plugins") } else { trs!("introuvable", "not found") }
        ),
        trs!(
            "Installer le module : packaging/install.sh (ou claude plugin install cld-help@cadence --scope user), puis ouvrir une session Claude.",
            "Install the plugin: packaging/install.sh (or claude plugin install cld-help@cadence --scope user), then open a Claude session."
        ),
    );
    // Scoped meters (Fable): only the mod's look at the host's usage card carries them. One that
    // was seen before and has gone quiet is a capture problem, whatever the other sources say.
    let scoped: Vec<(String, i64)> = conn
        .prepare("SELECT meter, MAX(ts) FROM quota_sample WHERE meter LIKE 'weekly_scoped:%' GROUP BY meter")
        .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map(|rows| rows.flatten().collect()))
        .unwrap_or_default();
    let probe: Option<(i64, String, String)> = db::kv_get(conn, "src.push.mod.windows").and_then(|v| {
        let mut it = v.splitn(3, '\t');
        Some((it.next()?.parse().ok()?, it.next()?.to_string(), it.next().unwrap_or("").to_string()))
    });
    for (meter, last) in scoped {
        let name = util::meter_label(&meter);
        let why = match &probe {
            Some((_, st, _)) if st == "ok" => trs!("le module les reçoit à nouveau", "the plugin receives them again").to_string(),
            Some((ts, st, err)) if st == "error" => tr!(
                "le module n'a pas pu lire la carte d'usage de Claude {} ({})",
                "the plugin could not read Claude's usage card {} ({})",
                age(*ts),
                if err.is_empty() { trs!("raison inconnue", "unknown reason") } else { err.as_str() }
            ),
            Some((ts, _, _)) => tr!("la carte d'usage de Claude ne contenait aucun compteur nommé {}", "Claude's usage card contained no named meter {}", age(*ts)),
            None => trs!("le module installé est une ancienne version qui abandonne après un premier échec", "the installed plugin is an old version that gives up after a first failure").to_string(),
        };
        let fresh = last > 0 && now - last < 86_400;
        add(
            "scoped_meter",
            fresh,
            &name,
            if fresh { tr!("dernier relevé {}", "last reading {}", age(last)) } else { tr!("dernier relevé {} · {why}", "last reading {} · {why}", age(last)) },
            trs!(
                "Relancer packaging/install.sh puis /reload-plugins dans Claude (ou rouvrir la session) : le module relit la carte d'usage à chaque mesure.",
                "Run packaging/install.sh again then /reload-plugins in Claude (or reopen the session): the plugin rereads the usage card at each measurement."
            ),
        );
    }
    let org = core.org();
    let plan = pipeline::current_plan(&core);
    add(
        "account",
        org.is_some() && !plan.is_empty(),
        trs!("Compte", "Account"),
        tr!(
            "organisation {} · forfait {}",
            "organization {} · plan {}",
            org.unwrap_or_else(|| trs!("inconnue", "unknown").into()),
            if plan.is_empty() { trs!("inconnu", "unknown").into() } else { plan }
        ),
        trs!("Se connecter dans Claude Code (~/.claude.json) ou fixer « plan » dans la configuration.", "Sign in to Claude Code (~/.claude.json) or set \"plan\" in the configuration."),
    );
    let last_q: i64 = conn.query_row("SELECT COALESCE(MAX(ts), 0) FROM quota_sample", [], |r| r.get(0))?;
    add(
        "freshness",
        now - last_q < 3 * 3600,
        trs!("Fraîcheur des relevés", "Freshness of readings"),
        tr!("dernier relevé de quota {}", "last quota reading {}", age(last_q)),
        trs!("Ouvrir Claude Desktop ou une session Claude avec le module.", "Open Claude Desktop or a Claude session with the plugin."),
    );
    let (has_ns, notifier) = crate::notify::notifier();
    add(
        "notifications",
        has_ns,
        trs!("Notifications", "Notifications"),
        tr!(
            "{notifier} {} · envoi {}",
            "{notifier} {} · sending {}",
            if has_ns { trs!("disponible", "available") } else { trs!("introuvable", "not found") },
            if cfg.desktop_notifications_enabled() { trs!("activé", "on") } else { trs!("désactivé", "off") }
        ),
        if cfg!(target_os = "macos") {
            trs!(
                "osascript fait partie de macOS ; autoriser les notifications de « Éditeur de script » dans Réglages Système > Notifications.",
                "osascript is part of macOS; allow notifications from \"Script Editor\" in System Settings > Notifications."
            )
        } else {
            trs!("Installer libnotify (notify-send).", "Install libnotify (notify-send).")
        },
    );
    add(
        "hook",
        true,
        trs!("Informer Claude du quota", "Tell Claude about the quota"),
        if cfg.inform_claude { trs!("activé (hook SessionStart)", "on (SessionStart hook)").into() } else { trs!("désactivé", "off").into() },
        "",
    );
    let up = crate::update::status(paths, now);
    add("updates", up.ok, trs!("Mises à jour automatiques", "Automatic updates"), up.detail, &up.fix);
    Ok(Doctor { checks })
}

// ---------------------------------------------------------------------------------------------
// Other commands
// ---------------------------------------------------------------------------------------------

/// Read stdin to the end (the writer must never block on a full pipe); keep the first MiB.
fn read_stdin_drained() -> Vec<u8> {
    let mut buf = Vec::new();
    let mut stdin = std::io::stdin().lock();
    let _ = (&mut stdin).take(1 << 20).read_to_end(&mut buf);
    let _ = std::io::copy(&mut stdin, &mut std::io::sink());
    buf
}

pub fn ingest_usage(paths: &Paths) {
    let res = (|| -> Result<()> {
        let buf = read_stdin_drained();
        let push: sources::Push = serde_json::from_slice(&buf).context(trs!("push JSON invalide", "invalid push JSON"))?;
        let conn = db::open(&paths.db())?;
        let n = sources::ingest_push(&conn, &push, util::now(), &Config::load_or_default(paths).scope_entrypoints)?;
        if n > 0 {
            daemon::poke(paths);
        }
        Ok(())
    })();
    if let Err(e) = res {
        crate::log_warn!("ingest-usage: {e:#}");
    }
}

pub fn hook_session_start(paths: &Paths) {
    let _ = read_stdin_drained();
    let cfg = Config::load_or_default(paths);
    if !cfg.inform_claude {
        return;
    }
    let Ok(text) = std::fs::read(paths.dashboard()) else { return };
    let Ok(d) = serde_json::from_slice::<Dashboard>(&text) else { return };
    if let Some(ctx) = report::hook_context(&d, util::now()) {
        let v = serde_json::json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": ctx}});
        println!("{v}");
    }
}

fn fresh_dashboard(paths: &Paths, max_age: i64) -> Option<Dashboard> {
    let d: Dashboard = serde_json::from_slice(&std::fs::read(paths.dashboard()).ok()?).ok()?;
    (util::now() - d.generated_at <= max_age && !d.engine.meters.is_empty()).then_some(d)
}

pub fn statusline(paths: &Paths) -> Result<()> {
    if daemon::is_running(paths) {
        if let Some(d) = fresh_dashboard(paths, 300) {
            let input = cld_engine::EngineInput {
                meters: d.engine.meters.iter().map(|m| cld_engine::MeterInput { key: m.key.clone(), label: m.label.clone(), ..Default::default() }).collect(),
                ..Default::default()
            };
            println!("{}", report::statusline(&input, &d, &util::tz_of(&d.tz), util::now()));
            return Ok(());
        }
    }
    let (core, cyc) = oneshot(paths)?;
    println!("{}", report::statusline(&cyc.input, &cyc.dashboard, &core.tz, util::now()));
    Ok(())
}

pub fn refresh(paths: &Paths) -> Result<()> {
    if daemon::is_running(paths) {
        // Ask the daemon for a cycle and return once it has finished one (at most 55 s).
        let conn = db::open(&paths.db())?;
        let asked = util::now();
        if daemon::poke(paths) {
            let t0 = Instant::now();
            while t0.elapsed() < std::time::Duration::from_secs(55) {
                std::thread::sleep(std::time::Duration::from_millis(250));
                if db::kv_i64(&conn, "daemon.last_cycle").map(|t| t >= asked).unwrap_or(false) {
                    println!("{}", tr!("Collecteur : cycle terminé en {:.1} s.", "Collector: cycle finished in {:.1} s.", t0.elapsed().as_secs_f64()));
                    return Ok(());
                }
                if !daemon::is_running(paths) {
                    break;
                }
            }
            if daemon::is_running(paths) {
                println!("{}", trs!("Collecteur : cycle demandé, toujours en cours.", "Collector: cycle requested, still running."));
                return Ok(());
            }
        }
    }
    let (core, cyc) = oneshot(paths)?;
    let now = util::now();
    pipeline::write_dashboard(&core.paths, &cyc.dashboard)?;
    let _ = pipeline::log_forecasts(&core.conn, now, &cyc.output);
    let _ = pipeline::record_limit_resets(&core.conn, &cyc.output);
    println!("{}", report::status_from(&core, &cyc, now));
    Ok(())
}

pub fn import(paths: &Paths, source: &str) -> Result<()> {
    let core = Core::open(paths)?;
    let t0 = Instant::now();
    sources::refresh_account(&core.conn, &core.cfg, true)?;
    let org = core.org();
    let all = source == "all";
    let mut did = false;
    if all || source == "transcripts" {
        did = true;
        let first = !pipeline::initial_import_done(&core.conn);
        let st = crate::transcripts::ingest_all(&core.conn, &core.cfg, org.as_deref(), &mut |d, t, _| {
            if first {
                pipeline::set_progress(&core.conn, false, d, t);
            }
            eprint!("{}", tr!("\rtranscriptions : {d}/{t} fichiers", "\rtranscripts: {d}/{t} files"));
        })?;
        eprintln!();
        if first {
            pipeline::set_progress(&core.conn, true, st.files_total, st.files_total);
            db::kv_set(&core.conn, "import.initial_done", &util::now().to_string())?;
        }
        println!(
            "{}",
            tr!(
            "transcriptions : {} fichiers ({} lus, {} relus depuis le début), {:.1} Mo, {} lignes, {} lignes « usage », {} requêtes analysées, {} lignes écrites, {} débuts de tour, {} limites atteintes, {} titres, {} lignes invalides, {:.2} s",
            "transcripts: {} files ({} read, {} reread from the start), {:.1} MB, {} lines, {} \"usage\" lines, {} requests parsed, {} rows written, {} turn starts, {} limits hit, {} titles, {} invalid lines, {:.2} s",
            st.files_total,
            st.files_read,
            st.files_reset,
            st.bytes_read as f64 / 1e6,
            st.lines,
            st.usage_lines,
            st.events_parsed,
            st.rows_changed,
            st.prompts,
            st.limit_hits,
            st.titles,
            st.bad_lines,
            t0.elapsed().as_secs_f64()
            )
        );
    }
    if all || source == "desktop-history" {
        did = true;
        let n = sources::import_desktop_history(&core.conn, &core.cfg.desktop_history(), org.as_deref(), true)?;
        println!("{}", tr!("historique Desktop : {n} nouveaux relevés", "Desktop history: {n} new readings"));
    }
    if all || source == "desktop-sessions" {
        did = true;
        let n = sources::import_desktop_sessions(&core.conn, &core.cfg.desktop_dir(), true)?;
        println!("{}", tr!("sessions Desktop : {n} fichiers lus", "Desktop sessions: {n} files read"));
    }
    if !did {
        bail!(tr!("source inconnue : {source} (transcripts, desktop-history, desktop-sessions, all)", "unknown source: {source} (transcripts, desktop-history, desktop-sessions, all)"));
    }
    db::mark_dirty(&core.conn, 0)?;
    daemon::poke(paths);
    Ok(())
}

pub fn recost(paths: &Paths) -> Result<()> {
    let core = Core::open(paths)?;
    let tx = core.conn.unchecked_transaction()?;
    let mut total = 0;
    let mut known: Vec<String> = Vec::new();
    for (fam, p) in &core.cfg.prices {
        total += tx.execute(
            "UPDATE usage_event SET cost_usd = (input * ?1 + output * ?2 + cache_write_5m * ?3 + cache_write_1h * ?4 + cache_read * ?5) / 1e6 WHERE family = ?6",
            rusqlite::params![p.input, p.output, p.cache_write_5m, p.cache_write_1h, p.cache_read, fam],
        )?;
        known.push(fam.clone());
    }
    let p = core.cfg.price_of("other");
    let placeholders = known.iter().map(|k| format!("'{}'", k.replace('\'', "''"))).collect::<Vec<_>>().join(",");
    total += tx.execute(
        &format!("UPDATE usage_event SET cost_usd = (input * ?1 + output * ?2 + cache_write_5m * ?3 + cache_write_1h * ?4 + cache_read * ?5) / 1e6 WHERE family IS NULL OR family NOT IN ({placeholders})"),
        rusqlite::params![p.input, p.output, p.cache_write_5m, p.cache_write_1h, p.cache_read],
    )?;
    db::mark_dirty(&tx, 0)?;
    tx.commit()?;
    daemon::poke(paths);
    println!("{}", tr!("{total} requêtes recalculées.", "{total} requests recomputed."));
    Ok(())
}

pub fn backtest(paths: &Paths) -> Result<()> {
    let (_core, cyc) = oneshot(paths)?;
    let a = &cyc.output.accuracy;
    println!("{}", tr!("Backtest du moteur {} · fenêtres évaluées : {}", "Engine backtest {} · windows evaluated: {}", cyc.output.engine_version, a.evaluated_windows));
    if a.rows.is_empty() {
        println!(
            "{}",
            tr!(
                "Pas de résultat : historique insuffisant ou moteur sans backtest.{}",
                "No result: not enough history or the engine has no backtest.{}",
                if a.note.is_empty() { String::new() } else { format!(" ({})", a.note) }
            )
        );
        for w in cyc.output.warnings.iter().take(3) {
            println!("{}", tr!("  avertissement : {w}", "  warning: {w}"));
        }
        return Ok(());
    }
    println!(
        "{:>7} {:>7} {:>7} {:>9} {:>9} {:>9} {:>4}",
        trs!("heure", "hour"),
        "MAE",
        trs!("biais", "bias"),
        trs!("couv. 80", "cov. 80"),
        trs!("MAE lin.", "MAE lin."),
        trs!("MAE typ.", "MAE typ."),
        "n"
    );
    for r in &a.rows {
        println!("{:>6}h {:>7.1} {:>+7.1} {:>8.0}% {:>9.1} {:>9.1} {:>4}", r.offset_h, r.mae, r.bias, r.coverage_80 * 100.0, r.mae_linear, r.mae_typical, r.n);
    }
    if let Some(s) = a.skill_vs_linear {
        println!("{}", tr!("Compétence vs règle de trois (72 h) : {s:.2}", "Skill vs rule of three (72 h): {s:.2}"));
    }
    if !a.note.is_empty() {
        println!("{}", a.note);
    }
    Ok(())
}

pub fn debug_engine_input(paths: &Paths) -> Result<()> {
    let (_core, cyc) = oneshot(paths)?;
    let mut out = std::io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, &cyc.input)?;
    writeln!(out)?;
    Ok(())
}

fn csv_field(v: ValueRef<'_>) -> String {
    match v {
        ValueRef::Null => String::new(),
        ValueRef::Integer(i) => i.to_string(),
        ValueRef::Real(f) => f.to_string(),
        ValueRef::Text(t) | ValueRef::Blob(t) => {
            let s = String::from_utf8_lossy(t);
            if s.contains([',', '"', '\n', '\r']) {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.to_string()
            }
        }
    }
}

fn json_field(v: ValueRef<'_>) -> serde_json::Value {
    match v {
        ValueRef::Null => serde_json::Value::Null,
        ValueRef::Integer(i) => i.into(),
        ValueRef::Real(f) => serde_json::Number::from_f64(f).map(serde_json::Value::Number).unwrap_or(serde_json::Value::Null),
        ValueRef::Text(t) | ValueRef::Blob(t) => String::from_utf8_lossy(t).to_string().into(),
    }
}

pub fn export(paths: &Paths, format: &str, out: &std::path::Path) -> Result<()> {
    if format != "csv" && format != "json" {
        bail!(trs!("--format doit être csv ou json", "--format must be csv or json"));
    }
    let core = Core::open(paths)?;
    std::fs::create_dir_all(out)?;
    for table in ["quota_sample", "usage_event", "prompt_event", "activity_minute", "session", "event", "forecast_log", "calendar", "source_snapshot"] {
        let mut st = core.conn.prepare(&format!("SELECT * FROM {table}"))?;
        let cols: Vec<String> = st.column_names().iter().map(|s| s.to_string()).collect();
        let mut rows = st.query([])?;
        let path = out.join(format!("{table}.{format}"));
        let mut f = std::io::BufWriter::new(std::fs::File::create(&path)?);
        let mut n = 0u64;
        if format == "csv" {
            writeln!(f, "{}", cols.join(","))?;
            while let Some(r) = rows.next()? {
                let vals: Vec<String> = (0..cols.len()).map(|i| r.get_ref(i).map(csv_field).unwrap_or_default()).collect();
                writeln!(f, "{}", vals.join(","))?;
                n += 1;
            }
        } else {
            write!(f, "[")?;
            while let Some(r) = rows.next()? {
                let mut o = serde_json::Map::new();
                for (i, c) in cols.iter().enumerate() {
                    o.insert(c.clone(), r.get_ref(i).map(json_field).unwrap_or(serde_json::Value::Null));
                }
                if n > 0 {
                    write!(f, ",")?;
                }
                serde_json::to_writer(&mut f, &serde_json::Value::Object(o))?;
                n += 1;
            }
            writeln!(f, "]")?;
        }
        println!("{}", tr!("{} : {n} lignes", "{}: {n} rows", path.display()));
    }
    Ok(())
}

pub fn open_app() -> Result<()> {
    use std::os::unix::process::CommandExt;
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = std::env::var_os("CLD_HELP_APP") {
        candidates.push(PathBuf::from(p));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            candidates.push(d.join("cld-help"));
        }
    }
    candidates.push(crate::paths::home().join(".local/bin/cld-help"));
    if cfg!(target_os = "macos") {
        // The bundle installed by packaging/install.sh, or one dropped into /Applications.
        candidates.push(crate::paths::home().join("Applications/Cadence.app/Contents/MacOS/cld-help"));
        candidates.push(PathBuf::from("/Applications/Cadence.app/Contents/MacOS/cld-help"));
    }
    if let Some(p) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&p).map(|d| d.join("cld-help")));
    }
    let app = candidates.into_iter().find(|p| p.is_file()).context(trs!("application cld-help introuvable", "cld-help application not found"))?;
    let mut cmd = std::process::Command::new(app);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .current_dir(crate::paths::home());
    // New session: the app survives the caller (pane button, terminal) and gets no controlling tty.
    // SAFETY: setsid is async-signal-safe and touches no memory of the parent.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn()
        .context(trs!("lancement de cld-help", "starting cld-help"))?;
    Ok(())
}
