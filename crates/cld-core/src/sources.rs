//! Quota and metadata sources S1-S4, S6, S7 (contract section 1). All readers are tolerant and
//! idempotent. Secrets are never read: from `~/.claude.json` only `oauthAccount` and
//! `cachedUsageUtilization` are deserialised, and the e-mail address stays in memory.

use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::{params, Connection};
use serde::Deserialize;

use crate::config::Config;
use crate::db;
use crate::util;

// ---------------------------------------------------------------------------------------------
// Account (~/.claude.json)
// ---------------------------------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(default)]
struct ClaudeJson {
    #[serde(rename = "oauthAccount")]
    oauth_account: Option<OauthAccount>,
    #[serde(rename = "cachedUsageUtilization")]
    cached_usage: Option<CachedUsage>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct OauthAccount {
    #[serde(rename = "organizationUuid")]
    organization_uuid: Option<String>,
    #[serde(rename = "accountUuid")]
    account_uuid: Option<String>,
    #[serde(rename = "emailAddress")]
    email_address: Option<String>,
    #[serde(rename = "organizationRateLimitTier")]
    tier: Option<String>,
    #[serde(rename = "hasExtraUsageEnabled")]
    has_extra_usage: Option<bool>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct CachedUsage {
    #[serde(rename = "fetchedAtMs")]
    fetched_at_ms: Option<i64>,
    #[serde(rename = "accountUuid")]
    account_uuid: Option<String>,
    utilization: Option<serde_json::Value>,
}

/// What we know about the signed-in account. `email` is kept in memory only.
#[derive(Default, Clone)]
pub struct Account {
    pub org: Option<String>,
    pub tier: Option<String>,
    pub extra_usage: Option<bool>,
    account_hash: Option<String>,
    email: Option<String>,
    cache: Option<CachedUsage>,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account").field("org", &self.org).field("tier", &self.tier).finish_non_exhaustive()
    }
}

pub fn read_account(path: &Path) -> Account {
    let Ok(text) = std::fs::read(path) else { return Account::default() };
    let Ok(cj) = serde_json::from_slice::<ClaudeJson>(&text) else {
        crate::log_warn!("account: ~/.claude.json unreadable");
        return Account::default();
    };
    let oa = cj.oauth_account.unwrap_or_default();
    Account {
        org: oa.organization_uuid.as_deref().filter(|s| !s.is_empty()).map(util::short_hash),
        tier: oa.tier,
        extra_usage: oa.has_extra_usage,
        account_hash: oa.account_uuid.as_deref().map(util::short_hash),
        email: oa.email_address.map(|e| e.trim().to_ascii_lowercase()),
        cache: cj.cached_usage,
    }
}

/// Plan id from the organisation tier.
pub fn plan_from_tier(tier: &str) -> Option<&'static str> {
    let t = tier.to_ascii_lowercase();
    if t.contains("max_20x") {
        Some("ultra")
    } else if t.contains("max_5x") {
        Some("max")
    } else if t.contains("pro") || t == "default_claude_ai" {
        Some("pro")
    } else {
        None
    }
}

/// Refresh the account facts kept in kv (org hash, tier, extra usage).
pub fn store_account(conn: &Connection, a: &Account) -> Result<()> {
    if let Some(o) = &a.org {
        db::kv_set(conn, "account.org", o)?;
    }
    if let Some(t) = &a.tier {
        db::kv_set(conn, "account.tier", t)?;
    }
    if let Some(x) = a.extra_usage {
        db::kv_set(conn, "account.extra_usage", if x { "1" } else { "0" })?;
    }
    Ok(())
}

pub fn current_org(conn: &Connection) -> Option<String> {
    db::kv_get(conn, "account.org")
}

/// Cheap "did this file change" check stored in kv: returns true when (mtime, size) differs.
fn changed(conn: &Connection, key: &str, path: &Path) -> bool {
    let Ok(m) = std::fs::metadata(path) else { return false };
    let sig = format!("{}:{}:{}", m.mtime(), m.mtime_nsec(), m.size());
    if db::kv_get(conn, key).as_deref() == Some(sig.as_str()) {
        return false;
    }
    let _ = db::kv_set(conn, key, &sig);
    true
}

