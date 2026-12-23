//! The pipeline shared by the daemon and the one-shot commands: ingest, build `EngineInput`, call
//! the engine, wrap the result into the dashboard.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};

use anyhow::Result;
use cld_engine::{tr, trs, CalendarSpan, EngineConfig, EngineInput, EngineOutput, Hyper, MeterInput, MeterSample, PlanSpec, ResetGrant};
use jiff::tz::TimeZone;
use rusqlite::{params, Connection};

use crate::aggregate::{self, AggCache, Rates};
use crate::config::Config;
use crate::db;
use crate::model::*;
use crate::paths::Paths;
use crate::sources;
use crate::transcripts::{self, IngestStats};
use crate::util;

pub const WEEK: i64 = 604_800;
pub const LIVE_WINDOW_S: i64 = 600;

pub struct Core {
    pub paths: Paths,
    pub cfg: Config,
    pub conn: Connection,
    pub tz: TimeZone,
}

impl Core {
    pub fn open(paths: &Paths) -> Result<Core> {
        let cfg = Config::load_or_default(paths);
        let conn = db::open(&paths.db())?;
        let tz = util::tz_of(&cfg.tz_name());
        Ok(Core { paths: paths.clone(), cfg, conn, tz })
    }

    pub fn reload_config(&mut self) {
        self.cfg = Config::load_or_default(&self.paths);
        crate::config::init_lang(&self.paths);
        self.tz = util::tz_of(&self.cfg.tz_name());
    }

    pub fn org(&self) -> Option<String> {
        sources::current_org(&self.conn)
    }

    pub fn history_from(&self, now: i64) -> i64 {
        now - 26 * WEEK
    }
}

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct IngestReport {
    pub transcripts: IngestStats,
    pub desktop_history: usize,
    pub cli_cache: usize,
    pub statusline: usize,
    pub desktop_sessions: usize,
    pub errors: Vec<String>,
}

/// Which parts to ingest in one pass.
#[derive(Clone, Debug)]
pub struct IngestPlan {
    /// None = no transcript work; Some(empty) = full scan; Some(paths) = only those files.
    pub transcripts: Option<Vec<std::path::PathBuf>>,
    pub desktop_sessions: bool,
    pub force: bool,
}

impl IngestPlan {
    pub fn full() -> Self {
        IngestPlan { transcripts: Some(Vec::new()), desktop_sessions: true, force: false }
    }
}

pub fn initial_import_done(conn: &Connection) -> bool {
    db::kv_get(conn, "import.initial_done").is_some()
}

pub fn set_progress(conn: &Connection, done: bool, files_done: u64, files_total: u64) {
    let _ = db::kv_set_json(conn, "import.progress", &InitialImport { done, files_done, files_total });
}

/// Ingest new transcript bytes and every source file. `progress` sees (done, total) of transcripts.
pub fn ingest(core: &Core, plan: &IngestPlan, progress: &mut dyn FnMut(u64, u64)) -> IngestReport {
    let mut rep = IngestReport::default();
    let conn = &core.conn;
    let mut err = |what: &str, e: anyhow::Error| {
        crate::log_warn!("ingest {what}: {e:#}");
        rep.errors.push(format!("{what}: {e:#}"));
    };
    let force = plan.force;
    match sources::refresh_account(conn, &core.cfg, force || core.org().is_none()) {
        Ok((_, n)) => rep.cli_cache = n,
        Err(e) => err("claude.json", e),
    }
    if let Err(e) = note_plan(core, util::now()) {
        err("plan", e);
    }
    let org = core.org();
    if let Some(paths) = &plan.transcripts {
        let first = !initial_import_done(conn);
        let projects = core.cfg.projects_dir();
        let res = if paths.is_empty() {
            let files = transcripts::discover(&projects);
            let mut cb = |d: u64, t: u64, _: &IngestStats| {
                if first {
                    set_progress(conn, false, d, t);
                }
                progress(d, t);
            };
            transcripts::ingest_files(conn, &core.cfg, org.as_deref(), &files, &mut cb)
        } else {
            let files: Vec<_> = paths.iter().filter_map(|p| transcripts::classify(&projects, p)).collect();
            transcripts::ingest_files(conn, &core.cfg, org.as_deref(), &files, &mut |_, _, _| {})
        };
        match res {
            Ok(st) => {
                if first && paths.is_empty() {
                    set_progress(conn, true, st.files_total, st.files_total);
                    let _ = db::kv_set(conn, "import.initial_done", &util::now().to_string());
                }
                rep.transcripts = st;
            }
            Err(e) => err("transcripts", e),
        }
    }
    match sources::import_desktop_history(conn, &core.cfg.desktop_history(), org.as_deref(), force) {
        Ok(n) => rep.desktop_history = n,
        Err(e) => err("desktop_history", e),
    }
    if plan.desktop_sessions {
        match sources::import_desktop_sessions(conn, &core.cfg.desktop_dir(), force) {
            Ok(n) => rep.desktop_sessions = n,
            Err(e) => err("desktop_sessions", e),
        }
    }
    rep
}

// ---------------------------------------------------------------------------------------------
// Engine input
// ---------------------------------------------------------------------------------------------

pub fn current_plan(core: &Core) -> String {
    if !core.cfg.plan.is_empty() {
        return core.cfg.plan.clone();
    }
    db::kv_get(&core.conn, "account.tier")
        .as_deref()
        .and_then(sources::plan_from_tier)
        .map(|s| s.to_string())
        .unwrap_or_default()
}

