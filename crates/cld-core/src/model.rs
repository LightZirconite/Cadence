//! JSON documents served by `cld api …` (contract sections 6 and 7). `engine` embeds
//! `cld_engine::EngineOutput` verbatim.

use std::collections::BTreeMap;

use cld_engine::EngineOutput;
use serde::{Deserialize, Serialize};

pub const SCHEMA: u32 = 1;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dashboard {
    pub schema: u32,
    pub generated_at: i64,
    pub app_version: String,
    /// Language of the texts: "fr" or "en" (the app shows its own texts in it too).
    pub lang: String,
    pub tz: String,
    pub account: AccountInfo,
    pub collector: Collector,
    pub engine: EngineOutput,
    pub today: Today,
    pub live: Live,
    pub alerts: Vec<Alert>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountInfo {
    pub plan_id: String,
    pub plan_label: String,
    pub price_eur: f64,
    pub extra_usage_enabled: bool,
    pub org: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Collector {
    pub daemon_running: bool,
    pub last_cycle_ts: i64,
    pub last_quota_ts: i64,
    pub quota_sources: Vec<QuotaSource>,
    pub events_total: u64,
    pub sessions_total: u64,
    pub first_event_ts: i64,
    pub last_event_ts: i64,
    pub db_bytes: u64,
    pub initial_import: InitialImport,
    pub problems: Vec<Problem>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuotaSource {
    pub source: String,
    pub last_ts: i64,
    pub meters: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InitialImport {
    pub done: bool,
    pub files_done: u64,
    pub files_total: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Problem {
    pub id: String,
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Today {
    pub date: String,
    pub pts: f64,
    pub cost_usd: f64,
    pub session_hours: f64,
    pub requests: u64,
    pub output_tokens: u64,
    /// Hours of the day led by the user: distinct minutes in which a session worked within five
    /// minutes of a prompt typed by the user.
    pub human_hours: f64,
    /// Hours of the day in which only autonomous work ran (active minutes led by nobody).
    pub autonomous_hours: f64,
    pub top_projects: Vec<TopProject>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TopProject {
    pub project: String,
    pub pts: f64,
    pub cost_usd: f64,
    pub share: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Live {
    pub window_minutes: u32,
    pub local_pts_per_h: f64,
    pub meter_pts_per_h: f64,
    pub non_local_pts_per_h: f64,
    pub sessions: Vec<LiveSession>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveSession {
    pub session: String,
    pub title: String,
    pub project: String,
    pub entrypoint: String,
    pub mode: String,
    pub agents: u32,
    pub pts_per_h: f64,
    pub cost_usd_10m: f64,
    pub requests_10m: u32,
    pub last_ts: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alert {
    pub id: String,
    pub ts: i64,
    pub tone: String,
    pub title: String,
    pub body: String,
}

// ---------------------------------------------------------------------------------------------
// Other API methods
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Breakdown {
    pub from: i64,
    pub to: i64,
    pub by: String,
    pub total: BreakdownTotal,
    pub rows: Vec<BreakdownRow>,
    /// Reminder that `pts` are estimated from local tokens only.
    pub note: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BreakdownTotal {
    pub pts: f64,
    pub cost_usd: f64,
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub requests: u64,
    pub session_hours: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BreakdownRow {
    pub key: String,
    pub label: String,
    pub pts: f64,
    pub cost_usd: f64,
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub requests: u64,
    pub session_hours: f64,
    /// Distinct minutes of the row's requests led by the user (see `Today.human_hours`), in hours.
    pub human_hours: f64,
    /// Distinct minutes of the row's requests led by nobody, in hours.
    pub autonomous_hours: f64,
    pub share: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Timeline {
    pub bucket: String,
    pub points: Vec<TimelinePoint>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimelinePoint {
    pub ts: i64,
    pub pts: f64,
    pub non_local_pts: f64,
    pub by_family: BTreeMap<String, f64>,
    pub cost_usd: f64,
    pub requests: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sessions {
    pub rows: Vec<SessionRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionRow {
    pub session: String,
    pub title: String,
    pub project: String,
    pub entrypoint: String,
    pub mode: String,
    pub start: i64,
    pub end: i64,
    pub session_hours: f64,
    pub agents: u32,
    pub requests: u64,
    pub pts: f64,
    pub cost_usd: f64,
    pub output: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Heatmap {
    pub weeks: u32,
    /// 7 rows (Monday first) x 24 local hours, mean points per week.
    pub cells: Vec<Vec<f64>>,
    pub max: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tokens {
    pub from: i64,
    pub to: i64,
    pub total: TokenTotal,
    pub by_family: Vec<FamilyTokens>,
    /// cache_read / (input + cache_write + cache_read).
    pub cache_hit_ratio: f64,
    pub avg_output_per_request: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TokenTotal {
    pub input: u64,
    pub output: u64,
    pub cache_write_5m: u64,
    pub cache_write_1h: u64,
    pub cache_read: u64,
    pub requests: u64,
    pub cost_usd: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FamilyTokens {
    pub family: String,
    pub input: u64,
    pub output: u64,
    pub cache_write_5m: u64,
    pub cache_write_1h: u64,
    pub cache_read: u64,
    pub requests: u64,
    pub cost_usd: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ForecastLog {
    pub meter: String,
    pub window_start: i64,
    pub window_end: i64,
    /// True once the window is over.
    pub complete: bool,
    /// Highest observed value of the window, once it is over.
    pub final_pct: Option<f64>,
    pub points: Vec<ForecastLogRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ForecastLogRow {
    pub ts: i64,
    pub used: f64,
    pub p10: f64,
    pub p50: f64,
    pub p90: f64,
    pub p_hit: f64,
    pub method: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Doctor {
    pub checks: Vec<Check>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    pub id: String,
    pub ok: bool,
    pub title: String,
    pub detail: String,
    /// What to do when the check fails (null when there is nothing to do).
    pub fix: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CalendarList {
    pub rows: Vec<CalendarRow>,
}

/// Day modes set with `cld api day-set` (`cld api day-list`): the days of the current and the
/// next window that are not "normal".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DayList {
    pub rows: Vec<DayModeRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DayModeRow {
    /// Local date of the day (it starts at `day_start_hour`), "YYYY-MM-DD".
    pub date: String,
    /// "intense" | "away".
    pub mode: String,
}

/// Answer of `cld api day-set`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DaySet {
    pub ok: bool,
}

/// Limit resets the user declared (`cld api reset-list`): those still usable, then the ones
/// used or expired in the last 30 days.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GrantList {
    pub rows: Vec<GrantRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GrantRow {
    pub id: i64,
    /// "weekly" | "scoped:<family>".
    pub kind: String,
    /// "Reset hebdomadaire", "Reset Fable".
    pub label: String,
    /// When it expires unused (null when unknown).
    pub expires_at: Option<i64>,
    pub created_at: i64,
    /// When it was used (null while it is not): seen on the meter, or marked by hand.
    pub used_at: Option<i64>,
    /// Local day on which the user plans to use it, "YYYY-MM-DD" (null when none).
    pub planned_day: Option<String>,
    /// "available" | "used" | "expired".
    pub state: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CalendarRow {
    pub id: i64,
    pub start_ts: i64,
    pub end_ts: i64,
    pub regime: String,
    pub label: String,
}