fn forget(conn: &Connection, key: &str) {
    let _ = db::kv_del(conn, key);
}

// ---------------------------------------------------------------------------------------------
// S2: <Claude Desktop dir>/plan-usage-history.json (~/.config/Claude, macOS ~/Library/Application Support/Claude)
// ---------------------------------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(default)]
struct History {
    version: Option<i64>,
    samples: Vec<HistSample>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct HistSample {
    t: Option<f64>,
    org: Option<String>,
    u: std::collections::BTreeMap<String, Option<f64>>,
}

pub fn history_meter(code: &str) -> String {
    match code {
        "sd" => "weekly_all".into(),
        "fh" => "session_5h".into(),
        "so" => "weekly_scoped:opus".into(),
        "sn" => "weekly_scoped:sonnet".into(),
        k => format!("weekly_other:{k}"),
    }
}

/// Import every sample of the Desktop history file. Returns the number of new samples.
pub fn import_desktop_history(conn: &Connection, path: &Path, cur_org: Option<&str>, force: bool) -> Result<usize> {
    if !path.exists() {
        return Ok(0);
    }
    let key = "src.desktop_history";
    if !changed(conn, key, path) && !force {
        return Ok(0);
    }
    let mut text = std::fs::read(path)?;
    let h: History = match serde_json::from_slice(&text) {
        Ok(h) => h,
        Err(_) => {
            // The writer renames atomically, but retry once in case we raced a non-atomic writer.
            std::thread::sleep(std::time::Duration::from_millis(200));
            text = std::fs::read(path)?;
            match serde_json::from_slice(&text) {
                Ok(h) => h,
                Err(e) => {
                    forget(conn, key);
                    return Err(e).context(cld_engine::trs!("plan-usage-history.json illisible", "plan-usage-history.json is unreadable"));
                }
            }
        }
    };
    if let Some(v) = h.version {
        if v != 2 {
            crate::log_warn!("desktop history: unexpected version {v}");
        }
    }
    let tx = conn.unchecked_transaction()?;
    let mut n = 0;
    for s in &h.samples {
        let Some(t) = s.t else { continue };
        let ts = (t / 1000.0).floor() as i64;
        let org = s.org.as_deref().filter(|o| !o.is_empty()).map(util::short_hash);
        let org = org.as_deref().or(cur_org);
        for (code, v) in &s.u {
            let Some(v) = v else { continue };
            if db::insert_sample(&tx, &history_meter(code), ts, "desktop_history", *v, None, org)? {
                n += 1;
            }
        }
    }
    tx.commit()?;
    Ok(n)
}

// ---------------------------------------------------------------------------------------------
// S3: ~/.claude.json cachedUsageUtilization
// ---------------------------------------------------------------------------------------------

/// (meter, pct, resets_at).
pub type MeterReading = (String, f64, Option<i64>);

/// Parse the cached usage body into readings, scoped allowance shares and the extra-usage flag.
pub fn parse_usage_body(u: &serde_json::Value) -> (Vec<MeterReading>, Vec<(String, f64)>, Option<bool>) {
    let mut out: Vec<MeterReading> = Vec::new();
    let mut shares = Vec::new();
    let mut limit_meters: Vec<Option<String>> = Vec::new();
    if let Some(limits) = u.get("limits").and_then(|l| l.as_array()) {
        for l in limits {
            let kind = l.get("kind").and_then(|k| k.as_str()).unwrap_or("");
            let pct = l.get("percent").and_then(|p| p.as_f64());
            let resets = l.get("resets_at").and_then(util::parse_resets_at);
            let meter = match kind {
                "weekly_all" => Some("weekly_all".to_string()),
                "weekly_scoped" => {
                    let scope = l.get("scope");
                    let name = scope
                        .and_then(|s| s.get("model"))
                        .and_then(|m| m.get("display_name"))
                        .and_then(|n| n.as_str())
                        .or_else(|| scope.and_then(|s| s.get("surface")).and_then(|m| m.get("display_name")).and_then(|n| n.as_str()));
                    name.map(|n| format!("weekly_scoped:{}", util::scope_family(n)))
                }
                "session" | "five_hour" | "session_5h" => Some("session_5h".to_string()),
                _ => None,
            };
            if let (Some(m), Some(p)) = (&meter, pct) {
                out.push((m.clone(), p, resets));
            }
            limit_meters.push(meter);
        }
    }
    let has = |out: &[MeterReading], m: &str| out.iter().any(|(k, _, _)| k == m);
    for (key, meter) in [
        ("seven_day", "weekly_all"),
        ("five_hour", "session_5h"),
        ("seven_day_opus", "weekly_scoped:opus"),
        ("seven_day_sonnet", "weekly_scoped:sonnet"),
    ] {
        if has(&out, meter) {
            continue;
        }
        if let Some(o) = u.get(key).filter(|o| o.is_object()) {
            if let Some(p) = o.get("utilization").and_then(|p| p.as_f64()) {
                out.push((meter.to_string(), p, o.get("resets_at").and_then(util::parse_resets_at)));
            }
        }
    }
    if let Some(arr) = u.get("weekly_scoped_shares").and_then(|a| a.as_array()) {
        for s in arr {
            let idx = s.get("limit_index").and_then(|i| i.as_u64()).map(|i| i as usize);
            let share = s.get("allowance_percent_of_weekly").and_then(|p| p.as_f64());
            if let (Some(i), Some(sh)) = (idx, share) {
                if let Some(Some(m)) = limit_meters.get(i) {
                    if sh > 0.0 && sh <= 100.0 {
                        shares.push((m.clone(), sh / 100.0));
                    }
                }
            }
        }
    }
    let extra = u.get("extra_usage").and_then(|x| x.get("is_enabled")).and_then(|b| b.as_bool());
    (out, shares, extra)
}

pub fn import_cli_cache(conn: &Connection, acct: &Account) -> Result<usize> {
    let Some(c) = &acct.cache else { return Ok(0) };
    if let (Some(a), Some(b)) = (&c.account_uuid, &acct.account_hash) {
        if &util::short_hash(a) != b {
            return Ok(0); // cache of another account
        }
    }
    let (Some(ms), Some(u)) = (c.fetched_at_ms, &c.utilization) else { return Ok(0) };
    let ts = ms / 1000;
    // the raw usage body (utilisation by meter and by surface), for future re-parsing
    db::insert_snapshot(conn, ts, "cli_cache", &u.to_string())?;
    let (meters, shares, extra) = parse_usage_body(u);
    let mut n = 0;
    for (m, p, r) in meters {
        if db::insert_sample(conn, &m, ts, "cli_cache", p, r, acct.org.as_deref())? {
            n += 1;
        }
    }
    for (m, s) in shares {
        db::kv_set(conn, &format!("allowance_share:{m}"), &s.to_string())?;
    }
    if let Some(x) = extra {
        if db::kv_i64(conn, "src.cli_cache.ts").unwrap_or(0) <= ts {
            db::kv_set(conn, "account.extra_usage", if x { "1" } else { "0" })?;
        }
    }
    db::kv_set(conn, "src.cli_cache.ts", &ts.to_string())?;
    Ok(n)
}

/// The organisation of Claude Desktop: the newest `claude-code-sessions/<account>/<org>/` directory
/// (its name is the organisation UUID that Desktop also writes in its usage history).
/// `~/.claude.json` is deliberately not used: it describes the account of the terminal CLI, which
/// may be another one.
pub fn desktop_org(desktop_dir: &Path) -> Option<String> {
    let root = desktop_dir.join("claude-code-sessions");
    let mut best: Option<(std::time::SystemTime, String)> = None;
    for acct in std::fs::read_dir(&root).ok()?.flatten() {
        let Ok(orgs) = std::fs::read_dir(acct.path()) else { continue };
        for org in orgs.flatten() {
            let Ok(md) = org.metadata() else { continue };
            if !md.is_dir() {
                continue;
            }
            // newest file inside the org directory (the directory mtime only moves on create/delete)
            let newest = std::fs::read_dir(org.path())
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|f| f.metadata().ok().and_then(|m| m.modified().ok()))
                .max()
                .or_else(|| md.modified().ok());
            let Some(t) = newest else { continue };
            let name = org.file_name().to_string_lossy().to_string();
            if best.as_ref().is_none_or(|(bt, _)| t > *bt) {
                best = Some((t, name));
            }
        }
    }
    best.map(|(_, n)| util::short_hash(&n))
}

