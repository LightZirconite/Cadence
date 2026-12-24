//! Authoritative data contract between `cld-core` (I/O, storage) and `cld-engine` (pure math).
//!
//! The JSON served by `cld api dashboard` embeds [`EngineOutput`] verbatim, so every field name
//! here is part of the public contract used by the Qt app, the Claude mod and the CLI.
//! Do not rename or remove a field without updating `docs/spec/contract.md` and `fixtures/`.
//!
//! Conventions
//! - Timestamps: unix seconds, UTC (`i64`). Series points carry timestamps as `f64` inside arrays.
//! - Meter values: percentage points, 0..100 (`f64`). Projected *demand* may exceed 100.
//! - "pts" always means percentage points of the meter under discussion.
//! - `cost_usd`: API-equivalent cost of tokens (price table applied by the core).
//! - A "window" is one quota period of a meter (one week for weekly meters).
//! - A "mode" is `"<family>:<effort>"`, e.g. `"fable:high"`, `"opus:medium"`, `"sonnet:unknown"`.
//! - A "session-hour" is one hour of activity of one root session (its subagents roll up into it).

use serde::{Deserialize, Serialize};

// =============================================================================================
// INPUT
// =============================================================================================

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineInput {
    /// Evaluation time.
    pub now: i64,
    /// IANA time zone used for local-time features (weekday/hour, day rollover), e.g. "Europe/Paris".
    pub tz: String,
    /// Quota meters. The first weekly meter without `parent` is the *primary* meter.
    pub meters: Vec<MeterInput>,
    /// Local token usage per absolute hour and model family (sparse, sorted by `hour_ts`).
    pub hours: Vec<HourUsage>,
    /// Local usage per absolute hour and mode of the root session (sparse, sorted by `hour_ts`).
    pub mode_hours: Vec<ModeHour>,
    /// Plan catalogue (for the plan advisor).
    pub plans: Vec<PlanSpec>,
    /// `PlanSpec.id` of the plan the account is on.
    pub current_plan: String,
    /// User-declared periods overriding regime detection.
    pub calendar: Vec<CalendarSpan>,
    /// Limit resets the user holds and has not used yet ("Reset for free" in Claude's settings).
    pub grants: Vec<ResetGrant>,
    /// When the user changed subscription (ascending): the meter restarts then too, and that
    /// fall is not a limit reset.
    pub plan_changes: Vec<i64>,
    pub config: EngineConfig,
}