/// Remember the plan, and log an `event` of kind `plan_change` when it is no longer the same:
/// changing subscription restarts the meter, and that fall is not a limit reset. The first plan
/// seen is not a change.
pub fn note_plan(core: &Core, now: i64) -> Result<()> {
    let plan = current_plan(core);
    let seen = db::kv_get(&core.conn, "account.plan_seen").unwrap_or_default();
    if plan.is_empty() || plan == seen {
        return Ok(());
    }
    if !seen.is_empty() {
        let data = serde_json::json!({ "from": seen, "to": plan });
        core.conn.execute(
            "INSERT OR IGNORE INTO event(ts, kind, data, ukey) VALUES(?1, 'plan_change', ?2, ?3)",
            params![now, data.to_string(), format!("plan_change:{now}")],
        )?;
    }
    db::kv_set(&core.conn, "account.plan_seen", &plan)
}

fn plan_changes(conn: &Connection, from: i64) -> Result<Vec<i64>> {
    let mut st = conn.prepare("SELECT ts FROM event WHERE kind = 'plan_change' AND ts >= ?1 ORDER BY ts")?;
    let v = st.query_map([from], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

fn org_filter(org: &Option<String>) -> (&'static str, String) {
    match org {
        Some(o) => ("(org = ?2 OR org IS NULL)", o.clone()),
        None => ("(?2 = ?2)", String::new()),
    }
}

/// Samples of the current organisation for `[from, ∞)`, grouped by meter.
pub fn load_samples(conn: &Connection, org: &Option<String>, from: i64) -> Result<BTreeMap<String, Vec<MeterSample>>> {
    let (cond, o) = org_filter(org);
    let sql = format!("SELECT meter, ts, pct, resets_at, source FROM quota_sample WHERE ts >= ?1 AND {cond} ORDER BY meter, ts, source");
    let mut st = conn.prepare(&sql)?;
    let mut out: BTreeMap<String, Vec<MeterSample>> = BTreeMap::new();
    let mut q = st.query(params![from, o])?;
    while let Some(r) = q.next()? {
        let m: String = r.get(0)?;
        out.entry(m).or_default().push(MeterSample { ts: r.get(1)?, pct: r.get(2)?, resets_at: r.get(3)?, source: r.get(4)? });
    }
    Ok(out)
}

fn meter_order(k: &str) -> (u8, String) {
    let rank = match k {
        "weekly_all" => 0,
        k if k.starts_with("weekly_scoped:") => 1,
        "session_5h" => 2,
        _ => 3,
    };
    (rank, k.to_string())
}

pub fn build_meters(core: &Core, now: i64, samples: &BTreeMap<String, Vec<MeterSample>>) -> Vec<MeterInput> {
    let mut keys: BTreeSet<String> = BTreeSet::new();
    keys.insert("weekly_all".into());
    for (k, v) in samples {
        let last = v.last().map(|s| s.ts).unwrap_or(0);
        if k.starts_with("weekly_other:") {
            continue;
        }
        if k.starts_with("weekly_scoped:") || k == "weekly_all" || ((k == "session_5h" || k == "spend") && now - last <= 86_400) {
            keys.insert(k.clone());
        }
    }
    let latest_reset = |k: &str| -> Option<i64> {
        samples.get(k).and_then(|v| v.iter().rev().find_map(|s| s.resets_at))
    };
    let primary_reset = latest_reset("weekly_all");
    // Scoped meters never observed but whose family has usage in the current window.
    let win_start = primary_reset.map(|r| if r > now { r - WEEK } else { r }).unwrap_or(now - WEEK).max(now - WEEK);
    for fam in &core.cfg.scoped_families {
        let key = format!("weekly_scoped:{}", fam.to_ascii_lowercase());
        if keys.contains(&key) {
            continue;
        }
        let used: i64 = core
            .conn
            .query_row("SELECT COUNT(*) FROM usage_event WHERE family = ?1 AND ts >= ?2", params![fam.to_ascii_lowercase(), win_start], |r| r.get(0))
            .unwrap_or(0);
        if used > 0 {
            keys.insert(key);
        }
    }
    let mut keys: Vec<String> = keys.into_iter().collect();
    keys.sort_by_key(|k| meter_order(k));
    keys.into_iter()
        .map(|k| {
            let scoped = k.strip_prefix("weekly_scoped:").map(|s| s.to_string());
            let share = scoped.as_ref().map(|_| {
                db::kv_get(&core.conn, &format!("allowance_share:{k}")).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.5)
            });
            MeterInput {
                label: util::meter_label(&k),
                families: scoped.clone().map(|f| vec![f]).unwrap_or_default(),
                window_s: util::meter_window_s(&k),
                resets_at: latest_reset(&k).or(if scoped.is_some() { primary_reset } else { None }),
                parent: scoped.as_ref().map(|_| "weekly_all".to_string()),
                allowance_share: share,
                samples: samples.get(&k).cloned().unwrap_or_default(),
                key: k,
            }
        })
        .collect()
}

pub fn plans(cfg: &Config) -> Vec<PlanSpec> {
    let mut v: Vec<PlanSpec> = cfg
        .plans
        .iter()
        .map(|(id, p)| PlanSpec {
            id: id.clone(),
            label: if p.label.is_empty() { util::capitalize(id) } else { p.label.clone() },
            price_eur: p.price_eur,
            capacity: p.capacity,
            selectable: p.selectable,
        })
        .collect();
    v.sort_by(|a, b| a.capacity.partial_cmp(&b.capacity).unwrap_or(std::cmp::Ordering::Equal).then(a.id.cmp(&b.id)));
    v
}

/// Week-level periods (`calendar-list`): the spans that are not day modes.
pub fn calendar_rows(conn: &Connection) -> Result<Vec<CalendarRow>> {
    let mut st = conn.prepare("SELECT id, start_ts, end_ts, regime, label FROM calendar WHERE day IS NULL ORDER BY start_ts, id")?;
    let rows = st.query_map([], |r| {
        Ok(CalendarRow {
            id: r.get(0)?,
            start_ts: r.get(1)?,
            end_ts: r.get(2)?,
            regime: r.get(3)?,
            label: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

/// A declared limit reset as stored.
pub struct GrantRec {
    pub grant: ResetGrant,
    pub created_at: i64,
    pub used_at: Option<i64>,
    /// Local day planned for it, "YYYY-MM-DD".
    pub planned_day: Option<String>,
}

/// "weekly" | "scoped:<family>" from what the user typed ("hebdo", "fable", "scoped:fable"...).
pub fn grant_kind(raw: &str) -> Option<String> {
    let k = raw.trim().to_lowercase();
    let k = k.strip_prefix("scoped:").unwrap_or(&k).trim();
    match k {
        "" => None,
        "weekly" | "week" | "hebdo" | "hebdomadaire" | "semaine" | "all" | "tous" => Some("weekly".into()),
        f if f.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') => Some(format!("scoped:{}", util::scope_family(f))),
        _ => None,
    }
}

pub fn grant_label(kind: &str) -> String {
    match kind.strip_prefix("scoped:") {
        Some(f) => format!("Reset {}", util::capitalize(f)),
        None => trs!("Reset hebdomadaire", "Weekly reset").into(),
    }
}

/// Every declared limit reset: the usable ones first (soonest expiry first), then the others.
/// `planned_at` of the engine is not set here (it needs the time zone): see [`grant_inputs`].
pub fn grants(conn: &Connection, now: i64) -> Result<Vec<GrantRec>> {
    let mut st = conn.prepare("SELECT id, kind, expires_at, created_at, used_at, planned_day FROM reset_grant ORDER BY id")?;
    let mut rows: Vec<GrantRec> = st
        .query_map([], |r| {
            Ok(GrantRec {
                grant: ResetGrant { id: r.get(0)?, kind: r.get(1)?, expires_at: r.get(2)?, planned_at: None },
                created_at: r.get(3)?,
                used_at: r.get(4)?,
                planned_day: r.get(5)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    let gone = |g: &GrantRec| g.used_at.is_some() || g.grant.expires_at.is_some_and(|x| x <= now);
    rows.sort_by_key(|g| (gone(g), g.grant.expires_at.unwrap_or(i64::MAX), g.grant.id));
    Ok(rows)
}

/// The limit resets still usable, as the engine wants them: the planned day becomes the start
/// of that local day (it starts at `day_start_hour`, like the day modes).
pub fn grant_inputs(core: &Core, now: i64) -> Result<Vec<ResetGrant>> {
    Ok(grants(&core.conn, now)?
        .into_iter()
        .filter(|g| g.used_at.is_none())
        .map(|g| {
            let planned_at = g.planned_day.as_deref().and_then(|d| d.parse::<jiff::civil::Date>().ok()).map(|d| day_bounds(core, d).0);
            ResetGrant { planned_at, ..g.grant }
        })
        .collect())
}

/// Limit resets the engine saw on the meters (`MeterOutput::resets`) and that were not recorded
/// yet: each is logged once as an event, and the matching declared grant is marked used. A
/// reset of the all-models meter back to zero spends a weekly grant; one that gave back a share
/// only, or a reset of a scoped meter alone, spends the grant of that family. A scoped meter
/// that fell together with its parent is the same reset, counted once. A change of subscription
/// spends nothing, and gives back a grant it was first taken for. Returns how many were new.
pub fn record_limit_resets(conn: &Connection, out: &EngineOutput) -> Result<usize> {
    const SAME_S: i64 = 2 * 3600;
    let fam_of = |key: &str| key.strip_prefix("weekly_scoped:").map(|f| f.to_string());
    let scoped: Vec<(String, Vec<i64>)> =
        out.meters.iter().filter_map(|m| fam_of(&m.key).map(|f| (f, m.resets.iter().map(|r| r.ts).collect()))).collect();
    // (meter, ts, from, to, kind of the grant it spends)
    let mut seen: Vec<(String, i64, f64, f64, Option<String>)> = Vec::new();
    let mut parent_ts: Vec<i64> = Vec::new();
    for m in out.meters.iter().filter(|m| fam_of(&m.key).is_none() && m.key.starts_with("weekly")) {
        for r in &m.resets {
            let kind = if r.kind == "plan_change" {
                None // the subscription changed: no grant was spent
            } else if r.kind == "scoped_reset" {
                // which family: the scoped meter that fell at the same time, else the only one there is
                scoped
                    .iter()
                    .find(|(_, ts)| ts.iter().any(|t| (t - r.ts).abs() <= SAME_S))
                    .or(if scoped.len() == 1 { scoped.first() } else { None })
                    .map(|(f, _)| format!("scoped:{f}"))
            } else {
                Some("weekly".to_string())
            };
            if r.kind == "plan_change" {
                conn.execute("UPDATE reset_grant SET used_at = NULL, used_meter = NULL WHERE used_at = ?1 AND used_meter = ?2", params![r.ts, m.key])?;
            }
            parent_ts.push(r.ts);
            seen.push((m.key.clone(), r.ts, r.from_pct, r.to_pct, kind));
        }
    }
    for m in &out.meters {
        let Some(f) = fam_of(&m.key) else { continue };
        for r in m.resets.iter().filter(|r| !parent_ts.iter().any(|t| (t - r.ts).abs() <= SAME_S)) {
            seen.push((m.key.clone(), r.ts, r.from_pct, r.to_pct, Some(format!("scoped:{f}"))));
        }
    }
    let mut n = 0;
    for (meter, ts, from, to, kind) in seen {
        let data = serde_json::json!({ "meter": meter, "from_pct": from, "to_pct": to, "grant_kind": kind });
        let new = conn.execute(
            "INSERT OR IGNORE INTO event(ts, kind, data, ukey) VALUES(?1, 'limit_reset', ?2, ?3)",
            params![ts, data.to_string(), format!("limit_reset:{meter}:{ts}")],
        )?;
        if new == 0 {
            continue;
        }
        n += 1;
        if let Some(k) = kind {
            // the one the user had planned, else the one that would have expired first, among
            // those that were still valid then
            conn.execute(
                "UPDATE reset_grant SET used_at = ?1, used_meter = ?2 WHERE id = (
                   SELECT id FROM reset_grant WHERE kind = ?3 AND used_at IS NULL AND created_at <= ?1 + 3600
                     AND (expires_at IS NULL OR expires_at > ?1)
                   ORDER BY planned_day IS NULL, COALESCE(expires_at, 9223372036854775807), id LIMIT 1)",
                params![ts, meter, k],
            )?;
        }
    }
    Ok(n)
}

/// Bounds of the local day `date` (it starts at `day_start_hour`).
pub fn day_bounds(core: &Core, date: jiff::civil::Date) -> (i64, i64) {
    let h = core.cfg.day_start_hour.min(23);
    let start = util::local_to_ts(date, h, &core.tz);
    let end = util::local_to_ts(date.tomorrow().unwrap_or(date), h, &core.tz);
    (start, end.max(start + 3600))
}

/// Day modes (`day-set`): (local date, "intense" | "away"), ascending.
pub fn day_modes(conn: &Connection) -> Result<Vec<(jiff::civil::Date, String)>> {
    let mut st = conn.prepare("SELECT day, regime FROM calendar WHERE day IS NOT NULL ORDER BY day")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = Vec::new();
    for r in rows {
        let (day, regime) = r?;
        if let Ok(d) = day.parse::<jiff::civil::Date>() {
            out.push((d, regime));
        }
    }
    Ok(out)
}

/// Every calendar span for the engine: the week-level periods as stored, and the day modes with
/// their bounds taken from the date (so a change of time zone or of `day_start_hour` moves them).
pub fn calendar_spans(core: &Core) -> Result<Vec<CalendarSpan>> {
    let mut out: Vec<CalendarSpan> = calendar_rows(&core.conn)?
        .into_iter()
        .map(|c| CalendarSpan { start_ts: c.start_ts, end_ts: c.end_ts, regime: c.regime })
        .collect();
    for (date, regime) in day_modes(&core.conn)? {
        let (start_ts, end_ts) = day_bounds(core, date);
        out.push(CalendarSpan { start_ts, end_ts, regime });
    }
    out.sort_by_key(|c| (c.start_ts, c.end_ts));
    Ok(out)
}

pub fn engine_config(core: &Core) -> EngineConfig {
    let c = &core.cfg;
    EngineConfig {
        safety_margin_pts: c.safety_margin_pts,
        history_windows: 26,
        day_start_hour: c.day_start_hour.min(23),
        busy_hours_from: c.busy_hours[0].min(23),
        busy_hours_to: c.busy_hours[1].min(24),
        usd_to_eur: c.usd_to_eur,
        default_pts_per_usd: Some(c.default_pts_per_usd),
        tuned: db::kv_json::<Hyper>(&core.conn, "engine.tuned"),
        lang: "fr".into(),
        intense_factor: c.intense_factor,
        away_factor: c.away_factor,
        ..EngineConfig::default()
    }
}

pub fn build_input(core: &Core, now: i64, agg: &AggCache) -> Result<EngineInput> {
    let from = core.history_from(now);
    let samples = load_samples(&core.conn, &core.org(), from)?;
    Ok(EngineInput {
        now,
        tz: core.cfg.tz_name(),
        meters: build_meters(core, now, &samples),
        hours: agg.hours.iter().filter(|h| h.hour_ts >= from).cloned().collect(),
        mode_hours: agg.mode_hours.iter().filter(|h| h.hour_ts >= from).cloned().collect(),
        plans: plans(&core.cfg),
        current_plan: current_plan(core),
        calendar: calendar_spans(core)?,
        grants: grant_inputs(core, now)?,
        plan_changes: plan_changes(&core.conn, from)?,
        config: engine_config(core),
    })
}

/// Call the engine without letting a panic escape.
pub fn run_engine(input: &EngineInput) -> std::result::Result<EngineOutput, String> {
    catch_unwind(AssertUnwindSafe(|| cld_engine::compute(input))).map_err(|p| {
        let msg = p
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".into());
        crate::log_warn!("engine panicked: {msg}");
        msg
    })
}

pub fn run_tune(input: &EngineInput) -> Option<Hyper> {
    catch_unwind(AssertUnwindSafe(|| cld_engine::tune(input))).ok().flatten()
}

pub fn primary_key(input: &EngineInput) -> String {
    input
        .meters
        .iter()
        .find(|m| m.window_s >= 6 * 86_400 && m.parent.is_none())
        .map(|m| m.key.clone())
        .unwrap_or_else(|| "weekly_all".into())
}

/// Latest fitted rates of the primary meter, persisted in kv; defaults when never fitted.
pub fn rates(core: &Core, out: Option<&EngineOutput>, primary: &str) -> Rates {
    if let Some(o) = out {
        if let Some(r) = o.rates.iter().find(|r| r.meter == primary && r.stage != "none" && !r.stage.is_empty()) {
            let mut per = BTreeMap::new();
            for f in &r.pts_per_usd {
                if f.pts_per_usd.is_finite() && f.pts_per_usd >= 0.0 {
                    per.insert(f.family.clone(), f.pts_per_usd);
                }
            }
            let pooled = r
                .pooled_pts_per_usd
                .filter(|p| p.is_finite() && *p > 0.0)
                .or_else(|| if per.is_empty() { None } else { Some(per.values().sum::<f64>() / per.len() as f64) })
                .unwrap_or(core.cfg.default_pts_per_usd);
            let rates = Rates { per_family: per, pooled, basis: "fit".into() };
            let _ = db::kv_set_json(&core.conn, "rates", &rates);
            return rates;
        }
    }
    db::kv_json::<Rates>(&core.conn, "rates")
        .unwrap_or(Rates { per_family: BTreeMap::new(), pooled: core.cfg.default_pts_per_usd, basis: "default".into() })
}

// ---------------------------------------------------------------------------------------------
// Dashboard
// ---------------------------------------------------------------------------------------------

pub fn daemon_pid(paths: &Paths) -> Option<i32> {
    let pid: i32 = std::fs::read_to_string(paths.pid()).ok()?.trim().parse().ok()?;
    let args = crate::platform::process_args(pid)?;
    // argv[0] is `cld` (or a renamed copy such as `cld-dev`), never the Qt app `cld-help`.
    let is_cld = args
        .first()
        .map(|a| {
            let base = a.rsplit(|b| *b == b'/').next().unwrap_or(a);
            base.starts_with(b"cld") && base != b"cld-help"
        })
        .unwrap_or(false);
    let is_daemon = args.iter().any(|a| a == b"daemon");
    if is_cld && is_daemon {
        Some(pid)
    } else {
        None
    }
}

fn session_title(s: &aggregate::SessInfo) -> String {
    if !s.title.is_empty() {
        s.title.clone()
    } else {
        let short: String = s.id.chars().take(8).collect();
        if s.project_label.is_empty() {
            format!("Session {short}")
        } else {
            format!("{} · {short}", s.project_label)
        }
    }
}

pub fn display_title(s: &aggregate::SessInfo) -> String {
    session_title(s)
}

fn dominant(m: &BTreeMap<String, f64>) -> String {
    let mut best: Option<(&String, f64)> = None;
    for (k, v) in m {
        if best.map(|(_, b)| *v > b).unwrap_or(true) {
            best = Some((k, *v));
        }
    }
    best.map(|(k, _)| k.clone()).unwrap_or_default()
}

pub fn today(core: &Core, now: i64, rates: &Rates) -> Result<Today> {
    let (start, date) = util::day_start(now, &core.tz, core.cfg.day_start_hour);
    let ev = aggregate::load_events(&core.conn, start, now + 1)?;
    let mut t = Today { date: date.to_string(), ..Default::default() };
    let mut minutes: HashSet<(usize, i64)> = HashSet::new();
    let mut proj: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    for e in &ev.rows {
        let pts = rates.pts(&e.family, e.cost);
        t.pts += pts;
        t.cost_usd += e.cost;
        t.requests += 1;
        t.output_tokens += e.output;
        minutes.insert((e.session, e.ts.div_euclid(60)));
        let s = &ev.sessions[e.session];
        let label = if s.project_label.is_empty() { trs!("(inconnu)", "(unknown)").to_string() } else { s.project_label.clone() };
        let p = proj.entry(label).or_default();
        p.0 += pts;
        p.1 += e.cost;
    }
    t.session_hours = util::round2(minutes.len() as f64 / 60.0);
    // who was driving: minutes led by the user against minutes of autonomous work
    let act = crate::activity::load(&core.conn, start, now + 1)?;
    let (human, autonomous) = crate::activity::hours(act.iter().map(|m| (m.minute_ts, m.led)));
    t.human_hours = util::round2(human);
    t.autonomous_hours = util::round2(autonomous);
    let total_cost = t.cost_usd;
    let mut tp: Vec<TopProject> = proj
        .into_iter()
        .map(|(project, (pts, cost))| TopProject {
            project,
            pts: util::round2(pts),
            cost_usd: util::round2(cost),
            share: if total_cost > 0.0 { util::round4(cost / total_cost) } else { 0.0 },
        })
        .collect();
    tp.sort_by(|a, b| b.cost_usd.partial_cmp(&a.cost_usd).unwrap_or(std::cmp::Ordering::Equal).then(a.project.cmp(&b.project)));
    tp.truncate(5);
    t.top_projects = tp;
    t.pts = util::round2(t.pts);
    t.cost_usd = util::round2(t.cost_usd);
    Ok(t)
}

/// Points per hour of a meter from its own samples over the last `window` seconds (None when the
/// samples do not cover it).
pub fn meter_rate(samples: &[MeterSample], now: i64, window: i64) -> Option<f64> {
    let last = samples.iter().rev().find(|s| s.ts <= now)?;
    if now - last.ts > 3 * window {
        return Some(0.0);
    }
    let base = samples.iter().rev().find(|s| s.ts <= last.ts - window && s.ts >= last.ts - 6 * window)?;
    let dt = (last.ts - base.ts) as f64;
    if dt <= 0.0 {
        return None;
    }
    // Running maximum (sources disagree by rounding); a reset in between counts the climb since the drop.
    let span: Vec<MeterSample> = samples.iter().filter(|s| s.ts >= base.ts && s.ts <= last.ts).cloned().collect();
    let du: f64 = crate::api::increments(&span).iter().map(|x| x.2).sum();
    Some(du / dt * 3600.0)
}

pub fn live(core: &Core, now: i64, rates: &Rates, out: &EngineOutput, primary: &str) -> Result<Live> {
    let from = now - LIVE_WINDOW_S;
    let ev = aggregate::load_events(&core.conn, from, now + 1)?;
    #[derive(Default)]
    struct Acc {
        cost: f64,
        pts: f64,
        req: u32,
        agents: BTreeSet<String>,
        own: BTreeMap<String, f64>,
        tree: BTreeMap<String, f64>,
        last: i64,
        ep: BTreeMap<String, u32>,
    }
    let mut acc: BTreeMap<usize, Acc> = BTreeMap::new();
    let mut local = 0.0;
    for e in &ev.rows {
        let p = rates.pts(&e.family, e.cost);
        local += p;
        let a = acc.entry(e.session).or_default();
        a.cost += e.cost;
        a.pts += p;
        a.req += 1;
        if let Some(ag) = &e.agent {
            a.agents.insert(ag.clone());
        }
        let mode = format!("{}:{}", e.family, e.effort);
        if !e.sidechain {
            *a.own.entry(mode.clone()).or_default() += e.cost + 1e-9;
        }
        *a.tree.entry(mode).or_default() += e.cost + 1e-9;
        a.last = a.last.max(e.ts);
        *a.ep.entry(e.entrypoint.clone()).or_default() += 1;
    }
    let scale = 3600.0 / LIVE_WINDOW_S as f64;
    let mut sessions: Vec<LiveSession> = acc
        .into_iter()
        .map(|(si, a)| {
            let s = &ev.sessions[si];
            let ep = if !s.entrypoint.is_empty() {
                s.entrypoint.clone()
            } else {
                a.ep.iter().max_by_key(|(_, n)| **n).map(|(k, _)| k.clone()).unwrap_or_default()
            };
            LiveSession {
                session: s.id.clone(),
                title: session_title(s),
                project: s.project_label.clone(),
                entrypoint: ep,
                mode: if a.own.is_empty() { dominant(&a.tree) } else { dominant(&a.own) },
                agents: a.agents.len() as u32,
                pts_per_h: util::round2(a.pts * scale),
                cost_usd_10m: util::round2(a.cost),
                requests_10m: a.req,
                last_ts: a.last,
            }
        })
        .collect();
    sessions.sort_by(|a, b| b.pts_per_h.partial_cmp(&a.pts_per_h).unwrap_or(std::cmp::Ordering::Equal).then(b.last_ts.cmp(&a.last_ts)));
    let local_rate = local * scale;
    let meter_rate_v = out
        .meters
        .iter()
        .find(|m| m.key == primary && m.last_sample_ts > 0)
        .map(|m| m.burn.pts_per_h_15m)
        .or_else(|| {
            let s = load_samples(&core.conn, &core.org(), now - 6 * 3600).ok()?;
            meter_rate(s.get(primary)?, now, LIVE_WINDOW_S)
        })
        .unwrap_or(0.0);
    Ok(Live {
        window_minutes: (LIVE_WINDOW_S / 60) as u32,
        local_pts_per_h: util::round2(local_rate),
        meter_pts_per_h: util::round2(meter_rate_v),
        non_local_pts_per_h: util::round2((meter_rate_v - local_rate).max(0.0)),
        sessions,
    })
}

pub fn alerts(conn: &Connection, now: i64) -> Result<Vec<Alert>> {
    let mut st = conn.prepare("SELECT ts, data FROM event WHERE kind = 'notification' AND ts >= ?1 ORDER BY ts DESC LIMIT 50")?;
    let rows = st.query_map([now - 86_400], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = Vec::new();
    for r in rows {
        let (ts, data) = r?;
        let v: serde_json::Value = serde_json::from_str(&data).unwrap_or_default();
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        out.push(Alert { id: s("id"), ts, tone: s("tone"), title: s("title"), body: s("body") });
    }
    Ok(out)
}

pub fn collector(core: &Core, now: i64, daemon_running: bool, engine_err: Option<&str>) -> Result<Collector> {
    let conn = &core.conn;
    let org = core.org();
    let (cond, o) = org_filter(&org);
    let mut c = Collector { daemon_running, ..Default::default() };
    c.last_cycle_ts = db::kv_i64(conn, "daemon.last_cycle").unwrap_or(0);
    let sql = format!("SELECT source, MAX(ts), group_concat(DISTINCT meter) FROM quota_sample WHERE {cond} AND ?1 = ?1 GROUP BY source ORDER BY 2 DESC");
    let mut st = conn.prepare(&sql)?;
    let rows = st.query_map(params![0, o], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?)))?;
    for r in rows {
        let (source, last_ts, meters) = r?;
        let mut m: Vec<String> = meters.unwrap_or_default().split(',').filter(|s| !s.is_empty()).map(|s| s.to_string()).collect();
        m.sort_by_key(|k| meter_order(k));
        c.last_quota_ts = c.last_quota_ts.max(last_ts);
        c.quota_sources.push(QuotaSource { source, last_ts, meters: m });
    }
    let (n, first, last): (i64, Option<i64>, Option<i64>) =
        conn.query_row("SELECT COUNT(*), MIN(ts), MAX(ts) FROM usage_event", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    c.events_total = n as u64;
    c.first_event_ts = first.unwrap_or(0);
    c.last_event_ts = last.unwrap_or(0);
    c.sessions_total = conn.query_row("SELECT COUNT(*) FROM session", [], |r| r.get::<_, i64>(0))? as u64;
    c.db_bytes = db::db_bytes(&core.paths.db());
    c.initial_import = db::kv_json(conn, "import.progress").unwrap_or_default();
    if initial_import_done(conn) {
        c.initial_import.done = true;
    }
    // Problems, most important first.
    let p = |id: &str, title: &str, detail: String| Problem { id: id.into(), title: title.into(), detail };
    if !c.initial_import.done {
        c.problems.push(p(
            "initial_import",
            trs!("Import initial en cours", "Initial import in progress"),
            tr!(
                "Lecture de l'historique local de Claude : {} / {} fichiers. Les prévisions s'affineront à la fin.",
                "Reading Claude's local history: {} / {} files. Forecasts will sharpen when it is done.",
                c.initial_import.files_done,
                c.initial_import.files_total
            ),
        ));
    }
    if !daemon_running {
        c.problems.push(p(
            "daemon_stopped",
            trs!("Collecteur arrêté", "Collector stopped"),
            tr!(
                "Le service cld-help ne tourne pas : rien n'est mis à jour en arrière-plan. Lance « {} ».",
                "The cld-help service is not running: nothing is updated in the background. Run \"{}\".",
                crate::platform::service_start_hint()
            ),
        ));
    }
    let live_last = c
        .quota_sources
        .iter()
        // Live = pushed sources (mod, statusline, any other pusher); passive files do not count.
        .filter(|s| !(s.source.starts_with("import") || matches!(s.source.as_str(), "desktop_history" | "cli_cache" | "transcript")))
        .map(|s| s.last_ts)
        .max()
        .unwrap_or(0);
    if now - live_last > 6 * 3600 {
        let since = if live_last == 0 { trs!("jamais", "never").to_string() } else { tr!("depuis {}", "for {}", util::fmt_duration_fr(now - live_last)) };
        c.problems.push(p(
            "no_live_source",
            trs!("Aucune source en direct", "No live source"),
            tr!(
                "Aucune mesure en direct ({since}) : le module Claude « cld-help » n'envoie rien. Les relevés viennent de l'historique de Claude Desktop (entiers, toutes les 15 min) et le compteur Fable n'est pas suivi.",
                "No live measurement ({since}): the Claude plugin \"cld-help\" sends nothing. Readings come from Claude Desktop's history (whole numbers, every 15 min) and the Fable meter is not tracked."
            ),
        ));
    }
    if c.last_quota_ts > 0 && now - c.last_quota_ts > 3 * 3600 && now - c.last_event_ts < 3600 {
        c.problems.push(p(
            "quota_stale",
            trs!("Relevés de quota anciens", "Quota readings are old"),
            tr!(
                "Dernier relevé il y a {} alors que Claude est utilisé : la prévision s'appuie sur l'usage local.",
                "Last reading {} ago while Claude is in use: the forecast relies on local usage.",
                util::fmt_duration_fr(now - c.last_quota_ts)
            ),
        ));
    }
    if org.is_none() {
        c.problems.push(p("no_account", trs!("Compte inconnu", "Unknown account"), trs!("~/.claude.json ne donne pas l'organisation : toutes les mesures sont utilisées.", "~/.claude.json does not give the organization: all measurements are used.").into()));
    }
    if !core.cfg.projects_dir().is_dir() {
        c.problems.push(p("no_transcripts", trs!("Pas de transcriptions", "No transcripts"), tr!("{} est introuvable.", "{} not found.", core.cfg.projects_dir().display())));
    }
    if let Some(e) = engine_err {
        c.problems.push(p("engine_error", trs!("Erreur du moteur de prévision", "Forecast engine error"), tr!("Le calcul a échoué ({e}) ; les données brutes restent affichées.", "The computation failed ({e}); the raw data is still shown.")));
    }
    Ok(c)
}

pub struct CycleResult {
    pub input: EngineInput,
    pub output: EngineOutput,
    pub engine_err: Option<String>,
    pub rates: Rates,
    pub dashboard: Dashboard,
}

/// Steps 2 of the cycle: build the input, run the engine, wrap it.
pub fn compute(core: &Core, now: i64, agg: &AggCache, daemon_running: bool) -> Result<CycleResult> {
    let input = build_input(core, now, agg)?;
    let (output, engine_err) = match run_engine(&input) {
        Ok(o) => (o, None),
        Err(e) => (EngineOutput { generated_at: now, ..Default::default() }, Some(e)),
    };
    let primary = primary_key(&input);
    let rates = rates(core, if engine_err.is_none() { Some(&output) } else { None }, &primary);
    let plan_id = input.current_plan.clone();
    let plan = core.cfg.plans.get(&plan_id);
    let account = AccountInfo {
        plan_label: plan.map(|p| p.label.clone()).filter(|l| !l.is_empty()).unwrap_or_else(|| {
            if plan_id.is_empty() {
                "Inconnu".into()
            } else {
                util::capitalize(&plan_id)
            }
        }),
        price_eur: plan.map(|p| p.price_eur).unwrap_or(0.0),
        extra_usage_enabled: db::kv_get(&core.conn, "account.extra_usage").as_deref() == Some("1"),
        org: core.org().unwrap_or_default(),
        plan_id,
    };
    let dashboard = Dashboard {
        schema: SCHEMA,
        generated_at: now,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        lang: cld_engine::lang::get().code().to_string(),
        tz: core.cfg.tz_name(),
        account,
        collector: collector(core, now, daemon_running, engine_err.as_deref())?,
        today: today(core, now, &rates)?,
        live: live(core, now, &rates, &output, &primary)?,
        alerts: alerts(&core.conn, now)?,
        engine: output.clone(),
    };
    Ok(CycleResult { input, output, engine_err, rates, dashboard })
}

pub fn write_dashboard(paths: &Paths, d: &Dashboard) -> Result<()> {
    let data = serde_json::to_vec(d)?;
    util::write_atomic(&paths.dashboard(), &data)?;
    Ok(())
}

/// Minimal dashboard while the first import runs (collector block only).
pub fn progress_dashboard(core: &Core, now: i64, daemon_running: bool) -> Result<Dashboard> {
    let mut d = Dashboard {
        schema: SCHEMA,
        generated_at: now,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        lang: cld_engine::lang::get().code().to_string(),
        tz: core.cfg.tz_name(),
        collector: collector(core, now, daemon_running, None)?,
        ..Default::default()
    };
    d.engine.generated_at = now;
    d.engine.engine_version = cld_engine::ENGINE_VERSION.to_string();
    d.live.window_minutes = (LIVE_WINDOW_S / 60) as u32;
    d.today.date = util::day_start(now, &core.tz, core.cfg.day_start_hour).1.to_string();
    Ok(d)
}

/// Append the forecast of every meter every 15 minutes.
pub fn log_forecasts(conn: &Connection, now: i64, out: &EngineOutput) -> Result<usize> {
    let slot = now - now.rem_euclid(900);
    let mut n = 0;
    for m in &out.meters {
        if m.forecast.method.is_empty() || m.forecast.method == "none" {
            continue;
        }
        let last: Option<i64> = conn
            .query_row("SELECT MAX(ts) FROM forecast_log WHERE meter = ?1", [&m.key], |r| r.get(0))
            .unwrap_or(None);
        if last.map(|l| l >= slot).unwrap_or(false) {
            continue;
        }
        n += conn.execute(
            "INSERT OR IGNORE INTO forecast_log(meter, ts, window_end, used, p10, p50, p90, p_hit, method) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![m.key, now, m.window_end, m.used_pct, m.forecast.p10, m.forecast.p50, m.forecast.p90, m.forecast.p_hit, m.forecast.method],
        )?;
    }
    Ok(n)
}

/// Run `tune()` once a day or when the primary window changed. Returns true when it ran.
pub fn maybe_tune(conn: &Connection, now: i64, input: &EngineInput, out: &EngineOutput) -> bool {
    let last = db::kv_i64(conn, "engine.tune_ts").unwrap_or(0);
    let primary = primary_key(input);
    let wend = out.meters.iter().find(|m| m.key == primary).map(|m| m.window_end).unwrap_or(0);
    let last_wend = db::kv_i64(conn, "engine.tune_window_end").unwrap_or(0);
    if now - last < 86_400 && (wend == 0 || wend == last_wend) {
        return false;
    }
    let _ = db::kv_set(conn, "engine.tune_ts", &now.to_string());
    let _ = db::kv_set(conn, "engine.tune_window_end", &wend.to_string());
    match run_tune(input) {
        Some(h) => {
            let _ = db::kv_set_json(conn, "engine.tuned", &h);
            crate::log_info!("tune: new hyper-parameters stored");
        }
        None => crate::log_info!("tune: not enough history"),
    }
    true
}

/// Session tree minutes helper used by several API methods.
pub fn session_agents(rows: &[aggregate::Ev]) -> HashMap<usize, BTreeSet<String>> {
    let mut m: HashMap<usize, BTreeSet<String>> = HashMap::new();
    for e in rows {
        if let Some(a) = &e.agent {
            m.entry(e.session).or_default().insert(a.clone());
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(ts: i64, pct: f64) -> MeterSample {
        MeterSample { ts, pct, resets_at: None, source: "mod".into() }
    }

    #[test]
    fn meter_rate_from_samples() {
        let v = vec![s(0, 10.0), s(300, 11.0), s(600, 12.0), s(900, 14.0)];
        let r = meter_rate(&v, 900, 600).unwrap();
        assert!((r - 18.0).abs() < 1e-9, "{r}"); // 3 points in 600 s (from ts 300) = 18 / h
        // Reset in between counts the climb after the drop.
        let v = vec![s(0, 90.0), s(300, 0.5), s(600, 3.0)];
        let r = meter_rate(&v, 600, 600).unwrap();
        assert!((r - 18.0).abs() < 1e-9, "{r}");
        // Stale: zero.
        assert_eq!(meter_rate(&v, 600 + 4000, 600), Some(0.0));
    }

    #[test]
    fn grant_kinds_and_labels() {
        assert_eq!(grant_kind("weekly").as_deref(), Some("weekly"));
        assert_eq!(grant_kind(" Hebdo ").as_deref(), Some("weekly"));
        assert_eq!(grant_kind("fable").as_deref(), Some("scoped:fable"));
        assert_eq!(grant_kind("scoped:Fable").as_deref(), Some("scoped:fable"));
        assert_eq!(grant_kind(""), None);
        assert_eq!(grant_kind("a b"), None);
        assert_eq!(grant_label("weekly"), "Reset hebdomadaire");
        assert_eq!(grant_label("scoped:fable"), "Reset Fable");
    }

    /// A reset seen on the meters spends the declared grant of its kind that expires first,
    /// once, however many cycles see it; a scoped meter that fell with its parent is the same
    /// reset.
    #[test]
    fn a_reset_seen_on_the_meter_spends_the_matching_grant_once() {
        let c = db::open_memory().unwrap();
        for (kind, exp) in [("weekly", Some(9_000)), ("weekly", Some(5_000)), ("scoped:fable", None)] {
            c.execute("INSERT INTO reset_grant(kind, expires_at, created_at) VALUES(?1, ?2, 100)", params![kind, exp]).unwrap();
        }
        let ev = |ts: i64, from: f64, to: f64, kind: &str| cld_engine::ResetEvent { ts, from_pct: from, to_pct: to, given_back_pts: from - to, kind: kind.into() };
        let meter = |key: &str, resets: Vec<cld_engine::ResetEvent>| cld_engine::MeterOutput { key: key.into(), resets, ..Default::default() };
        let used = || -> Vec<(i64, Option<i64>)> {
            c.prepare("SELECT id, used_at FROM reset_grant ORDER BY id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().flatten().collect()
        };
        // a weekly reset: both meters fall together
        let mut out = EngineOutput {
            meters: vec![
                meter("weekly_all", vec![ev(1000, 74.0, 0.0, "limit_reset")]),
                meter("weekly_scoped:fable", vec![ev(1010, 90.0, 0.0, "limit_reset")]),
            ],
            ..Default::default()
        };
        assert_eq!(record_limit_resets(&c, &out).unwrap(), 1);
        assert_eq!(record_limit_resets(&c, &out).unwrap(), 0, "recorded once");
        assert_eq!(used(), vec![(1, None), (2, Some(1000)), (3, None)], "the weekly grant that expires first");
        // a Fable reset later the same week: the all-models meter keeps the other models' share
        out.meters[0].resets.push(ev(50_000, 80.0, 30.0, "scoped_reset"));
        out.meters[1].resets.push(ev(50_010, 100.0, 0.0, "limit_reset"));
        assert_eq!(record_limit_resets(&c, &out).unwrap(), 1);
        assert_eq!(used(), vec![(1, None), (2, Some(1000)), (3, Some(50_000))]);
        let events: i64 = c.query_row("SELECT COUNT(*) FROM event WHERE kind = 'limit_reset'", [], |r| r.get(0)).unwrap();
        assert_eq!(events, 2);
        // the 2nd grant was in fact a change of subscription, known only afterwards: given back
        out.meters[0].resets[0].kind = "plan_change".into();
        assert_eq!(record_limit_resets(&c, &out).unwrap(), 0);
        assert_eq!(used(), vec![(1, None), (2, None), (3, Some(50_000))]);
    }
}