/// Refresh the Desktop organisation kept in kv. Nothing is read from `~/.claude.json` (CLI account).
pub fn refresh_account(conn: &Connection, cfg: &Config, _force: bool) -> Result<(Account, usize)> {
    let org = desktop_org(&cfg.desktop_dir());
    if let Some(o) = &org {
        db::kv_set(conn, "account.org", o)?;
    }
    Ok((Account { org: org.or_else(|| current_org(conn)), ..Default::default() }, 0))
}

// ---------------------------------------------------------------------------------------------
// S4: statusline snapshot (~/.claude/token-optimizer/rate-limits.json)
// ---------------------------------------------------------------------------------------------

pub fn import_statusline(conn: &Connection, path: &Path, org: Option<&str>, force: bool) -> Result<usize> {
    if !path.exists() || (!changed(conn, "src.statusline", path) && !force) {
        return Ok(0);
    }
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?).context(cld_engine::trs!("rate-limits.json illisible", "rate-limits.json is unreadable"))?;
    let ts = match v.get("timestamp").and_then(|t| t.as_f64()) {
        Some(t) if t > 1e11 => (t / 1000.0) as i64,
        Some(t) => t as i64,
        None => std::fs::metadata(path).map(|m| m.mtime()).unwrap_or(0),
    };
    let mut n = 0;
    for (key, meter) in [("seven_day", "weekly_all"), ("five_hour", "session_5h"), ("spend_limit", "spend")] {
        if let Some(o) = v.get(key).filter(|o| o.is_object()) {
            let p = o.get("used_percentage").or_else(|| o.get("utilization")).and_then(|p| p.as_f64());
            if let Some(p) = p {
                let r = o.get("resets_at").and_then(util::parse_resets_at);
                if db::insert_sample(conn, meter, ts, "statusline", p, r, org)? {
                    n += 1;
                }
            }
        }
    }
    Ok(n)
}