/// A limit reset granted by Claude that the user can spend by hand, declared by the user.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResetGrant {
    pub id: i64,
    /// "weekly" (every weekly meter back to zero) | "scoped:<family>" (gives back the weekly
    /// usage spent on that family, e.g. "scoped:fable").
    pub kind: String,
    /// When it expires unused; None when unknown.
    pub expires_at: Option<i64>,
    /// Start of the local day on which the user plans to use it (a day of the plan, like the
    /// "away" and "intense" day modes); None when no day is planned.
    pub planned_at: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeterInput {
    /// "weekly_all" | "weekly_scoped:<family>" | "session_5h" | any other key the core discovers.
    pub key: String,
    /// Display label (French), e.g. "Hebdo · tous modèles".
    pub label: String,
    /// Model families counted by this meter. Empty = every family.
    pub families: Vec<String>,
    /// Nominal window length in seconds (604800 for weekly meters, 18000 for a 5-hour meter).
    pub window_s: i64,
    /// End of the current window when known.
    pub resets_at: Option<i64>,
    /// Key of the meter this one is a share of (e.g. "weekly_all" for a scoped meter).
    pub parent: Option<String>,
    /// Allowance of this meter as a fraction of the parent's allowance (0.5 = half).
    pub allowance_share: Option<f64>,
    /// Observed samples, ascending `ts`, covering up to `config.history_windows` windows.
    pub samples: Vec<MeterSample>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeterSample {
    pub ts: i64,
    pub pct: f64,
    /// Window end reported together with this sample, when the source provides it.
    pub resets_at: Option<i64>,
    /// "mod" | "api" | "statusline" | "cli_cache" | "desktop_history" | "import:<name>".
    pub source: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HourUsage {
    /// Start of the hour (multiple of 3600).
    pub hour_ts: i64,
    /// "fable" | "opus" | "sonnet" | "haiku" | "other".
    pub family: String,
    pub cost_usd: f64,
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub requests: u32,
    /// Distinct minutes of the hour with at least one request of this family (0..=60).
    pub active_minutes: u16,
    /// Minutes of the hour led by the user, any family (the same value on every family row of the
    /// hour, 0..=60): a root session made a request in the minute of a real user prompt or in the
    /// five minutes after one. The engine does not use it yet; it is recorded for future tuning.
    pub human_minutes: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModeHour {
    pub hour_ts: i64,
    /// Mode of the root session: "<family>:<effort>", effort in low|medium|high|xhigh|max|unknown.
    pub mode: String,
    /// Sum over root sessions in this mode of their distinct active minutes in the hour
    /// (three parallel sessions active for 10 minutes each = 30).
    pub session_minutes: u32,
    /// Full cost of those root sessions in the hour, subagents included, split by the model
    /// family that actually produced the tokens.
    pub cost: Vec<FamilyCost>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FamilyCost {
    pub family: String,
    pub cost_usd: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanSpec {
    /// "pro" | "max_5x" | "max_20x" | ...
    pub id: String,
    pub label: String,
    pub price_eur: f64,
    /// Relative weekly capacity on a common scale (e.g. pro = 1, max_5x = 5, max_20x = 20).
    pub capacity: f64,
    /// False for tiers the user cannot subscribe to (shown for information only).
    pub selectable: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CalendarSpan {
    pub start_ts: i64,
    pub end_ts: i64,
    /// "busy" (school / work days away from the keyboard) | "free" (holidays) | "away" (no usage
    /// expected) | "intense" (the user intends to consume a lot: "à fond").
    /// A span of any length: `away` and `intense` weigh every hour they cover (day modes);
    /// `busy`, `free` and `away` also label a whole window they cover by more than half.
    pub regime: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineConfig {
    /// Points kept unused on purpose: target = 100 - margin.
    pub safety_margin_pts: f64,
    /// Maximum number of past windows used.
    pub history_windows: u32,
    /// Monte Carlo draws for the live forecast.
    pub mc_draws: u32,
    /// PRNG seed (the engine must be deterministic for a given input).
    pub seed: u64,
    /// Local hour at which the user's "day" rolls over (late-night work belongs to the previous day).
    pub day_start_hour: u8,
    /// Weekday daytime span [from, to) in local hours used to tell busy weeks from free weeks.
    pub busy_hours_from: u8,
    pub busy_hours_to: u8,
    /// Display-only conversion.
    pub usd_to_eur: f64,
    /// Prior points-per-USD for the primary meter when no overlap data exists yet.
    pub default_pts_per_usd: Option<f64>,
    /// Fallback relative cost of effort levels versus "medium", used only when a mode has too little history.
    pub effort_multipliers: Vec<EffortMultiplier>,
    /// Hyper-parameters chosen by a previous `tune()` run; `None` = defaults.
    pub tuned: Option<Hyper>,
    /// Language of generated sentences ("fr").
    pub lang: String,
    /// Weight of an hour inside an `intense` calendar span (1 = a normal hour).
    pub intense_factor: f64,
    /// Weight of an hour inside an `away` calendar span.
    pub away_factor: f64,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            safety_margin_pts: 3.0,
            history_windows: 26,
            mc_draws: 4000,
            seed: 0x00C1_D0E1_9A5E_D5EE,
            day_start_hour: 4,
            busy_hours_from: 8,
            busy_hours_to: 17,
            usd_to_eur: 0.92,
            default_pts_per_usd: None,
            effort_multipliers: vec![
                EffortMultiplier { effort: "low".into(), factor: 0.55 },
                EffortMultiplier { effort: "medium".into(), factor: 1.0 },
                EffortMultiplier { effort: "high".into(), factor: 1.6 },
                EffortMultiplier { effort: "xhigh".into(), factor: 2.3 },
                EffortMultiplier { effort: "max".into(), factor: 3.2 },
            ],
            tuned: None,
            lang: "fr".into(),
            intense_factor: 2.0,
            away_factor: 0.05,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EffortMultiplier {
    pub effort: String,
    pub factor: f64,
}

/// Tunable hyper-parameters of the analog forecaster (see docs/spec/engine.md section 6 and 10).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hyper {
    /// Credibility constant (points) of the "this week's intensity so far" signal.
    pub kappa: f64,
    /// Bandwidth of the daily-shape similarity kernel.
    pub sim_sigma: f64,
    /// Recency decay constant, in windows.
    pub recency_tau: f64,
    /// Multiplier of the residual log-normal noise.
    pub noise_scale: f64,
    /// Signed elasticity of the rest of the week to the intensity so far: above 0, a week that
    /// started hot stays hot; below 0, the user slows down after a burst; 0 = no inference.
    pub eta: f64,
}

impl Default for Hyper {
    /// `eta` is 0: neutral until `tune()` finds evidence either way (on the real history the
    /// week of 2026-10-29 had 43 points after a day and ended at 95: the burst did not last).
    /// `kappa` (40 rather than 15: `tune()` chose 40 on every synthetic run) only matters once
    /// `eta` is not 0.
    fn default() -> Self {
        Self { kappa: 40.0, sim_sigma: 1.0, recency_tau: 10.0, noise_scale: 1.0, eta: 0.0 }
    }
}

// =============================================================================================
// OUTPUT
// =============================================================================================

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineOutput {
    pub generated_at: i64,
    pub engine_version: String,
    /// One entry per input meter, same order.
    pub meters: Vec<MeterOutput>,
    pub regime: RegimeOutput,
    /// The single most important message for the user right now.
    pub advice: Advice,
    /// The limit resets the user holds, and what to do with each of them now.
    pub resets: ResetsOutput,
    pub modes: ModesOutput,
    pub plan: PlanAdvice,
    /// Token-to-points exchange rates, one entry per meter.
    pub rates: Vec<RateFit>,
    /// History of the primary meter's windows, newest first (current window included, `complete = false`).
    pub windows: Vec<WindowSummary>,
    pub accuracy: Accuracy,
    /// Human-readable diagnostics (French); never fatal.
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeterOutput {
    pub key: String,
    pub label: String,
    pub window_start: i64,
    pub window_end: i64,
    /// Elapsed fraction of the window, 0..1.
    pub elapsed_frac: f64,
    /// Last observed value.
    pub used_pct: f64,
    /// Continuous estimate at `now` (last observation + estimated consumption since).
    pub used_pct_est: f64,
    /// Points consumed since `window_start`, counted across off-cycle resets (equals the meter otherwise).
    pub demand_so_far: f64,
    /// Time of the last reset of this meter (normally `window_start`).
    pub last_reset_ts: i64,
    /// True when this meter has no sample of its own in the current window and is estimated from tokens.
    pub estimated: bool,
    pub last_sample_ts: i64,
    /// True when the last sample is too old to be trusted (see spec).
    pub stale: bool,
    pub burn: Burn,
    pub forecast: Forecast,
    pub pace: Pace,
    pub series: Series,
    /// Points of the current window by model family, plus a "non_local" entry.
    pub split: Vec<FamilyShare>,
    /// Day-by-day plan of the current window, from its first day to the reset.
    pub days: Vec<DayPlan>,
    /// Limit resets used inside the current window, off the weekly slot ("Reset for free"),
    /// oldest first. The meter restarted from `to_pct`; `demand_so_far` keeps what was used before.
    pub resets: Vec<ResetEvent>,
}

/// A limit reset the user spent by hand, seen as a fall of the meter off its weekly slot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResetEvent {
    pub ts: i64,
    /// Meter value before the reset.
    pub from_pct: f64,
    /// What remained on the meter right after it: 0 for a full reset, the share used by the
    /// other models after a scoped (Fable) reset.
    pub to_pct: f64,
    /// `from_pct - to_pct`: points the reset made available again.
    pub given_back_pts: f64,
    /// "limit_reset" (back to zero) | "scoped_reset" (only a model's share was given back) |
    /// "plan_change" (back to zero around a change of subscription).
    pub kind: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Burn {
    pub pts_per_h_15m: f64,
    pub pts_per_h_60m: f64,
    /// Points consumed since the last day rollover (`day_start_hour`).
    pub pts_today: f64,
    pub pts_last_24h: f64,
    /// Naive linear ETA to 100 at the 60-minute rate, if that rate is positive and the ETA is before the reset.
    pub naive_hit_ts: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Forecast {
    /// "analog" | "linear" | "parent" (a scoped meter without history of its own, projected from
    /// its parent's forecast) | "none".
    pub method: String,
    /// Projected demand at the end of the window (may exceed 100). p10 <= p50 <= p90, all >= used.
    pub p10: f64,
    pub p50: f64,
    pub p90: f64,
    /// Probability of reaching 100 before the reset.
    pub p_hit: f64,
    /// Probability of being blocked: reaching 100 more than 2 hours before the end of a weekly
    /// window (1/84 of the length of a shorter one). Reaching it later costs nothing, the
    /// allowance is simply used up: every warning is about this figure, not `p_hit`.
    pub p_block: f64,
    /// What that means for the user, the one verdict every screen and alert goes by:
    /// "blocked" (at 100 with more than 2 hours left) | "will_block" (`p_block >= 0.5`) |
    /// "may_block" (`p_block >= 0.2`, except in the last seventh of the window, where a point
    /// kept is a point lost) | "full" (100 is only reached at the very end: the best outcome) |
    /// "room" (points will be left) | "unknown" (no forecast).
    pub outcome: String,
    /// Median / early (10th percentile) time of reaching 100 among the draws that reach it.
    pub hit_ts_p50: Option<i64>,
    pub hit_ts_p10: Option<i64>,
    /// max(0, 100 - p50).
    pub waste_pts_p50: f64,
    pub n_analogs: u32,
    /// Effective number of analog windows (1 / sum of squared weights).
    pub n_eff: f64,
    /// "low" | "medium" | "high".
    pub confidence: String,
    /// Typical absolute error of p50 at this point of the window, from the backtest.
    pub expected_abs_error: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pace {
    /// 100 - safety margin.
    pub target_pct: f64,
    /// Where the meter should be now to land exactly on target given the user's weekly rhythm.
    pub ideal_now_pct: f64,
    /// used - ideal. Positive = consuming faster than the ideal pace.
    pub delta_pts: f64,
    /// "ahead" | "on_track" | "behind".
    pub status: String,
    /// Points that can still be spent before the next day rollover while staying on target.
    pub today_budget_pts: f64,
    pub today_spent_pts: f64,
    /// Today's budget as it stood at the day rollover (same value as today's `DayPlan.planned_pts`).
    pub today_planned_pts: f64,
    /// Multiply the habitual intensity by this factor to land on target (None when undefined).
    pub throttle: Option<f64>,
    /// Points per session-hour needed to land on target over the expected remaining session-hours.
    pub needed_pts_per_session_h: Option<f64>,
    pub expected_session_h_remaining: f64,
    /// Plain rule of thumb: points per day not to exceed, on average, to reach the reset without
    /// hitting the limit: (target - used) / days remaining. With day modes it is the figure of a
    /// normal day: a day marked away counts for `away_factor` of a day, an intense one for
    /// `intense_factor`.
    pub max_pts_per_day: f64,
    pub days_remaining: f64,
    /// Days before 100 % at the usual rhythm (from the forecast); None when the limit is not
    /// expected before the reset.
    pub runway_days_usual: Option<f64>,
    /// Days before 100 % at the pace of the last 24 hours, counting only points of the current
    /// window; None during the first 24 hours after a reset, or when not reached before the reset.
    pub runway_days_recent: Option<f64>,
}

/// One local day of the current window in the day-by-day plan (days roll over at
/// `day_start_hour`; the first and last day are cut by the window bounds).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DayPlan {
    pub start: i64,
    pub end: i64,
    /// Short French label, e.g. "ven. 13".
    pub label: String,
    /// "past" | "today" | "future".
    pub when: String,
    /// The user's intent for the day: "normal" | "intense" | "away" (the calendar mode covering
    /// most of the day).
    pub mode: String,
    /// Points consumed that day (past days, and today so far).
    pub actual_pts: f64,
    /// Points that can be spent that day to land on the target, following the weekly rhythm and
    /// the day modes: the current, adapted value. Past days: what could be spent that morning,
    /// from the meter value at that moment and the usual rhythm (day modes left out, so that
    /// marking a day never moves a past one); on a day a limit reset was used, everything up to
    /// 100 before it plus that day's part of the new allowance. Today: already spent + still
    /// spendable. Future days: the remaining budget shared out by the rhythm.
    pub budget_pts: f64,
    /// The budget of that day as it stood at the start of today (today: at the day rollover, from
    /// the meter value at that moment). Spending more than planned today lowers the `budget_pts`
    /// of the following days below their `planned_pts`. Past days: equal to `budget_pts`.
    pub planned_pts: f64,
    /// Points the forecast median expects that day at the usual rhythm (today: from now).
    pub expected_pts: f64,
    /// Meter at the end of the day if the budgets are followed (reaches the target on the last day).
    pub end_pct_budget: f64,
    /// Meter at the end of the day at the usual rhythm (forecast median).
    pub end_pct_expected: f64,
    /// Past days: "ok" | "over" | "under" (actual against the budget; always "ok" before a limit
    /// reset, which gave back whatever was spent, and never "under" on a day declared away). Today: "over" once the points consumed exceed
    /// `planned_pts`, else "ok". Empty for future days.
    pub status: String,
    /// A limit reset was used that day: the meter restarted.
    pub reset_used: bool,
    /// The user plans to use a weekly limit reset at the start of this day: the budgets before
    /// it add up to 100 (the reset gives everything back), those from this day on to the target.
    pub planned_reset: bool,
    /// Points a weekly limit reset used at the start of this day (today: once the meter reaches
    /// 100, tonight at the latest) would add to what can be consumed before the weekly slot, at the fastest pace the history shows:
    /// `meter then + usable after - 100`, between 0 and 100. 0 for past days.
    pub reset_gain_pts: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Series {
    /// [ts, pct] observed in the current window (downsampled to at most 400 points).
    pub actual: Vec<[f64; 2]>,
    /// [ts, pct] ideal pace for the whole window, hourly.
    pub ideal: Vec<[f64; 2]>,
    /// [ts, pct] weighted-median analog curve for the whole window, hourly.
    pub typical: Vec<[f64; 2]>,
    /// [ts, p10, p50, p90] hourly from now to the end of the window.
    pub fan: Vec<[f64; 4]>,
    /// [hour_ts, local_pts, non_local_pts] for each elapsed hour of the current window.
    pub hourly: Vec<[f64; 3]>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FamilyShare {
    /// Model family, or "non_local" for consumption with no local transcript (cloud, web, mobile, other machine).
    pub family: String,
    pub pts: f64,
    pub cost_usd: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegimeOutput {
    /// "busy" | "free" | "normal" (single regime) | "away".
    pub current: String,
    /// Posterior probability that the current window is a "busy" one.
    pub p_busy: f64,
    /// French label, e.g. "Semaine de cours", "Vacances", "Semaine normale".
    pub label: String,
    /// "calendar" | "detected" | "prior" | "single".
    pub basis: String,
    pub clusters: Option<RegimeClusters>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegimeClusters {
    pub busy_day_share: f64,
    pub free_day_share: f64,
    pub busy_mean_final: f64,
    pub free_mean_final: f64,
    pub n_busy: u32,
    pub n_free: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Advice {
    /// "danger" | "warn" | "opportunity" | "ok" | "info".
    pub tone: String,
    /// Stable machine code, e.g. "limit_reached", "will_hit", "may_hit", "burn_before_reset", "under_use", "on_track", "no_data".
    pub code: String,
    /// Key of the meter that triggered the advice.
    pub meter: String,
    pub title: String,
    pub body: String,
    /// Up to three concrete actions.
    pub actions: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResetsOutput {
    /// Declared limit resets not used and not expired, the most pressing first.
    pub grants: Vec<GrantOutput>,
    /// A few words on the most pressing one ("Reset Fable à utiliser maintenant"), or how many
    /// are held ("2 resets en réserve, le premier expire ..."); empty when the user holds none.
    pub headline: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GrantOutput {
    pub id: i64,
    /// "weekly" | "scoped:<family>".
    pub kind: String,
    /// "Reset hebdomadaire", "Reset Fable".
    pub label: String,
    pub expires_at: Option<i64>,
    /// Points it would give back on each meter if used now (empty when the meter is not measured).
    pub gives_back: Vec<MeterValue>,
    /// "now" (use it now) | "soon" (use it before it expires, inside this window) | "planned"
    /// (the user chose a day: see `plan`) | "hold".
    pub action: String,
    /// A few words: "à utiliser maintenant", "à garder pour quand tu atteins 100 %".
    pub summary: String,
    /// When to use it and what it gives back, in one or two sentences.
    pub advice: String,
    /// Deadline of the action when there is one (the expiry).
    pub use_by: Option<i64>,
    /// Start of the day the user planned for it (`ResetGrant::planned_at`), when still ahead.
    pub planned_at: Option<i64>,
    /// What using it on the planned day brings and loses; None when no day is planned in the
    /// current window.
    pub plan: Option<GrantPlan>,
}

/// The prognosis of a limit reset planned on a day of the current window.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GrantPlan {
    /// When it would be used: the start of the planned day, now when that day is today.
    pub at: i64,
    /// Points it adds to what can be consumed before the weekly slot.
    pub gain_pts: f64,
    /// Meter value expected when it is used, spending freely until then (what it gives back).
    pub meter_then_pct: f64,
    /// Points of the fresh allowance there is time to consume before the weekly slot.
    pub usable_after_pts: f64,
    /// Points it does not bring on that day: `100 - gain` for a weekly reset (a full allowance
    /// is what it can bring at best), `given back - gain` for a scoped one.
    pub lost_pts: f64,
    /// A day of the window that brings at least 10 points more, when there is one.
    pub best_at: Option<i64>,
    pub best_gain_pts: f64,
    /// "good" | "poor" (another day brings more, or it brings almost nothing) | "expired" (it
    /// expires before the planned day).
    pub verdict: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModesOutput {
    /// Sorted from the most capable mode to the least.
    pub rows: Vec<ModeRow>,
    /// Most capable mode whose verdict is "ok".
    pub recommended: Option<String>,
    /// Mode the user has used most in the last 24 hours.
    pub current: Option<String>,
    pub mix: Option<ModeMix>,
    /// Average number of root sessions active at the same time when the user is active.
    pub parallelism: f64,
    pub note: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModeRow {
    pub mode: String,
    pub label: String,
    pub family: String,
    pub effort: String,
    /// Points per session-hour, per meter that this mode affects.
    pub rates: Vec<MeterRate>,
    /// Session-hours of evidence behind the rates.
    pub basis_session_hours: f64,
    /// True when the rate was extrapolated (too little history for this mode).
    pub estimated: bool,
    /// Session-hours affordable before the tightest affected meter reaches its target.
    pub hours_affordable: f64,
    /// Projection if this mode were used for all expected remaining session-hours.
    pub projected_final: Vec<MeterValue>,
    /// "ok" | "tight" | "no".
    pub verdict: String,
    pub exhausts_ts: Option<i64>,
    /// Share of the user's session-hours in the last four windows.
    pub share_recent: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeterRate {
    pub meter: String,
    pub pts_per_h: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeterValue {
    pub meter: String,
    pub pct: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModeMix {
    pub primary: String,
    pub primary_hours: f64,
    pub fallback: String,
    pub fallback_hours: f64,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanAdvice {
    /// "keep" | "downgrade" | "upgrade" | "extra_usage" | "insufficient_data".
    pub verdict: String,
    pub target_plan: Option<String>,
    pub title: String,
    pub body: String,
    /// "low" | "medium" | "high".
    pub confidence: String,
    pub windows_used: u32,
    pub mean_final_pct: f64,
    pub median_final_pct: f64,
    pub max_final_pct: f64,
    /// Windows that reached the limit (their true demand is unknown and at least 100).
    pub capped_windows: u32,
    pub mean_unused_pct: f64,
    pub unused_eur_per_month: f64,
    /// API-equivalent value of the last 30 days of local usage.
    pub value_usd_30d: f64,
    /// value (converted to EUR) / monthly price.
    pub roi: f64,
    pub usd_per_point: Option<f64>,
    pub weekly_allowance_usd: Option<f64>,
    pub by_plan: Vec<PlanSim>,
    pub by_regime: Vec<RegimeUsage>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanSim {
    pub plan: String,
    pub label: String,
    pub price_eur: f64,
    /// Capacity relative to the current plan (current plan = 1.0).
    pub capacity_ratio: f64,
    pub mean_pct: f64,
    pub p90_pct: f64,
    pub blocked_windows: u32,
    pub windows: u32,
    /// Typical moment the limit would be reached, e.g. "dimanche vers 15 h".
    pub typical_block: Option<String>,
    /// Price difference versus the current plan (negative = saving).
    pub monthly_delta_eur: f64,
    pub fits: bool,
    pub is_current: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegimeUsage {
    pub regime: String,
    pub label: String,
    pub windows: u32,
    pub mean_final_pct: f64,
    pub max_final_pct: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RateFit {
    pub meter: String,
    /// "per_family" | "pooled" | "prior" | "none".
    pub stage: String,
    pub pts_per_usd: Vec<FamilyRate>,
    pub pooled_pts_per_usd: Option<f64>,
    /// Number of blocks used by the fit.
    pub blocks: u32,
    /// Mean absolute percentage error of the fit on its blocks.
    pub mape: Option<f64>,
    /// Share of observed points with no matching local usage, over the fitted period.
    pub non_local_share: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FamilyRate {
    pub family: String,
    pub pts_per_usd: f64,
    /// False when the value is the pooled or prior rate rather than a family-specific fit.
    pub fitted: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowSummary {
    pub start: i64,
    pub end: i64,
    pub complete: bool,
    /// Demand of the window in points: sum of hourly points. Above 100 after an off-cycle reset.
    pub final_pct: f64,
    /// Highest meter value observed in the window.
    pub peak_pct: f64,
    /// Off-cycle resets observed strictly inside the window.
    pub extra_resets: u32,
    /// Points those resets made available again (the meter value they erased).
    pub given_back_pts: f64,
    /// Share of the window's hours covered by meter samples.
    pub observed_frac: f64,
    /// True when the window is mostly reconstructed (`observed_frac < 0.25`).
    pub estimated: bool,
    /// True when the meter stayed at 100 for at least one hour: true demand is unknown and higher.
    pub capped: bool,
    /// Points burned on purpose in the last hours before the reset (a deliberate fill-up of what
    /// was left). `final_pct - fillup_pts` is the organic demand: what the forecast, the pace and
    /// the plan advisor reason about.
    pub fillup_pts: f64,
    /// "busy" | "free" | "normal" | "away".
    pub regime: String,
    /// Share of the window's points consumed on weekdays during `busy_hours`.
    pub day_share: f64,
    pub cost_usd: f64,
    pub non_local_pts: f64,
    pub by_family: Vec<FamilyShare>,
    pub session_hours: f64,
    /// Seven values: points per day counted from the window start.
    pub daily_pts: Vec<f64>,
    /// Cumulative percentage sampled every 6 hours from the window start (29 values) for sparklines.
    pub curve: Vec<f64>,
    /// Final value of the other meters for the same window, when known.
    pub scoped: Vec<MeterValue>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Accuracy {
    pub evaluated_windows: u32,
    /// One row per checkpoint offset.
    pub rows: Vec<AccuracyRow>,
    /// MAE(linear rule of three) / MAE(model) at the 72-hour checkpoint; above 1 = the model is better.
    pub skill_vs_linear: Option<f64>,
    pub note: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccuracyRow {
    /// Hours since the window start at which the forecast was made.
    pub offset_h: u32,
    pub mae: f64,
    pub bias: f64,
    /// Share of windows whose final value fell inside [p10, p90]; the target is 0.80.
    pub coverage_80: f64,
    pub mae_linear: f64,
    pub mae_typical: f64,
    pub n: u32,
}