// ---------------------------------------------------------------------------------------------
// S6: Desktop session metadata (titles, model, effort)
// ---------------------------------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(default)]
struct DesktopSession {
    #[serde(rename = "cliSessionId")]
    cli_session_id: Option<String>,
    title: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    cwd: Option<String>,
    branch: Option<String>,
}

fn walk_local_files(dir: &Path, depth: u32, out: &mut Vec<std::path::PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            walk_local_files(&p, depth + 1, out);
        } else if name.starts_with("local_") && name.ends_with(".json") {
            out.push(p);
        }
    }
}

pub fn import_desktop_sessions(conn: &Connection, desktop_dir: &Path, force: bool) -> Result<usize> {
    let root = desktop_dir.join("claude-code-sessions");
    let mut files = Vec::new();
    walk_local_files(&root, 0, &mut files);
    let mut n = 0;
    for f in files {
        // Skip the `waiting-input` copies: the canonical record sits next to the org directory.
        if f.components().any(|c| c.as_os_str() == "waiting-input") {
            continue;
        }
        let key = format!("src.s6.{}", util::short_hash(&f.to_string_lossy()));
        // Always record the signature (a forced pass too), so the next pass skips unchanged files.
        if !changed(conn, &key, &f) && !force {
            continue;
        }
        let Ok(text) = std::fs::read(&f) else { continue };
        let Ok(s) = serde_json::from_slice::<DesktopSession>(&text) else { continue };
        let Some(id) = s.cli_session_id.filter(|i| !i.is_empty()) else { continue };
        let title = s.title.map(|t| t.trim().chars().take(200).collect::<String>()).filter(|t| !t.is_empty());
        let label = s.cwd.as_deref().map(|c| c.trim_end_matches('/').rsplit('/').next().unwrap_or(c).to_string());
        conn.execute(
            "INSERT INTO session(id, project, project_label, entrypoint, git_branch, title, title_src, model, effort)
             VALUES(?1, ?2, ?3, 'claude-desktop', ?4, ?5, CASE WHEN ?5 IS NULL THEN 0 ELSE 2 END, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
               title = CASE WHEN excluded.title IS NOT NULL AND session.title_src <= 2 THEN excluded.title ELSE session.title END,
               title_src = CASE WHEN excluded.title IS NOT NULL AND session.title_src <= 2 THEN 2 ELSE session.title_src END,
               project = COALESCE(session.project, excluded.project),
               project_label = COALESCE(session.project_label, excluded.project_label),
               entrypoint = COALESCE(session.entrypoint, excluded.entrypoint),
               model = COALESCE(excluded.model, session.model),
               effort = COALESCE(excluded.effort, session.effort)",
            params![id, s.cwd, label, s.branch, title, s.model, s.effort.map(|e| util::norm_effort(Some(&e)).to_string())],
        )?;
        n += 1;
    }
    Ok(n)
}

// ---------------------------------------------------------------------------------------------
// S7: legacy ~/.claude-switch/logs/switch.log (one-off import)
// ---------------------------------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(default)]
struct SwitchUsage {
    email: Option<String>,
    five_hour: Option<f64>,
    seven_day: Option<f64>,
}

/// Import the usage polls of the current account. Only `logs/switch.log` is opened.
pub fn import_switch_log(conn: &Connection, switch_dir: &Path, acct: &Account) -> Result<(usize, usize)> {
    let path = switch_dir.join("logs/switch.log");
    let email = acct.email.clone().context(cld_engine::trs!("adresse du compte courant inconnue (~/.claude.json)", "address of the current account unknown (~/.claude.json)"))?;
    let mut text = String::new();
    std::fs::File::open(&path)
        .with_context(|| cld_engine::tr!("{} introuvable", "{} not found", path.display()))?
        .read_to_string(&mut text)
        .context(cld_engine::trs!("switch.log illisible", "switch.log is unreadable"))?;
    let marker = "usage: ok ";
    let tx = conn.unchecked_transaction()?;
    let (mut kept, mut inserted) = (0, 0);
    for line in text.lines() {
        let Some(i) = line.find(marker) else { continue };
        let Some(ts) = line.split_whitespace().next().and_then(util::parse_iso) else { continue };
        let Ok(u) = serde_json::from_str::<SwitchUsage>(&line[i + marker.len()..]) else { continue };
        if u.email.map(|e| e.trim().to_ascii_lowercase()) != Some(email.clone()) {
            continue;
        }
        kept += 1;
        for (m, v) in [("weekly_all", u.seven_day), ("session_5h", u.five_hour)] {
            if let Some(v) = v {
                if db::insert_sample(&tx, m, ts, "import:switch", v, None, acct.org.as_deref())? {
                    inserted += 1;
                }
            }
        }
    }
    tx.commit()?;
    Ok((kept, inserted))
}

// ---------------------------------------------------------------------------------------------
// S1: `cld ingest-usage` (push from the Claude mod)
// ---------------------------------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Push {
    pub v: Option<i64>,
    pub source: Option<String>,
    pub ts: Option<f64>,
    pub session_id: Option<String>,
    pub entrypoint: Option<String>,
    pub model: Option<String>,
    pub org: Option<String>,
    pub rate_limits: Vec<PushLimit>,
    pub windows: Vec<PushWindow>,
    pub extra_usage_enabled: Option<bool>,
    /// Outcome of the mod's look at the host's labelled windows ("Weekly · Fable"): "ok" |
    /// "empty" | "error" | "waiting"; `windows_error` is a short reason. For `cld doctor`.
    pub windows_probe: Option<String>,
    pub windows_error: Option<String>,
    /// True when no response of the pushing session has just arrived (a timer tick): its
    /// `rate_limits` come from the session's cache and may be hours old. They are stored under
    /// the source `<source>_idle`, which the engine lets confirm the meter but never move it.
    /// The labelled windows are read live from the host and keep the plain source.
    pub idle: Option<bool>,
}

#[derive(Deserialize, serde::Serialize, Default)]
#[serde(default)]
pub struct PushLimit {
    pub kind: Option<String>,
    pub percent_used: Option<f64>,
    pub resets_at: Option<serde_json::Value>,
}

#[derive(Deserialize, serde::Serialize, Default)]
#[serde(default)]
pub struct PushWindow {
    pub label: Option<String>,
    pub percent_used: Option<f64>,
    pub resets_at: Option<serde_json::Value>,
}

pub fn window_meter(label: &str) -> Option<String> {
    let l = label.trim().to_lowercase();
    if l.contains("session") || l.contains("5-hour") || l.contains("5 h") || l.contains("five") {
        return Some("session_5h".into());
    }
    let rest = l.strip_prefix("weekly").or_else(|| l.strip_prefix("hebdo"))?;
    // Separators seen from the host: "Weekly · Fable", "Weekly - Fable"; also tolerate dashes and bullets.
    let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || "·-–—:•|/".contains(c)).trim();
    if rest.is_empty() || rest.starts_with("all") || rest.starts_with("tous") {
        Some("weekly_all".into())
    } else {
        Some(format!("weekly_scoped:{}", util::scope_family(rest)))
    }
}

fn clean_source(s: &str) -> String {
    let s: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "_:-".contains(*c))
        .take(32)
        .collect::<String>()
        .to_ascii_lowercase();
    if s.is_empty() {
        "mod".into()
    } else {
        s
    }
}

/// Store a push. Returns the number of samples written.
pub fn ingest_push(conn: &Connection, p: &Push, now: i64, scope: &[String]) -> Result<usize> {
    // Only the surfaces in scope (Claude Desktop by default): a terminal CLI may run on another account.
    if !scope.is_empty() && !p.entrypoint.as_deref().is_some_and(|e| scope.iter().any(|s| s == e)) {
        return Ok(0);
    }
    let ts = p.ts.filter(|t| t.is_finite() && *t > 0.0).map(|t| if t > 1e11 { t / 1000.0 } else { t } as i64).unwrap_or(now);
    let source = clean_source(p.source.as_deref().unwrap_or("mod"));
    let org = p.org.as_deref().filter(|o| !o.is_empty()).map(|o| if o.len() == 12 { o.to_string() } else { util::short_hash(o) });
    let org = org.or_else(|| current_org(conn));
    if !p.rate_limits.is_empty() || !p.windows.is_empty() {
        // the quota part of the push (no session id), for future re-parsing
        let raw = serde_json::json!({
            "rate_limits": p.rate_limits,
            "windows": p.windows,
            "extra_usage_enabled": p.extra_usage_enabled,
        });
        db::insert_snapshot(conn, ts, &format!("push:{source}"), &raw.to_string())?;
    }
    let idle_source = if p.idle == Some(true) { format!("{source}_idle") } else { source.clone() };
    // (meter, percent, window end, from the session's cache)
    let mut items: Vec<(String, f64, Option<i64>, bool)> = Vec::new();
    for l in &p.rate_limits {
        let meter = match l.kind.as_deref() {
            Some("seven_day") => "weekly_all".to_string(),
            Some("five_hour") => "session_5h".to_string(),
            Some("spend_limit") => "spend".to_string(),
            Some(k) if k.starts_with("seven_day_") => format!("weekly_scoped:{}", util::scope_family(&k[10..])),
            _ => continue,
        };
        if let Some(v) = l.percent_used.filter(|v| v.is_finite()) {
            items.push((meter, v, l.resets_at.as_ref().and_then(util::parse_resets_at), true));
        }
    }
    for w in &p.windows {
        let Some(meter) = w.label.as_deref().and_then(window_meter) else { continue };
        if let Some(v) = w.percent_used.filter(|v| v.is_finite()) {
            // Labelled windows override a rate_limits entry of the same meter (they are finer for scoped meters).
            items.retain(|(m, _, _, _)| m != &meter);
            items.push((meter, v, w.resets_at.as_ref().and_then(util::parse_resets_at), false));
        }
    }
    let mut n = 0;
    let tx = conn.unchecked_transaction()?;
    for (meter, v, r, cached) in items {
        let source = if cached { &idle_source } else { &source };
        let pct = ((v.clamp(0.0, 1000.0)) * 10.0).round() / 10.0;
        let prev: Option<(i64, f64, Option<i64>)> = tx
            .query_row(
                "SELECT ts, pct, resets_at FROM quota_sample WHERE meter = ?1 AND source = ?2 ORDER BY ts DESC LIMIT 1",
                params![meter, source],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok();
        if let Some((pts, ppct, pr)) = prev {
            if (ts - pts).abs() < 60 && (ppct - pct).abs() < 1e-9 && pr == r {
                continue;
            }
        }
        if db::insert_sample(&tx, &meter, ts, source, pct, r, org.as_deref())? {
            n += 1;
        }
    }
    if let Some(x) = p.extra_usage_enabled {
        db::kv_set(&tx, "account.extra_usage", if x { "1" } else { "0" })?;
    }
    db::kv_set(&tx, &format!("src.push.{source}"), &ts.to_string())?;
    if let Some(st) = p.windows_probe.as_deref() {
        let clean = |s: &str, n: usize| s.chars().filter(|c| !c.is_control()).take(n).collect::<String>();
        let err = p.windows_error.as_deref().map(|e| clean(e, 80)).unwrap_or_default();
        db::kv_set(&tx, &format!("src.push.{source}.windows"), &format!("{ts}\t{}\t{err}", clean(st, 16)))?;
    }
    tx.commit()?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_mapping() {
        assert_eq!(history_meter("sd"), "weekly_all");
        assert_eq!(history_meter("fh"), "session_5h");
        assert_eq!(history_meter("so"), "weekly_scoped:opus");
        assert_eq!(history_meter("sn"), "weekly_scoped:sonnet");
        assert_eq!(history_meter("xu"), "weekly_other:xu");
        assert_eq!(window_meter("Weekly · all models").as_deref(), Some("weekly_all"));
        assert_eq!(window_meter("Weekly · Fable").as_deref(), Some("weekly_scoped:fable"));
        assert_eq!(window_meter("Weekly · Opus 5").as_deref(), Some("weekly_scoped:opus"));
        assert_eq!(window_meter("Weekly - all models").as_deref(), Some("weekly_all"));
        assert_eq!(window_meter("Weekly - Fable").as_deref(), Some("weekly_scoped:fable"));
        assert_eq!(window_meter("Weekly – Fable").as_deref(), Some("weekly_scoped:fable"));
        assert_eq!(window_meter("weekly-Fable").as_deref(), Some("weekly_scoped:fable"));
        assert_eq!(window_meter("Current session").as_deref(), Some("session_5h"));
        assert_eq!(window_meter("Something else"), None);
        assert_eq!(plan_from_tier("default_claude_max_20x"), Some("ultra"));
        assert_eq!(plan_from_tier("default_claude_max_5x"), Some("max"));
        assert_eq!(plan_from_tier("pro"), Some("pro"));
    }

    #[test]
    fn usage_body() {
        let u = serde_json::json!({
            "five_hour": null,
            "seven_day": {"utilization": 29.0, "resets_at": "2026-11-19T20:00:00.047510+00:00"},
            "extra_usage": {"is_enabled": false},
            "limits": [
              {"kind": "weekly_all", "percent": 29, "resets_at": "2026-11-19T20:00:00.047510+00:00", "scope": null},
              {"kind": "weekly_scoped", "percent": 57, "resets_at": "2026-11-19T20:00:00.047667+00:00",
               "scope": {"model": {"id": null, "display_name": "Fable"}, "surface": null}}],
            "weekly_scoped_shares": [{"limit_index": 1, "used_percent_of_weekly": 29, "allowance_percent_of_weekly": 50}]
        });
        let (m, s, x) = parse_usage_body(&u);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0], ("weekly_all".to_string(), 29.0, Some(1_795_118_400)));
        assert_eq!(m[1].0, "weekly_scoped:fable");
        assert_eq!(s, vec![("weekly_scoped:fable".to_string(), 0.5)]);
        assert_eq!(x, Some(false));
        // Legacy keys only.
        let (m, _, _) = parse_usage_body(&serde_json::json!({"seven_day": {"utilization": 33, "resets_at": null},
            "five_hour": {"utilization": 12.5, "resets_at": 1794513600}}));
        assert_eq!(m, vec![("weekly_all".to_string(), 33.0, None), ("session_5h".to_string(), 12.5, Some(1_794_513_600))]);
    }

    /// A timer tick of an idle session: its cached `rate_limits` go under `mod_idle`, the
    /// host's labelled windows (read live) keep the plain source, and the probe outcome is kept.
    #[test]
    fn idle_push_is_stored_apart() {
        let c = db::open_memory().unwrap();
        let p: Push = serde_json::from_str(
            r#"{"v":1,"source":"mod","ts":1794515000,"idle":true,"windows_probe":"error","windows_error":"server not connected",
               "rate_limits":[{"kind":"seven_day","percent_used":14,"resets_at":"2026-11-19T20:00:00Z"}]}"#,
        )
        .unwrap();
        assert_eq!(ingest_push(&c, &p, 0, &[]).unwrap(), 1);
        let src: String = c.query_row("SELECT source FROM quota_sample WHERE meter='weekly_all'", [], |r| r.get(0)).unwrap();
        assert_eq!(src, "mod_idle");
        assert_eq!(db::kv_get(&c, "src.push.mod.windows").as_deref(), Some("1794515000\terror\tserver not connected"));
        let p: Push = serde_json::from_str(
            r#"{"v":1,"source":"mod","ts":1794515300,"idle":true,"windows_probe":"ok",
               "rate_limits":[{"kind":"seven_day","percent_used":14}],
               "windows":[{"label":"Weekly · all models","percent_used":40},{"label":"Weekly · Fable","percent_used":61}]}"#,
        )
        .unwrap();
        assert_eq!(ingest_push(&c, &p, 0, &[]).unwrap(), 2);
        let rows: Vec<(String, String, f64)> = c
            .prepare("SELECT meter, source, pct FROM quota_sample WHERE ts = 1794515300 ORDER BY meter")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(rows, vec![("weekly_all".into(), "mod".into(), 40.0), ("weekly_scoped:fable".into(), "mod".into(), 61.0)]);
    }

    #[test]
    fn push_and_dedupe() {
        let c = db::open_memory().unwrap();
        db::kv_set(&c, "account.org", "a1b2c3d4e5f6").unwrap();
        let p: Push = serde_json::from_str(
            r#"{"v":1,"source":"mod","ts":1794515000,"rate_limits":[{"kind":"seven_day","percent_used":32.44,"resets_at":"2026-11-19T20:00:00Z"}],
               "windows":[{"label":"Weekly · Fable","percent_used":61,"resets_at":"2026-11-19T20:00:00.813Z"}],"extra_usage_enabled":false}"#,
        )
        .unwrap();
        assert_eq!(ingest_push(&c, &p, 0, &[]).unwrap(), 2);
        let (pct, org, r): (f64, String, i64) = c
            .query_row("SELECT pct, org, resets_at FROM quota_sample WHERE meter='weekly_all'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        assert_eq!((pct, org.as_str(), r), (32.4, "a1b2c3d4e5f6", 1_795_118_400));
        // Same values 30 s later: dropped. Changed value: kept.
        let mut p2 = p;
        p2.ts = Some(1_794_515_030.0);
        assert_eq!(ingest_push(&c, &p2, 0, &[]).unwrap(), 0);
        p2.rate_limits[0].percent_used = Some(33.0);
        assert_eq!(ingest_push(&c, &p2, 0, &[]).unwrap(), 1);
        // 70 s later identical: kept.
        p2.ts = Some(1_794_515_100.0);
        assert_eq!(ingest_push(&c, &p2, 0, &[]).unwrap(), 2);
    }
}
