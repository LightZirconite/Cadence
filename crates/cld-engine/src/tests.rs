//! Acceptance tests of spec section 12, on the synthetic generator (`synth.rs`) and hand-made
//! edge cases. Every output produced here also goes through [`check`], the invariants of 12.5.

use serde_json::Value;

use crate::synth::{generate, SynthConfig, ANCHOR, WEEK};
use crate::types::*;
use crate::{compute, tune};

// ------------------------------------------------------------------------------------------
// invariants (12.5) and finiteness
// ------------------------------------------------------------------------------------------

/// Output fields that are `Option`s: the only places where JSON `null` is legitimate.
/// Anywhere else a `null` means a non-finite `f64` was serialised.
const NULLABLE: &[&str] = &[
    "naive_hit_ts",
    "hit_ts_p50",
    "hit_ts_p10",
    "expected_abs_error",
    "throttle",
    "needed_pts_per_session_h",
    "clusters",
    "recommended",
    "current",
    "mix",
    "target_plan",
    "usd_per_point",
    "weekly_allowance_usd",
    "typical_block",
    "pooled_pts_per_usd",
    "mape",
    "skill_vs_linear",
    "exhausts_ts",
    "runway_days_usual",
    "runway_days_recent",
    "expires_at",
    "use_by",
    "planned_at",
    "plan",
    "best_at",
];

fn walk(v: &Value, key: &str, path: &str) {
    match v {
        Value::Null => assert!(NULLABLE.contains(&key), "null (non-finite number?) at {path}"),
        Value::Number(n) => assert!(n.as_f64().is_some_and(f64::is_finite), "non-finite number at {path}"),
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                walk(x, "", &format!("{path}[{i}]"));
            }
        }
        Value::Object(o) => {
            for (k, x) in o {
                walk(x, k, &format!("{path}.{k}"));
            }
        }
        _ => {}
    }
}

const EPS: f64 = 1e-6;

fn nondecreasing(v: &[f64]) -> bool {
    v.windows(2).all(|w| w[1] >= w[0] - EPS)
}

/// Invariants every output must satisfy (spec 12.5), plus the documented series lengths.
fn check(input: &EngineInput, out: &EngineOutput) {
    let v = serde_json::to_value(out).expect("serialisable");
    walk(&v, "", "out");
    assert_eq!(out.generated_at, input.now);
    assert_eq!(out.meters.len(), input.meters.len(), "one output per meter");
    assert_eq!(out.rates.len(), input.meters.len(), "one rate fit per meter");
    for (m, mi) in out.meters.iter().zip(&input.meters) {
        assert_eq!(m.key, mi.key);
        let f = &m.forecast;
        let u = m.used_pct_est;
        assert!(["analog", "linear", "parent", "none"].contains(&f.method.as_str()), "method {}", f.method);
        // day-by-day plan (7.2): contiguous days covering the window; the budgets from now on
        // add up to what is left before the target
        if !m.days.is_empty() {
            assert_eq!(m.days[0].start, m.window_start);
            assert_eq!(m.days.last().unwrap().end, m.window_end);
            assert!(m.days.windows(2).all(|w| w[0].end == w[1].start));
            let today = m.days.iter().find(|d| d.when == "today");
            let has_reset = m.days.iter().any(|d| d.planned_reset);
            if let Some(t) = today {
                let rest = m.days.iter().filter(|d| d.when == "future").map(|d| d.budget_pts).sum::<f64>()
                    + (t.budget_pts - m.pace.today_spent_pts);
                // with a weekly reset planned ahead: everything up to 100 before it, then a
                // fresh allowance up to the target
                let left = if has_reset { (100.0 - u).max(0.0) + m.pace.target_pct } else { (m.pace.target_pct - u).max(0.0) };
                assert!((rest - left).abs() < 0.1, "{}: budgets {rest} vs left {left}", m.key);
            }
            assert!(m.days.iter().all(|d| (d.when == "future") == d.status.is_empty()));
            // the plan as it stood at the start of today: past days keep the initial plan, and
            // today's and the following days' planned budgets add up to what was left then
            assert!(m.days.iter().all(|d| ["normal", "intense", "away"].contains(&d.mode.as_str())));
            assert!(m.days.iter().filter(|d| d.when == "past").all(|d| d.planned_pts == d.budget_pts));
            assert!(m.days.iter().all(|d| d.planned_pts >= 0.0 && d.budget_pts >= 0.0));
            assert!(m.days.iter().all(|d| (0.0..=100.0).contains(&d.reset_gain_pts) && (d.when != "past" || d.reset_gain_pts == 0.0)));
            assert!(m.days.iter().filter(|d| d.planned_reset).count() <= 1);
            if let Some(t) = today {
                assert!((t.planned_pts - m.pace.today_planned_pts).abs() < 1e-9);
                let planned: f64 = m.days.iter().filter(|d| d.when != "past").map(|d| d.planned_pts).sum();
                let u0 = (u - m.pace.today_spent_pts).max(0.0);
                let left0 = if has_reset { (100.0 - u0).max(0.0) + m.pace.target_pct } else { (m.pace.target_pct - u0).max(0.0) };
                assert!((planned - left0).abs() < 0.1, "{}: planned {planned} vs left at the start of today {left0}", m.key);
                assert!(t.status == "ok" || t.status == "over");
            }
        }
        assert!(["low", "medium", "high"].contains(&f.confidence.as_str()));
        assert!(f.p10 <= f.p50 + EPS && f.p50 <= f.p90 + EPS, "{}: quantiles not ordered: {f:?}", m.key);
        assert!(f.p10 >= u - 0.011, "{}: p10 {} below U {}", m.key, f.p10, u);
        assert!((0.0..=1.0).contains(&f.p_hit));
        assert!((f.waste_pts_p50 - (100.0 - f.p50).max(0.0)).abs() < 0.011);
        assert!((0.0..=1.0).contains(&m.elapsed_frac));
        assert!(m.window_end > m.window_start);
        assert!(input.now >= m.window_start && input.now <= m.window_end);
        assert!(m.used_pct_est >= m.used_pct - EPS);
        let n_h = ((mi.window_s.clamp(3600, 35 * 86_400) + 3599) / 3600) as usize;
        let s = &m.series;
        // fan: from now to the end, ordered, monotone in time
        assert!(!s.fan.is_empty(), "{}: empty fan", m.key);
        assert!((s.fan.last().unwrap()[0] - m.window_end as f64).abs() < 1.0, "{}: fan must end at the reset", m.key);
        assert!(s.fan[0][0] >= input.now as f64 - 1.0 && s.fan[0][0] <= input.now as f64 + 1.0);
        for r in &s.fan {
            assert!(r[1] <= r[2] + EPS && r[2] <= r[3] + EPS, "fan row not ordered: {r:?}");
            assert!(r[1] >= u - 0.011, "fan below U: {r:?}");
        }
        for c in 0..4 {
            let col: Vec<f64> = s.fan.iter().map(|r| r[c]).collect();
            assert!(nondecreasing(&col), "{}: fan column {c} not monotone", m.key);
        }
        // ideal: hourly over the whole window, ends at the target
        assert_eq!(s.ideal.len(), n_h + 1, "{}: ideal length", m.key);
        assert!(s.ideal[0][1].abs() < EPS);
        assert!((s.ideal[n_h][1] - m.pace.target_pct).abs() < 0.011, "ideal must end at the target");
        assert!((s.ideal[n_h][0] - m.window_end as f64).abs() < 1.0);
        // the ideal pace never goes down, except where the meter itself restarts: at the last
        // reset used inside the window and at a weekly reset planned ahead
        let restarts = usize::from(m.last_reset_ts > m.window_start) + usize::from(m.days.iter().any(|d| d.planned_reset));
        let falls = s.ideal.windows(2).filter(|w| w[1][1] < w[0][1] - EPS).count();
        assert!(falls <= restarts, "{}: the ideal pace falls {falls} times for {restarts} restart(s)", m.key);
        // typical: empty or the whole window
        assert!(s.typical.is_empty() || s.typical.len() == n_h + 1);
        assert!(nondecreasing(&s.typical.iter().map(|r| r[1]).collect::<Vec<_>>()));
        // actual: at most 400 points inside the window
        assert!(s.actual.len() <= 400);
        for a in &s.actual {
            assert!(a[0] >= m.window_start as f64 - EPS && a[0] <= input.now as f64 + EPS);
        }
        // hourly: elapsed hours only
        let elapsed_h = ((input.now - m.window_start) as f64 / 3600.0).ceil() as usize;
        assert!(s.hourly.len() <= elapsed_h.max(1));
        for h in &s.hourly {
            assert!(h[1] >= 0.0 && h[2] >= 0.0);
        }
        assert!(m.split.iter().any(|x| x.family == "non_local"));
        let p = &m.pace;
        assert!(["ahead", "on_track", "behind"].contains(&p.status.as_str()));
        assert!(p.today_budget_pts >= 0.0);
        assert!(p.throttle.is_none_or(|t| (0.0..=10.0).contains(&t)));
    }
    for w in &out.windows {
        assert_eq!(w.daily_pts.len(), 7, "daily_pts has 7 values");
        assert_eq!(w.curve.len(), 29, "curve has 29 values");
        assert!(nondecreasing(&w.curve));
        assert!((0.0..=1.0).contains(&w.observed_frac));
        assert!(w.final_pct >= 0.0);
        assert!(w.by_family.iter().any(|x| x.family == "non_local"));
    }
    if let Some(cur) = out.windows.first() {
        assert!(!cur.complete, "windows[0] is the current window");
    }
    for w in out.windows.windows(2) {
        assert!(w[0].start > w[1].start, "windows newest first");
    }
    let a = &out.advice;
    assert!(!a.code.is_empty() && !a.title.is_empty() && !a.tone.is_empty());
    assert!(a.actions.len() <= 3);
    assert!(["keep", "downgrade", "upgrade", "extra_usage", "insufficient_data"].contains(&out.plan.verdict.as_str()));
    for r in &out.modes.rows {
        assert!(["ok", "tight", "no"].contains(&r.verdict.as_str()));
        assert!(r.hours_affordable >= 0.0);
    }
}

fn run(input: &EngineInput) -> EngineOutput {
    let out = compute(input);
    check(input, &out);
    out
}

fn synth(cfg: SynthConfig) -> (EngineInput, crate::synth::SynthTruth) {
    generate(&cfg)
}

fn rel_err(x: f64, truth: f64) -> f64 {
    (x - truth).abs() / truth
}

/// Index in `out.windows` of synthetic week `wi` (0 = oldest) when `weeks` complete weeks exist.
fn win_of(weeks: usize, wi: usize) -> usize {
    weeks - wi
}

// ------------------------------------------------------------------------------------------
// 12.1 rates
// ------------------------------------------------------------------------------------------

#[test]
fn rates_pooled_recovered_with_40pct_non_local() {
    for seed in 1..=3 {
        let cfg = SynthConfig { seed, weeks: 8, non_local_share: 0.4, ..Default::default() };
        let (input, _) = synth(cfg);
        let out = run(&input);
        let r = &out.rates[0];
        let b = r.pooled_pts_per_usd.expect("pooled fit");
        assert!(r.stage == "pooled" || r.stage == "per_family", "stage {}", r.stage);
        assert!(rel_err(b, 0.10) <= 0.15, "seed {seed}: pooled beta {b} not within 15 % of 0.10");
        assert!(r.non_local_share > 0.2 && r.non_local_share < 0.6, "non_local_share {}", r.non_local_share);
        let pp = out.plan.usd_per_point.expect("usd per point");
        assert!((pp - 1.0 / b).abs() < 0.01);
    }
}

#[test]
fn rates_with_one_decimal_samples() {
    // the in-app feeder reports one decimal: finer noise floor, same robustness
    for seed in 1..=3 {
        let cfg = SynthConfig { seed, weeks: 8, non_local_share: 0.4, decimals: true, ..Default::default() };
        let (input, _) = synth(cfg);
        let out = run(&input);
        let b = out.rates[0].pooled_pts_per_usd.expect("pooled fit");
        assert!(rel_err(b, 0.10) <= 0.15, "seed {seed}: pooled beta {b} with decimal samples");
        assert_eq!(out.meters[0].forecast.method, "analog");
    }
}

#[test]
fn rates_per_family_when_identifiable() {
    let fams = vec![("fable".to_string(), 0.15, 0.45), ("opus".to_string(), 0.06, 0.4), ("sonnet".to_string(), 0.03, 0.15)];
    let mut ok = 0;
    for seed in 1..=3 {
        let cfg = SynthConfig {
            seed,
            weeks: 10,
            families: fams.clone(),
            family_block_h: 6,
            non_local_share: 0.2,
            ..Default::default()
        };
        let (input, _) = synth(cfg);
        let out = run(&input);
        let r = &out.rates[0];
        assert_eq!(r.stage, "per_family", "seed {seed}: identifiable families must give a per-family fit");
        for (name, beta, _) in &fams {
            let fr = r.pts_per_usd.iter().find(|x| &x.family == name).expect("family rate");
            if fr.fitted {
                assert!(rel_err(fr.pts_per_usd, *beta) <= 0.25, "seed {seed}: {name} {} vs {beta}", fr.pts_per_usd);
                ok += 1;
            }
        }
        // the two dominant families are always identifiable
        assert!(r.pts_per_usd.iter().filter(|x| x.fitted).count() >= 2);
    }
    assert!(ok >= 6);
}

#[test]
fn rates_stage_b_rejected_when_collinear() {
    let fams = vec![("fable".to_string(), 0.15, 0.5), ("opus".to_string(), 0.06, 0.5)];
    for seed in 1..=3 {
        let cfg = SynthConfig { seed, weeks: 8, families: fams.clone(), collinear: true, ..Default::default() };
        let (input, _) = synth(cfg);
        let out = run(&input);
        let r = &out.rates[0];
        assert_eq!(r.stage, "pooled", "seed {seed}: collinear families must stay pooled");
        // fixed 50/50 cost mix: the pooled rate is the cost-weighted mean of the two rates
        let b = r.pooled_pts_per_usd.unwrap();
        let mixed = 0.5 * 0.15 + 0.5 * 0.06;
        assert!(rel_err(b, mixed) <= 0.15, "seed {seed}: pooled {b} vs {mixed}");
        assert!(r.pts_per_usd.iter().all(|x| !x.fitted || (x.pts_per_usd - b).abs() < 1e-4));
    }
}

// ------------------------------------------------------------------------------------------
// 12.2 demand series
// ------------------------------------------------------------------------------------------

#[test]
fn off_cycle_reset_keeps_the_week_demand() {
    let base = SynthConfig { seed: 7, weeks: 8, cap: false, mean_weekly: 60.0, ..Default::default() };
    let (a_in, truth) = synth(base.clone());
    let (b_in, _) = synth(SynthConfig { off_cycle_reset: Some((5, 80.0)), ..base });
    let a = run(&a_in);
    let b = run(&b_in);
    let k = win_of(8, 5);
    assert_eq!(a.windows[k].extra_resets, 0);
    assert_eq!(b.windows[k].extra_resets, 1, "the off-cycle reset is seen inside the week");
    let (da, db) = (a.windows[k].final_pct, b.windows[k].final_pct);
    assert!((da - db).abs() <= 2.0, "demand changed by the reset: {da} vs {db}");
    assert!((db - truth.demand[5]).abs() <= 3.0, "demand {db} vs true {}", truth.demand[5]);
    assert!(b.windows[k].peak_pct < db, "meter peak is below the demand after an off-cycle reset");
    for j in 1..a.windows.len() {
        assert!((a.windows[j].final_pct - b.windows[j].final_pct).abs() <= 2.0, "window {j} changed");
    }
}

#[test]
fn twenty_hour_gap_is_redistributed_without_creating_or_losing_points() {
    for with_hours in [true, false] {
        let cfg = SynthConfig { seed: 3, weeks: 6, gaps: false, with_hours, with_modes: with_hours, ..Default::default() };
        let (full, _) = synth(cfg);
        let k = 3;
        let start = full.meters[0].resets_at.unwrap() - (k as i64 + 1) * WEEK;
        let (g0, g1) = (start + 50 * 3600, start + 70 * 3600);
        let mut gapped = full.clone();
        gapped.meters[0].samples.retain(|s| s.ts < g0 || s.ts > g1);
        let a = run(&full);
        let b = run(&gapped);
        let (wa, wb) = (&a.windows[k], &b.windows[k]);
        assert!((wa.final_pct - wb.final_pct).abs() < 0.05, "gap changed the demand: {} vs {}", wa.final_pct, wb.final_pct);
        let sum: f64 = wb.daily_pts.iter().sum();
        assert!((sum - wb.final_pct).abs() < 0.05);
        assert!(wb.observed_frac < wa.observed_frac);
        // the gap's points land inside the gap (days 2 and 3 of the window), not elsewhere
        let in_gap_a: f64 = wa.daily_pts[2] + wa.daily_pts[3];
        let in_gap_b: f64 = wb.daily_pts[2] + wb.daily_pts[3];
        assert!((in_gap_a - in_gap_b).abs() < 0.05, "gap points moved out of the gap: {in_gap_a} vs {in_gap_b}");
        for j in 0..a.windows.len() {
            assert!((a.windows[j].final_pct - b.windows[j].final_pct).abs() < 0.05, "window {j} changed");
        }
    }
}

// ------------------------------------------------------------------------------------------
// 12.3 regimes
// ------------------------------------------------------------------------------------------

#[test]
fn regimes_are_separated_and_posterior_converges() {
    for (seed, busy) in [(1, true), (2, false), (3, true), (4, false)] {
        let weeks = 12;
        let cfg = SynthConfig { seed, weeks, current_busy: Some(busy), current_h: 93.0, ..Default::default() };
        let (input, truth) = synth(cfg);
        let out = run(&input);
        let cl = out.regime.clusters.as_ref().expect("two clusters");
        assert!(cl.busy_day_share < cl.free_day_share);
        let mut right = 0;
        for wi in 0..weeks {
            let w = &out.windows[win_of(weeks, wi)];
            let want = if truth.busy[wi] { "busy" } else { "free" };
            if w.regime == want {
                right += 1;
            }
        }
        assert!(right >= weeks - 1, "seed {seed}: {right}/{weeks} windows labelled right");
        assert_eq!(out.regime.basis, "detected");
        if busy {
            assert!(out.regime.p_busy >= 0.8, "seed {seed}: p_busy {} after two weekdays of a busy week", out.regime.p_busy);
            assert_eq!(out.regime.current, "busy");
            assert_eq!(out.regime.label, "Semaine de cours");
        } else {
            assert!(out.regime.p_busy <= 0.2, "seed {seed}: p_busy {} after two weekdays of a free week", out.regime.p_busy);
            assert_eq!(out.regime.current, "free");
        }
    }
}

#[test]
fn single_regime_when_weeks_look_alike() {
    let (input, _) = synth(SynthConfig { seed: 5, weeks: 10, regimes: false, ..Default::default() });
    let out = run(&input);
    assert_eq!(out.regime.current, "normal");
    assert_eq!(out.regime.basis, "single");
    assert!(out.regime.clusters.is_none());
}

#[test]
fn calendar_overrides_the_regime() {
    let (mut input, _) = synth(SynthConfig { seed: 6, weeks: 8, ..Default::default() });
    input.calendar.push(CalendarSpan { start_ts: input.now - 86_400, end_ts: input.now + 86_400, regime: "free".into() });
    let out = run(&input);
    assert_eq!(out.regime.basis, "calendar");
    assert!((out.regime.p_busy - 0.03).abs() < 1e-9);
}

// ------------------------------------------------------------------------------------------
// 12.4 forecast
// ------------------------------------------------------------------------------------------

fn pooled_coverage(acc: &Accuracy) -> f64 {
    let n: f64 = acc.rows.iter().map(|r| r.n as f64).sum();
    acc.rows.iter().map(|r| r.coverage_80 * r.n as f64).sum::<f64>() / n.max(1.0)
}

#[test]
fn forecast_is_calibrated_and_beats_linear_on_30_weeks() {
    for (seed, fill) in [(1, 0.0), (2, 0.0), (3, 0.5)] {
        let cfg = SynthConfig { seed, weeks: 30, current_h: 80.0, fill_up_prob: fill, ..Default::default() };
        let (input, _) = synth(cfg);
        let out = run(&input);
        let acc = &out.accuracy;
        assert!(acc.evaluated_windows >= 15, "seed {seed}: only {} evaluated windows", acc.evaluated_windows);
        let cov = pooled_coverage(acc);
        assert!((0.65..=0.92).contains(&cov), "seed {seed}: coverage {cov:.3}");
        let r72 = acc.rows.iter().find(|r| r.offset_h == 72).expect("72 h row");
        assert!(r72.mae < r72.mae_linear, "seed {seed}: mae72 {} not below linear {}", r72.mae, r72.mae_linear);
        assert!(acc.skill_vs_linear.is_some_and(|s| s > 1.0));
        let f = &out.meters[0].forecast;
        assert_eq!(f.method, "analog");
        assert!(f.expected_abs_error.is_some());
        assert!(f.n_analogs >= 20);
    }
}

#[test]
fn three_weeks_of_history_is_still_sane() {
    for seed in 1..=4 {
        let (input, _) = synth(SynthConfig { seed, weeks: 3, current_h: 60.0, ..Default::default() });
        let out = run(&input);
        let f = &out.meters[0].forecast;
        assert!(f.method == "analog" || f.method == "linear", "method {}", f.method);
        assert_eq!(f.confidence, "low");
        assert!(f.p10 <= f.p50 && f.p50 <= f.p90);
        assert!(f.p90 < 400.0);
        assert!(tune(&input).is_none(), "too short to tune");
    }
}

#[test]
fn hit_times_are_reported_for_a_hot_week() {
    let (input, _) = synth(SynthConfig { seed: 11, weeks: 12, mean_weekly: 85.0, current_h: 100.0, ..Default::default() });
    let mut hot = input.clone();
    // the current week runs at twice the usual pace: add 30 points to every sample of it
    let start = hot.meters[0].resets_at.unwrap() - WEEK;
    for s in hot.meters[0].samples.iter_mut().filter(|s| s.ts >= start) {
        s.pct = (s.pct * 1.8).min(99.0).round();
    }
    let out = run(&hot);
    let f = &out.meters[0].forecast;
    assert!(f.p_hit >= 0.15, "p_hit {}", f.p_hit);
    let t = f.hit_ts_p50.expect("hit time");
    assert!(t >= hot.now && t <= out.meters[0].window_end);
    assert!(f.hit_ts_p10.unwrap() <= t);
    assert!(["will_hit", "may_hit", "limit_reached"].contains(&out.advice.code.as_str()), "advice {}", out.advice.code);
}

// ------------------------------------------------------------------------------------------
// 12.6 edge cases
// ------------------------------------------------------------------------------------------

fn bare(now: i64) -> EngineInput {
    EngineInput { now, tz: "Europe/Paris".into(), current_plan: "ultra".into(), plans: crate::synth::default_plans(), ..Default::default() }
}

fn weekly(samples: Vec<(i64, f64)>, resets_at: Option<i64>) -> MeterInput {
    MeterInput {
        key: "weekly_all".into(),
        label: "Hebdo · tous modèles".into(),
        window_s: WEEK,
        resets_at,
        samples: samples
            .into_iter()
            .map(|(ts, pct)| MeterSample { ts, pct, resets_at: None, source: "mod".into() })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn todays_budget_ignores_the_previous_window() {
    // Heavy use before a reset later the same local day: the new window's budget is compared
    // with this window's points only, while the burn still reports the whole day.
    let (mut input, _) = synth(SynthConfig { seed: 8, weeks: 8, current_h: 0.0, ..Default::default() });
    let start = ANCHOR - WEEK;
    input.now = start + 2 * 3600;
    input.meters[0].samples.retain(|s| s.ts < start - 6 * 3600);
    for (dt, pct) in [(-6 * 3600, 60.0), (-3 * 3600, 80.0), (-600, 99.0), (60, 0.0), (3600, 6.0), (7000, 10.0)] {
        input.meters[0].samples.push(MeterSample { ts: start + dt, pct, resets_at: None, source: "mod".into() });
    }
    input.hours.retain(|h| h.hour_ts < start - 6 * 3600);
    input.mode_hours.retain(|h| h.hour_ts < start - 6 * 3600);
    let out = run(&input);
    let m = &out.meters[0];
    assert_eq!(m.last_reset_ts, start);
    assert!((m.pace.today_spent_pts - 10.0).abs() < 1.0, "today_spent {}", m.pace.today_spent_pts);
    assert!(m.burn.pts_today > 30.0, "pts_today {}", m.burn.pts_today);
}

#[test]
fn edge_no_meters() {
    let input = bare(ANCHOR - 3 * 86_400);
    let out = run(&input);
    assert_eq!(out.advice.code, "no_data");
    assert!(out.meters.is_empty() && out.windows.is_empty());
    assert!(!out.warnings.is_empty());
}

#[test]
fn edge_no_samples() {
    let now = ANCHOR - 3 * 86_400;
    let mut input = bare(now);
    input.meters.push(weekly(Vec::new(), Some(ANCHOR)));
    let out = run(&input);
    assert_eq!(out.advice.code, "no_data");
    let m = &out.meters[0];
    assert!(m.estimated);
    assert_eq!(m.forecast.method, "none");
    assert_eq!(m.used_pct, 0.0);
    assert_eq!(out.plan.verdict, "insufficient_data");
}

#[test]
fn edge_one_sample() {
    let now = ANCHOR - 3 * 86_400;
    let mut input = bare(now);
    input.meters.push(weekly(vec![(now - 600, 42.0)], Some(ANCHOR)));
    let out = run(&input);
    let m = &out.meters[0];
    assert_eq!(m.used_pct, 42.0);
    assert!(!m.estimated && !m.stale);
    assert_eq!(m.forecast.method, "linear");
    assert!(m.forecast.p50 > 42.0);
    assert_eq!(m.forecast.confidence, "low");
}

#[test]
fn edge_no_hours() {
    let (input, _) = synth(SynthConfig { seed: 4, weeks: 10, with_hours: false, with_modes: false, ..Default::default() });
    let out = run(&input);
    assert_eq!(out.rates[0].stage, "none");
    assert!(out.warnings.iter().any(|w| w.contains("taux")));
    assert_eq!(out.meters[0].forecast.method, "analog", "the meter alone drives the forecast");
    assert!(out.modes.rows.is_empty());
    let mut with_prior = input.clone();
    with_prior.config.default_pts_per_usd = Some(0.1);
    let out = run(&with_prior);
    assert_eq!(out.rates[0].stage, "prior");
}

#[test]
fn edge_window_just_reset() {
    let (mut input, _) = synth(SynthConfig { seed: 8, weeks: 8, current_h: 0.0, ..Default::default() });
    let start = ANCHOR - WEEK;
    input.now = start + 120;
    input.meters[0].samples.retain(|s| s.ts < start);
    input.meters[0].samples.push(MeterSample { ts: start + 60, pct: 0.0, resets_at: None, source: "mod".into() });
    input.hours.retain(|h| h.hour_ts < start);
    input.mode_hours.retain(|h| h.hour_ts < start);
    let out = run(&input);
    let m = &out.meters[0];
    assert_eq!(m.window_start, start);
    assert!(m.used_pct.abs() < EPS);
    assert_eq!(m.last_reset_ts, start);
    assert_eq!(m.forecast.method, "analog");
    assert!(m.forecast.p50 > 5.0, "a fresh week still projects the usual demand");
    assert_eq!(m.series.hourly.len(), 1);
}

#[test]
fn edge_meter_at_100() {
    let (mut input, _) = synth(SynthConfig { seed: 9, weeks: 8, current_h: 100.0, ..Default::default() });
    let start = ANCHOR - WEEK;
    let now = input.now;
    input.meters[0].samples.retain(|s| s.ts < start);
    let mut t = start + 600;
    while t <= now - 60 {
        let x = (t - start) as f64 / (now - 3 * 3600 - start) as f64;
        input.meters[0].samples.push(MeterSample { ts: t, pct: (100.0 * x).min(100.0).round(), resets_at: None, source: "mod".into() });
        t += 900;
    }
    let out = run(&input);
    let m = &out.meters[0];
    assert_eq!(m.used_pct, 100.0);
    assert_eq!(m.forecast.p_hit, 1.0);
    assert!(m.forecast.p10 >= 100.0);
    assert_eq!(out.advice.code, "limit_reached");
    assert_eq!(out.advice.tone, "danger");
    assert_eq!(out.advice.actions.len(), 1);
    assert!(m.forecast.hit_ts_p50.is_some_and(|t| t <= now));
    assert!(m.pace.today_budget_pts.abs() < EPS);
}

#[test]
fn edge_now_past_resets_at() {
    let (mut input, _) = synth(SynthConfig { seed: 10, weeks: 8, current_h: 160.0, ..Default::default() });
    let old_anchor = ANCHOR;
    input.now = old_anchor + 5 * 3600;
    let out = run(&input);
    let m = &out.meters[0];
    assert_eq!(m.window_start, old_anchor);
    assert_eq!(m.window_end, old_anchor + WEEK);
    assert!(m.stale);
    assert!(m.estimated);
    assert!(m.used_pct.abs() < EPS);
    assert!(out.warnings.iter().any(|w| w.contains("dépassée")));
    // the week that just ended is now the newest complete window
    assert!(out.windows[1].complete && out.windows[1].end == old_anchor);
    assert!(out.windows[1].final_pct > 10.0);
}

#[test]
fn edge_duplicated_and_unordered_samples() {
    let (input, _) = synth(SynthConfig { seed: 12, weeks: 6, ..Default::default() });
    let mut messy = input.clone();
    let mut extra = Vec::new();
    for (i, s) in messy.meters[0].samples.iter().enumerate() {
        if i % 5 == 0 {
            // a worse source at the same instant: ignored
            extra.push(MeterSample { pct: s.pct + 7.0, source: "import:old".into(), ..s.clone() });
        }
        if i % 7 == 0 {
            extra.push(s.clone());
        }
    }
    messy.meters[0].samples.extend(extra);
    messy.meters[0].samples.reverse();
    let a = run(&input);
    let b = run(&messy);
    assert_eq!(serde_json::to_string(&a).unwrap(), serde_json::to_string(&b).unwrap());
    // at the same instant the better source wins even when it comes first
    let now = ANCHOR - 4 * 86_400;
    let mut two = bare(now);
    let mut m = weekly(vec![(now - 3600, 30.0), (now - 600, 40.0)], Some(ANCHOR));
    m.samples.push(MeterSample { ts: now - 600, pct: 55.0, resets_at: None, source: "desktop_history".into() });
    two.meters.push(m);
    assert_eq!(run(&two).meters[0].used_pct, 40.0);
}

#[test]
fn edge_small_decrease_is_not_a_reset() {
    let now = ANCHOR - 4 * 86_400;
    let start = ANCHOR - WEEK;
    let mut s: Vec<(i64, f64)> = (0..12).map(|i| (start + 3600 + i * 1800, (i * 5) as f64)).collect();
    let last_t = s.last().unwrap().0;
    s.push((last_t + 900, 53.5));
    s.push((last_t + 1800, 54.0));
    let mut input = bare(now);
    input.meters.push(weekly(s, Some(ANCHOR)));
    let out = run(&input);
    let m = &out.meters[0];
    assert_eq!(m.last_reset_ts, start, "no reset detected");
    assert_eq!(out.windows[0].extra_resets, 0);
    assert!((m.used_pct - 55.0).abs() < EPS, "running maximum: {}", m.used_pct);
    assert!((m.demand_so_far - 55.0).abs() < 0.01, "demand {}", m.demand_so_far);
}

#[test]
fn edge_moved_slot_is_not_a_reset() {
    let now = ANCHOR - 2 * 86_400;
    let start = ANCHOR - WEEK;
    let mut input = bare(now);
    let mut m = weekly(Vec::new(), Some(ANCHOR));
    for i in 0..40 {
        let ts = start + 3600 + i * 3 * 3600;
        // the announced window end moves by a day halfway through, the meter keeps counting
        let ra = if i < 20 { ANCHOR - 86_400 } else { ANCHOR };
        m.samples.push(MeterSample { ts, pct: i as f64, resets_at: Some(ra), source: "mod".into() });
    }
    input.meters.push(m);
    let out = run(&input);
    let mo = &out.meters[0];
    assert_eq!(mo.last_reset_ts, start, "no reset when the slot moves");
    assert!((mo.demand_so_far - 39.0).abs() < 0.01, "demand {}", mo.demand_so_far);
    assert_eq!(out.windows[0].extra_resets, 0);
    // a real reset reported through resets_at (old end passed, new end a week later)
    let mut input = bare(now);
    let mut m = weekly(Vec::new(), Some(ANCHOR));
    let mid = start + 3 * 86_400;
    for i in 0..30 {
        let ts = start + 3600 + i * 3 * 3600;
        let (pct, ra) = if ts < mid { (i as f64 * 2.0, mid) } else { (((ts - mid) / 3600) as f64 * 0.5, mid + WEEK) };
        m.samples.push(MeterSample { ts, pct, resets_at: Some(ra), source: "mod".into() });
    }
    input.meters.push(m);
    let out = run(&input);
    assert_eq!(out.windows[0].extra_resets, 1, "off-cycle reset announced by the meter");
    assert!(out.meters[0].demand_so_far > out.meters[0].used_pct + 10.0);
}

#[test]
fn edge_daylight_saving_week() {
    // Europe/Paris leaves summer time on Sunday 2026-10-25; that week ends on Thursday 10-29.
    let anchor = ANCHOR - 3 * WEEK;
    let (input, _) = synth(SynthConfig { seed: 13, weeks: 12, anchor, current_h: 100.0, ..Default::default() });
    let out = run(&input);
    let m = &out.meters[0];
    assert_eq!(m.window_end, anchor);
    assert_eq!(m.series.ideal.len(), 169);
    assert_eq!(m.forecast.method, "analog");
    // the busy/free detection keeps working across the change
    assert!(out.regime.clusters.is_some());
    // spring change (2026-03-29) inside the history
    let anchor2 = ANCHOR - 33 * WEEK;
    let (input2, _) = synth(SynthConfig { seed: 14, weeks: 8, anchor: anchor2, current_h: 70.0, ..Default::default() });
    run(&input2);
}

#[test]
fn edge_only_capped_windows() {
    let (input, _) = synth(SynthConfig { seed: 15, weeks: 8, mean_weekly: 260.0, current_h: 50.0, ..Default::default() });
    let out = run(&input);
    let capped = out.windows.iter().filter(|w| w.complete && w.capped).count();
    assert!(capped >= 7, "{capped} capped windows");
    // the largest plan is already in use: keep it (and say how to live with the limit)
    assert_eq!(out.plan.verdict, "keep", "the largest plan is already in use");
    assert!(out.plan.title.contains("plus grand forfait"), "{}", out.plan.title);
    let f = &out.meters[0].forecast;
    assert_ne!(f.confidence, "high");
    if f.method == "analog" {
        assert!(out.warnings.iter().any(|w| w.contains("plafonnées")));
    }
    assert_eq!(out.accuracy.evaluated_windows, 0, "capped windows are not evaluated");
    // on a smaller current plan the advisor proposes the upgrade
    let mut small = input.clone();
    small.current_plan = "max".into();
    let out = run(&small);
    assert_eq!(out.plan.verdict, "upgrade");
    assert_eq!(out.plan.target_plan.as_deref(), Some("ultra"));
}

#[test]
fn edge_scoped_meter_without_samples() {
    let (mut input, _) = synth(SynthConfig { seed: 16, weeks: 8, current_h: 90.0, ..Default::default() });
    input.meters.push(MeterInput {
        key: "weekly_scoped:fable".into(),
        label: "Hebdo · Fable".into(),
        families: vec!["fable".into()],
        window_s: WEEK,
        resets_at: None,
        parent: Some("weekly_all".into()),
        allowance_share: Some(0.5),
        samples: Vec::new(),
    });
    let out = run(&input);
    let m = &out.meters[1];
    assert!(m.estimated);
    assert_eq!(m.window_end, ANCHOR, "a scoped meter shares its parent's window");
    assert!(m.used_pct_est > 0.0, "estimated from local Fable usage");
    let r = &out.rates[1];
    assert_eq!(r.stage, "prior");
    let parent = out.rates[0].pts_per_usd.iter().find(|x| x.family == "fable").unwrap().pts_per_usd;
    let own = r.pts_per_usd.iter().find(|x| x.family == "fable").unwrap().pts_per_usd;
    assert!((own - parent / 0.5).abs() < 1e-3, "{own} vs {parent} / 0.5");
    assert!(r.pts_per_usd.iter().all(|x| x.family == "fable"));
    // only Fable modes affect the scoped meter
    for row in &out.modes.rows {
        let hits = row.rates.iter().any(|x| x.meter == "weekly_scoped:fable");
        assert_eq!(hits, row.family == "fable", "{}", row.mode);
    }
}

#[test]
fn edge_short_window_meter() {
    let (mut input, _) = synth(SynthConfig { seed: 17, weeks: 6, ..Default::default() });
    let now = input.now;
    input.meters.push(MeterInput {
        key: "session_5h".into(),
        label: "Session 5 h".into(),
        window_s: 18_000,
        resets_at: Some(now + 7200),
        samples: vec![MeterSample { ts: now - 1800, pct: 20.0, resets_at: Some(now + 7200), source: "mod".into() }],
        ..Default::default()
    });
    let out = run(&input);
    let m = &out.meters[1];
    assert_eq!(m.forecast.method, "linear");
    assert_eq!(m.series.ideal.len(), 6);
    assert_eq!(out.windows.len(), out.windows.iter().filter(|w| w.end <= ANCHOR).count());
}

#[test]
fn edge_garbage_does_not_panic() {
    let now = ANCHOR - 2 * 86_400;
    let mut input = bare(now);
    input.tz = "Mars/Olympus".into();
    let mut m = weekly(vec![(now - 100, f64::NAN), (now - 50, 1e9), (now + 500, 10.0), (-5, 3.0)], Some(ANCHOR));
    m.window_s = 0;
    input.meters.push(m);
    input.hours.push(HourUsage { hour_ts: now - 3600, family: "".into(), cost_usd: f64::INFINITY, ..Default::default() });
    input.config.mc_draws = 0;
    input.config.safety_margin_pts = f64::NAN;
    input.config.tuned = Some(Hyper { kappa: f64::NAN, sim_sigma: -1.0, recency_tau: 0.0, noise_scale: 1e9, eta: f64::INFINITY });
    input.config.intense_factor = f64::NAN;
    input.config.away_factor = -3.0;
    input.calendar.push(CalendarSpan { start_ts: now - 86_400, end_ts: now + 86_400, regime: "intense".into() });
    input.calendar.push(CalendarSpan { start_ts: now + 86_400, end_ts: now, regime: "away".into() });
    let out = run(&input);
    assert!(out.warnings.iter().any(|w| w.contains("Fuseau")));
}

// ------------------------------------------------------------------------------------------
// plan, advice and modes paths
// ------------------------------------------------------------------------------------------

#[test]
fn plan_downgrade_for_a_light_user() {
    let (input, _) = synth(SynthConfig { seed: 31, weeks: 10, mean_weekly: 18.0, intensity_sigma: 0.15, ..Default::default() });
    let out = run(&input);
    let p = &out.plan;
    assert_eq!(p.verdict, "downgrade", "{}", p.body);
    assert_eq!(p.target_plan.as_deref(), Some("max"), "Pro (a tenth) cannot hold 18 points a week of Ultra");
    assert!(p.mean_unused_pct > 70.0);
    assert!(p.unused_eur_per_month > 100.0);
    let pro = p.by_plan.iter().find(|x| x.plan == "pro").unwrap();
    assert!(!pro.fits && pro.blocked_windows > 0 && pro.typical_block.is_some());
    assert!(p.by_plan.iter().find(|x| x.plan == "ultra").unwrap().is_current);
    assert!(p.usd_per_point.is_some() && p.weekly_allowance_usd.is_some());
    assert!(p.value_usd_30d > 0.0 && p.roi > 0.0);
    assert_eq!(p.by_regime.len(), 2, "busy and free weeks");
    assert!(p.body.contains("En semaine de cours") && p.body.contains("en vacances"), "{}", p.body);
    // a heavy but unblocked user keeps the plan
    let (input, _) = synth(SynthConfig { seed: 32, weeks: 10, mean_weekly: 75.0, intensity_sigma: 0.1, ..Default::default() });
    assert_eq!(run(&input).plan.verdict, "keep");
}

#[test]
fn advice_burn_before_reset_and_under_use() {
    let (input, _) = synth(SynthConfig { seed: 33, weeks: 10, mean_weekly: 45.0, current_h: 150.0, ..Default::default() });
    let out = run(&input);
    assert_eq!(out.advice.code, "burn_before_reset", "{} / {}", out.advice.title, out.advice.body);
    assert_eq!(out.advice.tone, "opportunity");
    assert!(out.advice.title.contains("points à utiliser avant"));
    assert!(out.advice.actions[0].contains("points par heure"));
    let (input, _) = synth(SynthConfig { seed: 34, weeks: 10, mean_weekly: 45.0, current_h: 60.0, ..Default::default() });
    let out = run(&input);
    assert_eq!(out.advice.code, "under_use", "{} / {}", out.advice.title, out.advice.body);
    assert!(out.advice.title.starts_with("Tu vas laisser environ"));
    assert!(out.advice.body.contains("en fin de semaine"));
    assert!(out.advice.actions.iter().any(|a| a.contains("× ton rythme habituel")));
}

#[test]
fn modes_rows_verdicts_and_mix() {
    let (input, _) = synth(SynthConfig { seed: 35, weeks: 10, mean_weekly: 55.0, current_h: 70.0, ..Default::default() });
    let out = run(&input);
    let md = &out.modes;
    assert!(!md.rows.is_empty());
    assert!(md.rows.iter().any(|r| r.label == "Fable · effort max"));
    assert!(md.rows.iter().any(|r| r.label == "Opus · effort moyen"));
    assert!(md.rows.iter().any(|r| r.label == "Sonnet · effort élevé"));
    // ordered by capability: family first, then effort
    let rank = |r: &ModeRow| (crate::modes::family_rank(&r.family), crate::modes::effort_rank(&r.effort));
    assert!(md.rows.windows(2).all(|w| rank(&w[0]) <= rank(&w[1])));
    // measured rates follow the generator's effort factors (1.2 points per session-hour x factor)
    let max = md.rows.iter().find(|r| r.mode == "opus:max").unwrap();
    let med = md.rows.iter().find(|r| r.mode == "opus:medium").unwrap();
    let ratio = max.rates[0].pts_per_h / med.rates[0].pts_per_h;
    assert!((ratio - 3.2).abs() < 0.5, "max / medium rate ratio {ratio}");
    assert!(md.recommended.is_some());
    let rec = md.rows.iter().find(|r| Some(&r.mode) == md.recommended.as_ref()).unwrap();
    assert_eq!(rec.verdict, "ok");
    assert!(md.rows.iter().take_while(|r| Some(&r.mode) != md.recommended.as_ref()).all(|r| r.verdict != "ok"));
    assert!(md.current.is_some());
    assert!(md.parallelism > 0.0);
    for r in md.rows.iter().filter(|r| r.verdict == "no") {
        assert!(r.exhausts_ts.is_some_and(|t| t > input.now && t <= out.meters[0].window_end));
    }
    if let Some(mx) = &md.mix {
        assert!(mx.text.starts_with("≈ "));
        assert!((mx.primary_hours + mx.fallback_hours - out.meters[0].pace.expected_session_h_remaining).abs() < 0.05);
    }
    let shares: f64 = md.rows.iter().map(|r| r.share_recent).sum();
    assert!(shares <= 1.0 + 1e-6 && shares > 0.9);
}

// ------------------------------------------------------------------------------------------
// 12.7 determinism, tuning
// ------------------------------------------------------------------------------------------

#[test]
fn determinism_identical_json() {
    let (input, _) = synth(SynthConfig { seed: 21, weeks: 10, ..Default::default() });
    let a = serde_json::to_string(&compute(&input)).unwrap();
    let b = serde_json::to_string(&compute(&input)).unwrap();
    assert_eq!(a, b);
    let mut other = input.clone();
    other.config.seed ^= 1;
    let c = serde_json::to_string(&compute(&other)).unwrap();
    assert_ne!(a, c, "the seed drives the Monte Carlo draws");
}

#[test]
fn tune_returns_a_grid_point_and_compute_uses_it() {
    let (mut input, _) = synth(SynthConfig { seed: 22, weeks: 14, ..Default::default() });
    let h = tune(&input).expect("enough history");
    assert!([5.0, 10.0, 15.0, 25.0, 40.0].contains(&h.kappa));
    assert!([0.6, 1.0, 1.6].contains(&h.sim_sigma));
    assert!([0.6, 1.0, 1.5].contains(&h.noise_scale));
    assert!([6.0, 10.0, 20.0].contains(&h.recency_tau));
    assert!([-0.6, -0.3, 0.0, 0.3, 0.6, 1.0].contains(&h.eta));
    assert!(h.eta != 0.0 || h.kappa == Hyper::default().kappa, "kappa is not searched when eta is 0");
    assert_eq!(tune(&input), Some(h.clone()), "tune is deterministic");
    input.config.tuned = Some(h);
    run(&input);
}

// ------------------------------------------------------------------------------------------
// 12.8 performance (release builds only: `cargo test --release -p cld-engine perf`)
// ------------------------------------------------------------------------------------------

#[test]
#[cfg_attr(debug_assertions, ignore = "timing is only meaningful in release builds")]
fn perf_compute_and_tune() {
    let (mut input, _) = synth(SynthConfig { seed: 30, weeks: 30, current_h: 80.0, ..Default::default() });
    // the real account has two weekly meters: add a Fable-scoped one with samples of its own
    let mut scoped = input.meters[0].clone();
    scoped.key = "weekly_scoped:fable".into();
    scoped.families = vec!["fable".into()];
    scoped.parent = Some("weekly_all".into());
    scoped.allowance_share = Some(0.5);
    for s in scoped.samples.iter_mut() {
        s.pct = (s.pct * 0.9).round();
    }
    input.meters.push(scoped);
    let out = compute(&input); // warm the time zone cache
    assert!(out.windows.len() >= 26);
    // Best of five: the bound is on the cost of the computation, and a single sample mostly
    // measures what else the machine is doing (other builds run while this crate is tested).
    let mut all = Vec::new();
    for _ in 0..5 {
        let t = std::time::Instant::now();
        std::hint::black_box(compute(&input));
        all.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let ms = all.iter().copied().fold(f64::INFINITY, f64::min);
    assert!(ms < 150.0, "compute took {ms:.1} ms at best ({all:.1?})");
    let t = std::time::Instant::now();
    let h = tune(&input);
    let s = t.elapsed().as_secs_f64();
    assert!(h.is_some());
    assert!(s < 3.0, "tune took {s:.2} s");
    eprintln!("perf: compute {ms:.1} ms (five runs: {all:.1?}), tune {:.0} ms", s * 1e3);
}

#[test]
#[ignore = "diagnostic"]
fn diag_rates() {
    for nl in [0.0, 0.2, 0.4] {
        let mut v = Vec::new();
        for seed in 1..=8 {
            let (input, _) = synth(SynthConfig { seed, weeks: 8, non_local_share: nl, ..Default::default() });
            let out = compute(&input);
            v.push(format!("{:.4}/{}/{}", out.rates[0].pooled_pts_per_usd.unwrap_or(0.0), out.rates[0].blocks, out.rates[0].stage));
        }
        eprintln!("nl {nl}: {}", v.join(" "));
    }
    let fams = vec![("fable".to_string(), 0.15, 0.45), ("opus".to_string(), 0.06, 0.4), ("sonnet".to_string(), 0.03, 0.15)];
    for seed in 1..=4 {
        let (input, _) = synth(SynthConfig { seed, weeks: 10, families: fams.clone(), family_block_h: 6, non_local_share: 0.2, ..Default::default() });
        let out = compute(&input);
        eprintln!("per-family seed {seed}: {} {:?}", out.rates[0].stage, out.rates[0].pts_per_usd.iter().map(|x| (x.family.clone(), x.pts_per_usd, x.fitted)).collect::<Vec<_>>());
    }
}

#[test]
#[ignore = "diagnostic: CLD_REAL=<engine input json>"]
fn diag_real() {
    let Ok(path) = std::env::var("CLD_REAL") else { return };
    let input: EngineInput = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let p = crate::engine::prepare(&input);
    let m = &p.meters[0];
    let f = |t: i64| { let l = crate::tz::civil(t); format!("{:02}-{:02} {:02}:{:02}", l.month, l.mday, l.hour, l.minute) };
    eprintln!("resets: {:?}", m.tl.resets.iter().map(|r| f(*r)).collect::<Vec<_>>());
    for s in &m.tl.segments {
        eprintln!("seg start {} known {} end {:?} n {} first {:?} last {:?}", f(s.start), s.known_start, s.end.map(f), s.samples.len(), s.samples.first().map(|x| (f(x.0), x.1)), s.samples.last().map(|x| (f(x.0), x.1)));
    }
    for w in &m.wins {
        eprintln!("win {} demand {:.1} organic {:.1} obs {:.2} capped {} extra {} daily {:?}", f(w.start), w.demand, w.organic, w.observed_frac, w.capped, w.extra_resets, w.daily.iter().map(|x| (x * 10.0).round() / 10.0).collect::<Vec<_>>());
        let n = w.pts.len();
        let act: Vec<f64> = w.pts.iter().copied().filter(|v| *v > 0.05).collect();
        eprintln!("    median active {:.2}, last 8 h {:?}", crate::util::median(&act), w.pts[n.saturating_sub(8)..].iter().map(|x| (x * 10.0).round() / 10.0).collect::<Vec<_>>());
    }
    eprintln!("rate fit: stage {} pooled {:?} blocks {} mape {:?}", m.fit.stage, m.fit.pooled, m.fit.blocks, m.fit.mape);
    let rate_from = p.clock.idx(input.now - 12 * 7 * 86_400).unwrap_or(0);
    for b in m.blocks.iter().filter(|b| b.i0 >= rate_from && b.total_cost() >= 1.0) {
        let c = b.total_cost();
        eprintln!("block {} +{}h du {:.1} cost {:.1} q {:.3} umax {:.0}", f((p.clock.lo + b.i0 as i64) * 3600), b.i1 - b.i0, b.du, c, b.du / c, b.umax);
    }
}

#[test]
fn daily_budgets_follow_the_long_local_rhythm() {
    // Three sparsely observed weeks of meter history, but months of local usage that only
    // happens on weekend afternoons: the day-by-day budgets must put the points there.
    let ws = ANCHOR - WEEK;
    let now = ws + 6 * 3600;
    let mut samples = Vec::new();
    for k in 1..=3i64 {
        let s = ws - k * WEEK;
        samples.push((s + 3600, 0.0));
        samples.push((s + 3 * 86_400, 20.0));
        samples.push((s + 6 * 86_400 + 20 * 3600, 60.0));
    }
    samples.push((now - 600, 1.0));
    samples.sort_by_key(|s| s.0);
    let mut input = bare(now);
    input.meters.push(weekly(samples, Some(ANCHOR)));
    let tz = crate::tz::Tz::new("Europe/Paris").0;
    let mut t = (ws - 16 * WEEK).div_euclid(3600) * 3600;
    while t < ws {
        let l = tz.local(t);
        if l.wd >= 5 && (14..18).contains(&l.hour) {
            input.hours.push(HourUsage { hour_ts: t, family: "opus".into(), cost_usd: 6.0, active_minutes: 40, requests: 20, ..Default::default() });
        }
        t += 3600;
    }
    let out = run(&input);
    let days = &out.meters[0].days;
    assert_eq!(days.len(), 8, "{:?}", days.iter().map(|d| &d.label).collect::<Vec<_>>());
    let fut: Vec<&DayPlan> = days.iter().filter(|d| d.when == "future").collect();
    let we: Vec<f64> = fut.iter().filter(|d| d.label.starts_with("sam.") || d.label.starts_with("dim.")).map(|d| d.budget_pts).collect();
    let wd: Vec<f64> = fut.iter().filter(|d| !(d.label.starts_with("sam.") || d.label.starts_with("dim."))).map(|d| d.budget_pts).collect();
    assert_eq!(we.len(), 2);
    let mwd = wd.iter().sum::<f64>() / wd.len() as f64;
    assert!(we.iter().all(|v| *v > 3.0 * mwd + 1.0), "weekend {we:?} vs weekdays {wd:?}");
    let p = &out.meters[0].pace;
    assert!((p.days_remaining - 6.75).abs() < 0.01);
    assert!((p.max_pts_per_day - (p.target_pct - out.meters[0].used_pct_est) / p.days_remaining).abs() < 0.02);
}

#[test]
fn fillup_is_organic_excess_and_plan_mentions_it() {
    // A week whose last hour burns 30 points on purpose: fill-up detected, not capped,
    // and the plan advisor says how often the remainder was burnt.
    let (mut input, _) = synth(SynthConfig { seed: 41, weeks: 8, mean_weekly: 50.0, current_h: 40.0, ..Default::default() });
    let ws = ANCHOR - 2 * WEEK;
    let m = &mut input.meters[0];
    let before = m.samples.iter().filter(|s| s.ts < ws && s.ts >= ws - WEEK).map(|s| s.pct).fold(0.0, f64::max);
    m.samples.retain(|s| !(s.ts >= ws - 3600 && s.ts < ws));
    for q in 0..4 {
        m.samples.push(MeterSample { ts: ws - 3600 + q * 900, pct: (before + 10.0 * q as f64).min(100.0), resets_at: Some(ws), source: "mod".into() });
    }
    m.samples.sort_by_key(|s| s.ts);
    let out = run(&input);
    let w = out.windows.iter().find(|w| w.end == ws).unwrap();
    assert!(w.fillup_pts > 15.0, "fill-up {}", w.fillup_pts);
    assert!(!w.capped);
    assert!(out.plan.body.contains("Tu as brûlé le reste avant le reset"), "{}", out.plan.body);
}

#[test]
fn hot_start_is_not_extrapolated_before_a_day() {
    // 40 points in the first two hours: the multiplier must stay close to 1 (lambda is scaled
    // by elapsed / 24 h), so p50 stays near U + a typical remainder.
    let (input, _) = synth(SynthConfig { seed: 42, weeks: 10, mean_weekly: 60.0, intensity_sigma: 0.1, current_h: 2.0, ..Default::default() });
    let mut hot = input.clone();
    let ws = ANCHOR - WEEK;
    let m = &mut hot.meters[0];
    m.samples.retain(|s| s.ts < ws);
    m.samples.push(MeterSample { ts: ws + 600, pct: 1.0, resets_at: Some(ANCHOR), source: "mod".into() });
    m.samples.push(MeterSample { ts: hot.now - 60, pct: 40.0, resets_at: Some(ANCHOR), source: "mod".into() });
    let out = run(&hot);
    let f = &out.meters[0].forecast;
    let typ: Vec<f64> = out.windows.iter().filter(|w| w.complete).take(6).map(|w| w.final_pct - w.fillup_pts).collect();
    let mean = typ.iter().sum::<f64>() / typ.len() as f64;
    assert!(f.p50 < 40.0 + 1.25 * mean, "p50 {} with typical weeks of {mean:.0}", f.p50);
}

#[test]
fn scoped_meter_projected_from_parent_hits_first() {
    // A Fable-scoped meter (half the allowance) with no history of its own, in a week where
    // almost every local point is Fable: projected from the parent, it hits first and the
    // advice names it and proposes another family.
    let fams = vec![("fable".to_string(), 0.15, 0.7), ("opus".to_string(), 0.06, 0.3)];
    let (mut input, _) = synth(SynthConfig { seed: 43, weeks: 8, mean_weekly: 80.0, current_h: 60.0, families: fams, non_local_share: 0.0, ..Default::default() });
    input.meters.push(MeterInput {
        key: "weekly_scoped:fable".into(),
        label: "Hebdo · Fable".into(),
        families: vec!["fable".into()],
        window_s: WEEK,
        resets_at: Some(ANCHOR),
        parent: Some("weekly_all".into()),
        allowance_share: Some(0.5),
        samples: Vec::new(),
    });
    let out = run(&input);
    let (p, s) = (&out.meters[0], &out.meters[1]);
    assert_eq!(s.forecast.method, "parent");
    assert_eq!(s.forecast.confidence, "low");
    assert!(s.estimated);
    assert!(s.forecast.p50 > p.forecast.p50, "scoped {} vs parent {}", s.forecast.p50, p.forecast.p50);
    assert!(!s.series.fan.is_empty());
    if s.forecast.p_hit >= 0.5 && p.forecast.p_hit >= 0.5 {
        assert_eq!(out.advice.meter, "weekly_scoped:fable");
    }
    if out.advice.meter == "weekly_scoped:fable" {
        assert!(!out.advice.actions.iter().any(|a| a.contains("Mode conseillé : Fable")), "{:?}", out.advice.actions);
    }
}

#[test]
fn percentages_above_200_are_written_plus_de_200() {
    assert_eq!(crate::fmt_fr::pct(283.4), "plus de 200\u{a0}%");
    assert_eq!(crate::fmt_fr::pct(160.0), "160\u{a0}%");
}

// ------------------------------------------------------------------------------------------
// round 2: day modes, adaptive budget, elasticity
// ------------------------------------------------------------------------------------------

/// Hand-made history: `weeks` complete weeks rising linearly to `weekly` points (a sample every
/// half hour), then the current week as (hours from its start, pct) knots joined linearly up to
/// `now`.
fn linear_history(weeks: i64, weekly: f64, now: i64, cur: &[(f64, f64)]) -> EngineInput {
    let ws = ANCHOR - WEEK;
    let r1 = |v: f64| (v * 10.0).round() / 10.0;
    let mut samples = Vec::new();
    for k in 1..=weeks {
        let s = ws - k * WEEK;
        for q in 0..336 {
            samples.push((s + q * 1800 + 60, r1(weekly * q as f64 / 335.0)));
        }
    }
    let at = |x: f64| -> f64 {
        let mut v = cur.first().map(|c| c.1).unwrap_or(0.0);
        for q in cur.windows(2) {
            if x >= q[0].0 {
                let f = ((x - q[0].0) / (q[1].0 - q[0].0).max(1e-9)).min(1.0);
                v = q[0].1 + f * (q[1].1 - q[0].1);
            }
        }
        v
    };
    let mut t = ws + 60;
    while t < now - 60 {
        samples.push((t, r1(at((t - ws) as f64 / 3600.0))));
        t += 1800;
    }
    samples.push((now - 30, r1(at((now - ws) as f64 / 3600.0))));
    let mut input = bare(now);
    input.meters.push(weekly_meter(samples));
    input
}

fn weekly_meter(samples: Vec<(i64, f64)>) -> MeterInput {
    weekly(samples, Some(ANCHOR))
}

/// Calendar span of the local day `mday` of November 2026 (Europe/Paris, rollover at 4 h).
fn day_span(mday: i64, regime: &str) -> CalendarSpan {
    // 2026-11-01T03:00:00Z = 04:00 in Paris
    let start = 1_793_502_000 + (mday - 1) * 86_400;
    CalendarSpan { start_ts: start, end_ts: start + 86_400, regime: regime.into() }
}

fn day<'a>(out: &'a EngineOutput, label: &str) -> &'a DayPlan {
    out.meters[0].days.iter().find(|d| d.label == label).unwrap_or_else(|| panic!("no day {label}"))
}

#[test]
fn day_span_helper_matches_the_day_plan() {
    let input = linear_history(4, 70.0, ANCHOR - WEEK + 16 * 3600, &[(0.0, 0.0), (16.0, 5.0)]);
    let out = run(&input);
    let sat = day(&out, "sam. 14");
    let span = day_span(14, "intense");
    assert_eq!((sat.start, sat.end), (span.start_ts, span.end_ts));
    assert!(out.meters[0].days.iter().all(|d| d.mode == "normal"));
}

#[test]
fn intense_days_raise_the_projection_and_take_budget() {
    // Friday noon, 5 points used; past weeks rise steadily to 70.
    let now = ANCHOR - WEEK + 16 * 3600;
    let base_in = linear_history(5, 70.0, now, &[(0.0, 0.0), (16.0, 5.0)]);
    let base = run(&base_in);
    let mut hot_in = base_in.clone();
    hot_in.calendar.push(day_span(14, "intense"));
    hot_in.calendar.push(day_span(15, "intense"));
    let hot = run(&hot_in);
    let (fb, fh) = (&base.meters[0].forecast, &hot.meters[0].forecast);
    assert!(fh.p50 > fb.p50 + 10.0, "intense weekend must raise the projection: {} vs {}", fh.p50, fb.p50);
    assert!(fh.p10 > fb.p10 && fh.p90 > fb.p90);
    for l in ["sam. 14", "dim. 15"] {
        assert_eq!(day(&hot, l).mode, "intense");
        assert!(day(&hot, l).budget_pts > 1.3 * day(&base, l).budget_pts, "{l}: {} vs {}", day(&hot, l).budget_pts, day(&base, l).budget_pts);
        assert!(day(&hot, l).expected_pts > 1.5 * day(&base, l).expected_pts);
    }
    // the other days give way: the total is still what is left before the target
    for l in ["lun. 16", "mar. 17", "mer. 18"] {
        assert_eq!(day(&hot, l).mode, "normal");
        assert!(day(&hot, l).budget_pts < day(&base, l).budget_pts);
    }
    assert!(hot.advice.body.contains("samedi et dimanche à fond"), "{}", hot.advice.body);
    assert!(hot.advice.actions.iter().any(|a| a.starts_with("Samedi et dimanche à fond : tu peux y mettre")), "{:?}", hot.advice.actions);
    // week-level regime detection is untouched by day modes
    assert_eq!(hot.regime.current, base.regime.current);
    assert_eq!(hot.regime.basis, base.regime.basis);
}

#[test]
fn away_days_lower_the_projection_and_free_budget() {
    let now = ANCHOR - WEEK + 16 * 3600;
    let base_in = linear_history(5, 70.0, now, &[(0.0, 0.0), (16.0, 5.0)]);
    let base = run(&base_in);
    let mut away_in = base_in.clone();
    for d in 16..=18 {
        away_in.calendar.push(day_span(d, "away"));
    }
    let away = run(&away_in);
    let (fb, fa) = (&base.meters[0].forecast, &away.meters[0].forecast);
    assert!(fa.p50 < fb.p50 - 15.0, "three days away must lower the projection: {} vs {}", fa.p50, fb.p50);
    assert!(fa.p50 > away.meters[0].used_pct_est);
    for l in ["lun. 16", "mar. 17", "mer. 18"] {
        let d = day(&away, l);
        assert_eq!(d.mode, "away");
        assert!(d.budget_pts < 0.1 * day(&base, l).budget_pts, "{l}: {}", d.budget_pts);
        assert!(d.expected_pts < 0.1 * day(&base, l).expected_pts + 0.05);
    }
    for l in ["sam. 14", "dim. 15", "jeu. 19"] {
        assert!(day(&away, l).budget_pts > 1.3 * day(&base, l).budget_pts);
    }
    assert!(away.advice.body.contains("absent lundi, mardi et mercredi"), "{}", away.advice.body);
    // the daily maximum is that of a day the user is there: three days less to share with
    let (pb, pa) = (&base.meters[0].pace, &away.meters[0].pace);
    assert_eq!(pb.days_remaining, pa.days_remaining);
    assert!(pa.max_pts_per_day > 1.5 * pb.max_pts_per_day, "{} vs {}", pa.max_pts_per_day, pb.max_pts_per_day);
    // a single day away is no "away week": the regime is not forced by the calendar
    assert_ne!(away.regime.current, "away");
    assert_ne!(away.regime.basis, "calendar");
    // past weeks declared "à fond" are read at their normal rhythm when used as analogs (6.10):
    // they were twice the usual pace, so the projection of this week drops
    let mut past_in = base_in.clone();
    past_in.calendar.push(CalendarSpan { start_ts: now - 30 * 86_400, end_ts: ANCHOR - WEEK, regime: "intense".into() });
    let pp = run(&past_in).meters[0].forecast.p50;
    assert!(pp < fb.p50 - 10.0 && pp > base.meters[0].used_pct_est, "{pp} vs {}", fb.p50);
    // a span over the whole window is still a week-level regime
    let mut week_in = base_in.clone();
    week_in.calendar.push(CalendarSpan { start_ts: ANCHOR - WEEK, end_ts: ANCHOR, regime: "away".into() });
    let week = run(&week_in);
    assert_eq!(week.regime.current, "away");
    assert_eq!(week.regime.basis, "calendar");
    assert!(week.meters[0].forecast.p50 < fa.p50);
}

#[test]
fn marking_a_future_day_does_not_move_past_days() {
    // Monday morning: four days of the window are gone. Marking Tuesday "à fond" and Wednesday
    // "absent" replans today and the days ahead, never the days already gone.
    let now = ANCHOR - WEEK + 84 * 3600;
    let base_in = linear_history(5, 70.0, now, &[(0.0, 0.0), (30.0, 6.0), (60.0, 30.0), (84.0, 34.0)]);
    let base = run(&base_in);
    let mut marked_in = base_in.clone();
    marked_in.calendar.push(day_span(17, "intense"));
    marked_in.calendar.push(day_span(18, "away"));
    let marked = run(&marked_in);
    let past: Vec<&DayPlan> = base.meters[0].days.iter().filter(|d| d.when == "past").collect();
    assert!(past.len() >= 4, "{:?}", base.meters[0].days.iter().map(|d| (&d.label, &d.when)).collect::<Vec<_>>());
    for b in past {
        let m = day(&marked, &b.label);
        assert_eq!(m.when, "past");
        assert_eq!((m.budget_pts, m.planned_pts, m.end_pct_budget, m.status.as_str()), (b.budget_pts, b.planned_pts, b.end_pct_budget, b.status.as_str()), "{}", b.label);
    }
    // ... while the days ahead do follow the marks
    assert!(day(&marked, "mar. 17").budget_pts > 1.3 * day(&base, "mar. 17").budget_pts);
    assert!(day(&marked, "mer. 18").budget_pts < 0.1 * day(&base, "mer. 18").budget_pts);
}

/// Five complete weeks at a steady `rate` points per hour (the previous one shaped by
/// `prev(t)`, a multiplier of the rate at time t), then the current week at the same rate up to
/// `now`, a sample every half hour.
fn steady_history(rate: f64, now: i64, prev: &dyn Fn(i64) -> f64) -> EngineInput {
    let ws = ANCHOR - WEEK;
    let r1 = |v: f64| (v * 10.0).round() / 10.0;
    let mut samples = Vec::new();
    for k in 1..=5i64 {
        let s = ws - k * WEEK;
        let mut v = 0.0;
        for q in 0..336 {
            let t = s + q * 1800;
            samples.push((t + 60, r1(v)));
            v += rate * 0.5 * if k == 1 { prev(t) } else { 1.0 };
        }
    }
    let mut t = ws + 60;
    while t < now - 60 {
        samples.push((t, r1(rate * (t - ws) as f64 / 3600.0)));
        t += 1800;
    }
    let mut input = bare(now);
    input.meters.push(weekly_meter(samples));
    input
}

#[test]
fn past_day_modes_do_not_distort_analogs() {
    // The previous week is the most recent analog. Had the user gone "à fond" on its weekend,
    // or been away, the forecast of this week must read it at its normal rhythm once the
    // calendar says so.
    let now = ANCHOR - WEEK + 40 * 3600;
    let rate = 0.35;
    let (sat, sun) = (day_span(7, "intense"), day_span(8, "intense"));
    let weekend = |t: i64| t >= sat.start_ts && t < sun.end_ts;
    let p50 = |input: &EngineInput| run(input).meters[0].forecast.p50;
    let base = p50(&steady_history(rate, now, &|_| 1.0));
    let hot_in = steady_history(rate, now, &|t| if weekend(t) { 2.0 } else { 1.0 });
    let hot = p50(&hot_in);
    assert!(hot > base + 2.0, "an undeclared hot weekend raises the projection: {hot} vs {base}");
    let mut hot_decl = hot_in.clone();
    hot_decl.calendar.extend([sat.clone(), sun.clone()]);
    let hd = p50(&hot_decl);
    assert!((hd - base).abs() < 0.2 * (hot - base), "declared intense weekend read at the normal rhythm: {hd} vs {base} (undeclared {hot})");
    let away_in = steady_history(rate, now, &|t| if weekend(t) { 0.0 } else { 1.0 });
    let away = p50(&away_in);
    assert!(away < base - 2.0, "an undeclared empty weekend lowers the projection: {away} vs {base}");
    let mut away_decl = away_in.clone();
    away_decl.calendar.extend([day_span(7, "away"), day_span(8, "away")]);
    let ad = p50(&away_decl);
    assert!((ad - base).abs() < 0.2 * (base - away), "declared away weekend refilled at the window's level: {ad} vs {base} (undeclared {away})");
    // the current window's own marks still apply on top
    let mut both = hot_decl.clone();
    both.calendar.push(day_span(14, "intense"));
    assert!(p50(&both) > hd + 3.0);
}

#[test]
fn an_intense_day_gets_a_real_budget_even_when_usually_idle() {
    // Same history as `daily_budgets_follow_the_long_local_rhythm`: the user only ever works on
    // weekend afternoons. Tuesday marked "à fond" must still receive points.
    let ws = ANCHOR - WEEK;
    let now = ws + 6 * 3600;
    let mut samples = Vec::new();
    for k in 1..=3i64 {
        let s = ws - k * WEEK;
        samples.extend([(s + 3600, 0.0), (s + 3 * 86_400, 20.0), (s + 6 * 86_400 + 20 * 3600, 60.0)]);
    }
    samples.push((now - 600, 1.0));
    samples.sort_by_key(|s| s.0);
    let mut input = bare(now);
    input.meters.push(weekly_meter(samples));
    let tz = crate::tz::Tz::new("Europe/Paris").0;
    let mut t = (ws - 16 * WEEK).div_euclid(3600) * 3600;
    while t < ws {
        let l = tz.local(t);
        if l.wd >= 5 && (14..18).contains(&l.hour) {
            input.hours.push(HourUsage { hour_ts: t, family: "opus".into(), cost_usd: 6.0, active_minutes: 40, requests: 20, ..Default::default() });
        }
        t += 3600;
    }
    let base = run(&input);
    input.calendar.push(day_span(17, "intense"));
    let out = run(&input);
    let left = out.meters[0].pace.target_pct - out.meters[0].used_pct_est;
    assert!(day(&base, "mar. 17").budget_pts < 0.04 * left, "idle Tuesday: {}", day(&base, "mar. 17").budget_pts);
    let tue = day(&out, "mar. 17");
    assert_eq!(tue.mode, "intense");
    assert!(tue.budget_pts > 0.12 * left, "intense Tuesday: {} of {left}", tue.budget_pts);
    assert!(out.meters[0].forecast.p50 > base.meters[0].forecast.p50);
}

#[test]
fn overspending_today_lowers_the_following_days_and_says_so() {
    // Monday 16:00 local. The meter stood at 30 at the day rollover (04:00) and is at 60 now.
    let ws = ANCHOR - WEEK;
    let now = ws + 91 * 3600;
    let input = linear_history(5, 70.0, now, &[(0.0, 0.0), (79.0, 30.0), (91.0, 60.0)]);
    let out = run(&input);
    let m = &out.meters[0];
    let today = m.days.iter().find(|d| d.when == "today").unwrap();
    assert_eq!(today.label, "lun. 16");
    // planned: (97 - 30) shared over the 89 hours left at the rollover, 24 of them today
    assert!((today.planned_pts - 67.0 * 24.0 / 89.0).abs() < 1.0, "planned {}", today.planned_pts);
    assert!((m.pace.today_spent_pts - 30.0).abs() < 0.6, "spent {}", m.pace.today_spent_pts);
    assert_eq!(today.status, "over");
    assert!(today.budget_pts > today.planned_pts, "today's budget counts what is already spent");
    let fut: Vec<&DayPlan> = m.days.iter().filter(|d| d.when == "future").collect();
    assert_eq!(fut.len(), 3);
    for d in &fut {
        assert!(d.budget_pts < d.planned_pts - 2.0, "{}: budget {} planned {}", d.label, d.budget_pts, d.planned_pts);
    }
    let line = out.advice.actions.iter().find(|a| a.starts_with("Tu as dépassé de")).unwrap_or_else(|| panic!("{:?}", out.advice.actions));
    assert!(line.contains("aujourd'hui : les jours suivants passent en moyenne de"), "{line}");
    // past days keep the initial plan and are judged against it
    let fri = day(&out, "ven. 13");
    assert_eq!(fri.planned_pts, fri.budget_pts);
    assert!(["ok", "under", "over"].contains(&fri.status.as_str()));
}

#[test]
fn spending_less_than_planned_frees_points_for_the_next_days() {
    // Monday 16:00 local, nothing spent since the rollover: the unused part of today moves on.
    let ws = ANCHOR - WEEK;
    let now = ws + 91 * 3600;
    let input = linear_history(5, 70.0, now, &[(0.0, 0.0), (79.0, 30.0), (91.0, 30.0)]);
    let out = run(&input);
    let m = &out.meters[0];
    let today = m.days.iter().find(|d| d.when == "today").unwrap();
    assert_eq!(today.status, "ok", "never under before the day is over");
    assert!(m.pace.today_spent_pts < 0.5);
    assert!((today.planned_pts - m.pace.today_planned_pts).abs() < 1e-9);
    let fut: Vec<&DayPlan> = m.days.iter().filter(|d| d.when == "future").collect();
    for d in &fut {
        assert!(d.budget_pts > d.planned_pts + 1.0, "{}: budget {} planned {}", d.label, d.budget_pts, d.planned_pts);
    }
    let line = out.advice.actions.iter().find(|a| a.contains("d'avance : demain passe à")).unwrap_or_else(|| panic!("{:?}", out.advice.actions));
    assert!(line.starts_with("Tu as "), "{line}");
    // right at the rollover nothing has moved yet: planned and current budgets agree
    let at_roll = linear_history(5, 70.0, ws + 79 * 3600 + 120, &[(0.0, 0.0), (79.0, 30.0), (80.0, 30.0)]);
    let o2 = run(&at_roll);
    for d in o2.meters[0].days.iter().filter(|d| d.when != "past") {
        assert!((d.budget_pts - d.planned_pts).abs() < 0.3, "{}: {} vs {}", d.label, d.budget_pts, d.planned_pts);
    }
    assert!(!o2.advice.actions.iter().any(|a| a.contains("d'avance") || a.contains("dépassé")));
}

#[test]
fn recent_runway_needs_a_full_day_inside_the_window() {
    let ws = ANCHOR - WEEK;
    // 40 points in the first 12 hours: no "last 24 hours" pace yet
    let early = run(&linear_history(5, 70.0, ws + 12 * 3600, &[(0.0, 0.0), (12.0, 40.0)]));
    assert_eq!(early.meters[0].pace.runway_days_recent, None);
    assert!(!early.advice.body.contains("dernières 24"), "{}", early.advice.body);
    assert!(early.meters[0].burn.pts_last_24h > 30.0, "the burn still reports it");
    // 30 hours in, 50 points in the last 24: 100 % in 0.8 day at that pace, days later at the usual one
    let late = run(&linear_history(5, 70.0, ws + 30 * 3600, &[(0.0, 0.0), (6.0, 10.0), (30.0, 60.0)]));
    let p = &late.meters[0].pace;
    let r = p.runway_days_recent.expect("a recent runway");
    assert!((r - 0.8).abs() < 0.1, "runway {r}");
    assert!(p.runway_days_usual.is_some_and(|u| u > r + 1.0), "usual {:?}", p.runway_days_usual);
    assert!(late.advice.body.contains("Au rythme des dernières 24"), "{}", late.advice.body);
}

#[test]
fn recent_runway_sentence_only_when_it_differs_from_the_usual_rhythm() {
    let tz = crate::tz::Tz::new("Europe/Paris").0;
    let now = ANCHOR - 4 * 86_400;
    let fc = Forecast { method: "analog".into(), p10: 90.0, p50: 120.0, p90: 150.0, p_hit: 0.8, p_block: 0.8, outcome: "will_block".into(), hit_ts_p50: Some(now + 2 * 86_400), ..Default::default() };
    let body = |usual: Option<f64>, recent: Option<f64>| {
        let pace = Pace { target_pct: 97.0, runway_days_usual: usual, runway_days_recent: recent, days_remaining: 4.0, ..Default::default() };
        let m = crate::advice::MeterAdv {
            key: "weekly_all",
            label: "Hebdo",
            observed: true,
            weekly: true,
            primary: true,
            u: 60.0,
            target: 97.0,
            end: ANCHOR,
            forecast: &fc,
            pace: &pace,
            days: &[],
            reset: None,
            room_cap: None,
        };
        crate::advice::advise(&[m], &ModesOutput::default(), &tz, now, 4).body
    };
    assert!(!body(Some(2.0), Some(2.3)).contains("dernières 24"), "close to the usual rhythm: nothing to add");
    assert!(body(Some(2.0), Some(0.6)).contains("dernières 24"));
    assert!(body(None, Some(1.5)).contains("dernières 24"));
    assert!(!body(Some(2.0), None).contains("dernières 24"));
    assert!(!body(Some(2.0), Some(4.5)).contains("dernières 24"), "after the reset: not shown");
}

/// Reaching 100 % at the very end of the week is the goal, not an alarm: only being blocked
/// earlier than that is one, and on the last day a point kept is a point lost.
#[test]
fn only_an_early_block_is_an_alarm() {
    use crate::forecast::{late_h, outcome};
    let of = |u, p_hit, p_block, left| outcome("analog", u, p_hit, p_block, left, 168.0);
    assert_eq!(late_h(168.0), 2.0);
    assert_eq!(of(48.0, 0.6, 0.1, 9.7), "full");
    assert_eq!(of(48.0, 0.9, 0.7, 9.7), "will_block");
    assert_eq!(of(48.0, 0.6, 0.3, 60.0), "may_block");
    assert_eq!(of(48.0, 0.3, 0.3, 9.7), "room", "last day: keep using it");
    assert_eq!(of(100.0, 1.0, 1.0, 1.5), "full");
    assert_eq!(of(100.0, 1.0, 1.0, 3.0), "blocked");
    assert_eq!(outcome("none", 10.0, 0.0, 0.0, 60.0, 168.0), "unknown");

    let tz = crate::tz::Tz::new("Europe/Paris").0;
    let now = ANCHOR - 9 * 3600;
    let fc = Forecast {
        method: "analog".into(),
        p10: 80.0,
        p50: 101.0,
        p90: 106.0,
        p_hit: 0.6,
        p_block: 0.1,
        outcome: "full".into(),
        hit_ts_p50: Some(ANCHOR - 5000),
        ..Default::default()
    };
    let pace = Pace { target_pct: 97.0, days_remaining: 0.4, throttle: Some(0.9), ..Default::default() };
    let reset = ResetEvent { ts: now - 2 * 86_400, from_pct: 100.0, to_pct: 0.0, given_back_pts: 100.0, kind: "limit_reset".into() };
    let m = crate::advice::MeterAdv {
        key: "weekly_all",
        label: "Hebdo",
        observed: true,
        weekly: true,
        primary: true,
        u: 48.0,
        target: 97.0,
        end: ANCHOR,
        forecast: &fc,
        pace: &pace,
        days: &[],
        reset: Some(&reset),
        room_cap: None,
    };
    let a = crate::advice::advise(&[m], &ModesOutput::default(), &tz, now, 4);
    assert_eq!((a.tone.as_str(), a.code.as_str()), ("ok", "full_use"), "{a:?}");
    assert!(a.body.starts_with("Reset utilisé"), "the drop is explained: {}", a.body);
    assert!(a.actions[0].contains("52 points") && !a.actions.iter().any(|x| x.contains("Réduis")), "{:?}", a.actions);
}

/// The live risk of being blocked never exceeds the chance of reaching 100, and vanishes over the
/// last two hours of the week.
#[test]
fn the_block_risk_counts_only_the_time_that_matters() {
    let hot = |h: f64, end: f64| run(&current_week(21, h, &ramp(900, 0.0, (h * 3600.0) as i64 - 60, end))).meters[0].forecast.clone();
    let early = hot(60.0, 85.0);
    assert!(early.p_hit > 0.5 && early.p_block > 0.5 && early.p_block <= early.p_hit, "{early:?}");
    assert_eq!(early.outcome, "will_block");
    let late = hot(166.5, 98.0);
    assert_eq!(late.p_block, 0.0, "{late:?}");
    assert!(["full", "room"].contains(&late.outcome.as_str()), "{late:?}");
}

#[test]
fn away_days_cost_what_past_weeks_show() {
    use crate::curve::Win;
    use crate::forecast::{away_loss, Cand};
    let (input, _) = synth(SynthConfig { seed: 7, weeks: 8, cap: false, mean_weekly: 60.0, ..Default::default() });
    let p = crate::engine::prepare(&input);
    let base = p.meters[0].wins.iter().find(|w| w.complete && w.has_samples).unwrap().clone();
    let week = |landing: f64, away: f64| {
        let mut w = base.clone();
        (w.demand, w.given_back, w.away_frac) = (landing, 0.0, away);
        w
    };
    let of = |ws: &[Win]| away_loss(&ws.iter().map(|w| Cand { w, age: 1.0 }).collect::<Vec<_>>());
    let half = 0.5;
    assert_eq!(of(&[]), 0.5, "nothing known: the prior");
    assert_eq!(of(&[week(60.0, 0.0), week(62.0, 0.0)]), 0.5, "no away week yet");
    // four away days each week and still 98 %: everything is made up
    let made_up: Vec<Win> = (0..7).map(|_| week(98.0, half)).collect();
    assert!(of(&made_up) < 0.12, "{}", of(&made_up));
    // weeks that land at half of the usual level: nothing is
    let mut lost: Vec<Win> = (0..5).map(|_| week(40.0, half)).collect();
    lost.extend((0..5).map(|_| week(80.0, 0.0)));
    assert!(of(&lost) > 0.85, "{}", of(&lost));
    // a reset does not make a week land at 200 %
    let mut r = week(198.0, half);
    r.given_back = 100.0;
    assert!((of(&[r]) - of(&[week(98.0, half)])).abs() < 1e-9);
}

/// A heavy start says that the work is heavy, not that a user who aims at 100 % will go past it.
#[test]
fn the_intensity_multiplier_leaves_the_budget_part_alone() {
    let r = crate::forecast::Rem { work: 10.0, budget: 40.0 };
    assert_eq!(r.at(1.0), 50.0);
    assert_eq!(r.at(2.0), 60.0);
}

/// Weeks with a limit reset are scored too, from the reset on, against the meter that restarted.
#[test]
fn the_backtest_scores_a_reset_week_after_its_reset() {
    let (input, _) = synth(SynthConfig { seed: 7, weeks: 8, cap: false, mean_weekly: 60.0, off_cycle_reset: Some((2, 80.0)), ..Default::default() });
    let p = crate::engine::prepare(&input);
    let m = &p.meters[0];
    let k = m.wins.iter().position(|w| w.extra_resets > 0).expect("the week with the reset");
    let w = &m.wins[k];
    let pts = crate::backtest::points(&m.wins, &p.rfit, &[], m.w_s, p.hw, 1, &|_| Default::default());
    let of: Vec<_> = pts.iter().filter(|x| x.k == k).collect();
    assert!(!of.is_empty(), "the reset week is scored");
    let at = w.resets.last().unwrap().0;
    for x in of {
        assert!(x.off as f64 >= at, "nothing is scored before the reset: {} h vs {at:.1} h", x.off);
        assert!((x.st.d - x.st.u - w.given_back).abs() < 1.5 || x.st.u == 0.0, "the meter restarted: U {} D {}", x.st.u, x.st.d);
        assert!((x.actual - (w.organic - w.given_back)).abs() < 1e-6);
    }
}

#[test]
fn scoped_meter_room_is_capped_by_its_parent() {
    // 94 % on the weekly meter, 45 % on the Fable one: the Fable meter's 53 points are not
    // spendable, since every Fable point also counts against the weekly meter.
    let tz = crate::tz::Tz::new("Europe/Paris").0;
    let now = ANCHOR - 86_400 - 6 * 3600;
    let all = Forecast { method: "analog".into(), p10: 94.0, p50: 98.0, p90: 100.0, p_hit: 0.06, waste_pts_p50: 2.0, ..Default::default() };
    let fable = Forecast { method: "analog".into(), p10: 45.0, p50: 47.0, p90: 48.0, waste_pts_p50: 53.0, ..Default::default() };
    let pace = Pace { target_pct: 97.0, throttle: Some(10.0), days_remaining: 1.2, ..Default::default() };
    let mk = |key, primary, u, fc, room_cap| crate::advice::MeterAdv {
        key,
        label: key,
        observed: true,
        weekly: true,
        primary,
        u,
        target: 97.0,
        end: ANCHOR,
        forecast: fc,
        pace: &pace,
        days: &[],
        reset: None,
        room_cap,
    };
    let a = crate::advice::advise(
        &[mk("weekly_all", true, 94.0, &all, None), mk("weekly_fable", false, 45.0, &fable, Some(2.0))],
        &ModesOutput::default(),
        &tz,
        now,
        4,
    );
    assert_ne!(a.code, "under_use", "{a:?}");
    assert_eq!(a.meter, "weekly_all");
    // with a parent that has room, the scoped meter still raises it, capped
    let roomy = Forecast { waste_pts_p50: 30.0, ..all.clone() };
    let b = crate::advice::advise(
        &[mk("weekly_all", true, 60.0, &roomy, None), mk("weekly_fable", false, 45.0, &fable, Some(30.0))],
        &ModesOutput::default(),
        &tz,
        now,
        4,
    );
    assert_eq!(b.code, "under_use");
    assert!(b.title.contains("30"), "{}", b.title);
}

#[test]
fn elasticity_moves_the_forecast_both_ways_and_defaults_to_neutral() {
    // a week that runs hot after four days
    let (input, _) = synth(SynthConfig { seed: 11, weeks: 12, mean_weekly: 60.0, current_h: 100.0, ..Default::default() });
    let mut hot = input.clone();
    let start = hot.meters[0].resets_at.unwrap() - WEEK;
    for s in hot.meters[0].samples.iter_mut().filter(|s| s.ts >= start) {
        s.pct = (s.pct * 1.8).min(95.0).round();
    }
    let p50 = |eta: Option<f64>| {
        let mut i = hot.clone();
        i.config.tuned = eta.map(|eta| Hyper { eta, ..Hyper::default() });
        run(&i).meters[0].forecast.p50
    };
    let (neg, zero, pos) = (p50(Some(-0.6)), p50(Some(0.0)), p50(Some(0.6)));
    assert!(pos > zero + 0.5 && zero > neg + 0.5, "eta -0.6 / 0 / +0.6: {neg} / {zero} / {pos}");
    assert_eq!(p50(None), zero, "the default is neutral");
    assert_eq!(Hyper::default().eta, 0.0);
    // with eta = 0, kappa has no effect at all
    let mut k = hot.clone();
    k.config.tuned = Some(Hyper { kappa: 5.0, ..Hyper::default() });
    assert_eq!(run(&k).meters[0].forecast.p50, zero);
}

#[test]
fn a_window_with_an_off_cycle_reset_weighs_half() {
    use crate::forecast::{self, Cand, HourW, State};
    let (input, _) = synth(SynthConfig { seed: 7, weeks: 8, cap: false, mean_weekly: 60.0, off_cycle_reset: Some((5, 80.0)), ..Default::default() });
    let p = crate::engine::prepare(&input);
    let wins = &p.meters[0].wins;
    let odd = wins.iter().find(|w| w.extra_resets > 0).expect("the week with the reset");
    let mut plain = odd.clone();
    plain.extra_resets = 0;
    let st = State {
        x_h: 30.0,
        x_obs: 30.0,
        w_h: 168.0,
        u: 10.0,
        d: 10.0,
        pts_now: vec![0.3; 30],
        daily_now: vec![8.0],
        ef: 30.0 / 168.0,
        p_busy: 0.5,
        two: false,
        cal_away: false,
        hw: HourW::default(),
        budget_a: 0.0,
        away_loss: 0.5,
    };
    let cands = [Cand { w: odd, age: 2.0 }, Cand { w: &plain, age: 2.0 }];
    let (w, _) = forecast::weights(&forecast::fixed(&cands, &st, false), &Hyper::default());
    assert!((w[0] / w[1] - 0.5).abs() < 1e-9, "weights {w:?}");
}

#[test]
fn hour_weights_follow_the_calendar_spans() {
    use crate::engine::hour_weights;
    let tz = crate::tz::Tz::new("Europe/Paris").0;
    let ws = ANCHOR - WEEK; // Thursday 21:00 in Paris
    let cfg = EngineConfig::default();
    assert!(hour_weights(&[], ws, 168, &tz, &cfg).neutral());
    let cal = vec![
        // Saturday intense (04:00 to 04:00), and Saturday 14:00-18:30 away: away wins where both apply
        day_span(14, "intense"),
        CalendarSpan { start_ts: ws + 40 * 3600, end_ts: ws + 44 * 3600 + 1800, regime: "away".into() },
        // spans that are no day mode change nothing
        CalendarSpan { start_ts: ws, end_ts: ws + 20 * 3600, regime: "busy".into() },
    ];
    let hw = hour_weights(&cal, ws, 168, &tz, &cfg);
    assert!(!hw.neutral());
    assert_eq!(hw.at(0), 1.0);
    // Saturday 04:00 local is 31 hours after the window start
    assert_eq!(hw.at(30), 1.0);
    assert_eq!(hw.at(31), 2.0);
    assert!(!hw.lifted(31) && !hw.lifted(34), "not before 08:00");
    assert!(hw.lifted(35) && hw.lifted(39), "08:00 to midnight");
    assert_eq!(hw.at(40), 0.05);
    assert!((hw.at(44) - (0.5 * 0.05 + 0.5 * 2.0)).abs() < 1e-12, "half an hour away, half intense: {}", hw.at(44));
    assert!(!hw.lifted(40));
    assert_eq!(hw.at(54), 2.0);
    assert!(!hw.lifted(52) && !hw.lifted(54), "after midnight the lift stops");
    assert_eq!(hw.at(55), 1.0);
    // weighted time
    assert!((hw.between(30.0, 33.0) - 5.0).abs() < 1e-12);
    assert!((hw.advance(30.0, 3.0, 168.0).unwrap() - 32.0).abs() < 1e-12);
    assert_eq!(hw.advance(160.0, 20.0, 168.0), None);
    // factors out of range fall back to something sane
    let odd = EngineConfig { intense_factor: f64::NAN, away_factor: 7.0, ..EngineConfig::default() };
    let hw = hour_weights(&cal, ws, 168, &tz, &odd);
    assert_eq!(hw.at(31), 2.0);
    assert_eq!(hw.at(40), 1.0);
}

#[test]
fn points_are_singular_below_two() {
    assert_eq!(crate::fmt_fr::points(1.0), "1 point");
    assert_eq!(crate::fmt_fr::points(1.5), "1,5 point");
    assert_eq!(crate::fmt_fr::points(2.0), "2 points");
    assert_eq!(crate::fmt_fr::points(12.4), "12 points");
}

/// Interleaved stale readings (an idle Claude session re-sending an old cached value) and one
/// reading from another account must not be read as resets: each would re-count the week as new
/// demand (the real history had a week "at 1 412 %").
#[test]
fn stale_and_foreign_readings_are_not_resets() {
    let (input, _) = synth(SynthConfig { seed: 41, weeks: 8, current_h: 90.0, ..Default::default() });
    let base = run(&input);
    let mut noisy = input.clone();
    let w = noisy.meters[0].window_s;
    let samples = noisy.meters[0].samples.clone();
    let mut extra = Vec::new();
    for s in &samples {
        // the mod always reports the window end; the synthetic history may not
        let end = s.resets_at.unwrap_or(ANCHOR - (ANCHOR - s.ts).div_euclid(w) * w);
        if s.pct >= 30.0 && s.ts % 2 == 0 {
            // a session stuck 25 points lower, same window end, a few minutes later
            extra.push(MeterSample { ts: s.ts + 300, pct: (s.pct - 25.0).max(0.0), resets_at: Some(end), source: "mod".into() });
        }
        if s.pct >= 40.0 && s.ts % 7 == 0 {
            // another account: different slot, lower value
            extra.push(MeterSample { ts: s.ts + 120, pct: s.pct - 20.0, resets_at: Some(end - w / 3), source: "mod".into() });
        }
    }
    assert!(extra.len() > 20, "the test must inject stale readings ({})", extra.len());
    noisy.meters[0].samples.extend(extra);
    let out = run(&noisy);
    for (a, b) in base.windows.iter().zip(out.windows.iter()) {
        assert!((a.final_pct - b.final_pct).abs() <= 3.0, "window {}: {} became {}", a.start, a.final_pct, b.final_pct);
        assert_eq!(a.extra_resets, b.extra_resets, "window {}", a.start);
    }
}

/// A higher effort never looks cheaper than a lower one of the same family, and a meter at risk
/// never gets a costlier mode than the current one recommended.
#[test]
fn modes_are_monotone_and_never_upsell_under_risk() {
    let (input, _) = synth(SynthConfig { seed: 42, weeks: 8, mean_weekly: 130.0, current_h: 70.0, ..Default::default() });
    let out = run(&input);
    let rate = |mode: &str| out.modes.rows.iter().find(|r| r.mode == mode).and_then(|r| r.rates.first()).map(|r| r.pts_per_h);
    for fam in ["fable", "opus", "sonnet", "haiku"] {
        let mut prev: Option<f64> = None;
        for e in ["low", "medium", "high", "xhigh", "max"] {
            if let Some(r) = rate(&format!("{fam}:{e}")) {
                if let Some(p) = prev {
                    assert!(r + 1e-9 >= p, "{fam}:{e} costs {r} < {p}");
                }
                prev = Some(r);
            }
        }
    }
    let f = &out.meters[0].forecast;
    if f.p_hit >= 0.2 {
        if let (Some(rec), Some(cur)) = (&out.modes.recommended, &out.modes.current) {
            let (rr, rc) = (rate(rec).unwrap_or(0.0), rate(cur).unwrap_or(f64::INFINITY));
            assert!(rr <= rc + 1e-9, "recommended {rec} ({rr}) costs more than current {cur} ({rc})");
        }
    }
}

// ------------------------------------------------------------------------------------------
// limit resets used off the weekly slot ("Reset for free" in Claude's usage settings)
// ------------------------------------------------------------------------------------------

/// A synthetic history whose current window is replaced by hand-made readings of the mod
/// (`(seconds since the window start, percent)`), each carrying the unchanged window end.
fn current_week(seed: u64, current_h: f64, pts: &[(i64, f64)]) -> EngineInput {
    let (mut input, _) = synth(SynthConfig { seed, weeks: 8, current_h, ..Default::default() });
    let start = ANCHOR - WEEK;
    input.meters[0].samples.retain(|s| s.ts < start);
    input.hours.retain(|h| h.hour_ts < start);
    input.mode_hours.retain(|h| h.hour_ts < start);
    for &(dt, pct) in pts {
        input.meters[0].samples.push(MeterSample { ts: start + dt, pct, resets_at: Some(ANCHOR), source: "mod".into() });
    }
    input
}

/// Readings every 15 minutes from `(t0, v0)` to `(t1, v1)`, rounded to whole points.
fn ramp(t0: i64, v0: f64, t1: i64, v1: f64) -> Vec<(i64, f64)> {
    let mut out = Vec::new();
    let mut t = t0;
    while t <= t1 {
        out.push((t, (v0 + (v1 - v0) * (t - t0) as f64 / (t1 - t0).max(1) as f64).round()));
        t += 900;
    }
    out
}

/// The user presses "Reset for free" on Sunday: the weekly slot does not move (same
/// `resets_at`), the meter restarts from zero. The readings after it are the truth, not stale
/// values of an idle session: the meter, the budget and the week's demand follow.
#[test]
fn a_limit_reset_used_mid_week_is_followed() {
    let h = 3600;
    let mut pts = ramp(900, 0.0, 70 * h, 74.0);
    pts.extend(ramp(70 * h + 600, 0.0, 80 * h - 60, 6.0));
    let input = current_week(12, 80.0, &pts);
    let out = run(&input);
    let m = &out.meters[0];
    assert!(m.used_pct <= 7.0, "the meter after the reset is the reading, not the old 74: {}", m.used_pct);
    assert_eq!(out.windows[0].extra_resets, 1);
    assert_eq!(m.resets.len(), 1, "{:?}", m.resets);
    let r = &m.resets[0];
    assert_eq!(r.kind, "limit_reset");
    assert!((r.from_pct - 74.0).abs() <= 1.5 && r.to_pct <= 1.0, "{r:?}");
    assert!((r.ts - (ANCHOR - WEEK + 70 * h)).abs() <= 1800, "reset placed at {}", r.ts);
    assert!((m.demand_so_far - 80.0).abs() <= 2.5, "the week's demand keeps what was used before: {}", m.demand_so_far);
    assert!(m.pace.today_budget_pts > 5.0, "a fresh allowance leaves a budget: {}", m.pace.today_budget_pts);
    assert!(m.pace.ideal_now_pct < 40.0, "the ideal pace restarts at the reset: {}", m.pace.ideal_now_pct);
}

/// Five days after that reset: the days before it are judged on nothing (the reset gave everything
/// back), the reset day had two allowances, the following ones share the new one, and the meter at
/// the end of each day is the meter, not the week's demand.
#[test]
fn past_day_budgets_follow_a_reset_used() {
    let h = 3600;
    let mut pts = ramp(900, 0.0, 70 * h, 100.0);
    pts.extend(ramp(70 * h + 600, 0.0, 150 * h - 60, 40.0));
    let out = run(&current_week(12, 150.0, &pts));
    check(&current_week(12, 150.0, &pts), &out);
    let m = &out.meters[0];
    let reset = m.resets[0].ts;
    let past: Vec<&DayPlan> = m.days.iter().filter(|d| d.when == "past").collect();
    let k = past.iter().position(|d| d.reset_used).expect("the day of the reset");
    assert_eq!(m.days.iter().filter(|d| d.reset_used).count(), 1);
    assert!(past[k].start <= reset && reset < past[k].end);
    assert!(past[..k].iter().all(|d| d.status == "ok"), "{:?}", past[..k].iter().map(|d| &d.status).collect::<Vec<_>>());
    let before = 100.0 - past[k - 1].end_pct_expected;
    assert!(past[k].budget_pts >= before - 1.0, "what was left before the reset was free to use: {:?}", past[k]);
    assert!(past[k].end_pct_expected < 30.0, "the meter restarted that day: {}", past[k].end_pct_expected);
    let last = past.last().unwrap();
    assert!((last.end_pct_expected - 40.0).abs() < 12.0, "the meter, not the 140 points of the week: {}", last.end_pct_expected);
    // each morning's budget starts from the meter of that morning
    for w in past[k..].windows(2) {
        assert!((w[1].end_pct_budget - w[0].end_pct_expected - w[1].budget_pts).abs() < 0.1, "{w:?}");
        assert!(w[1].end_pct_budget <= m.pace.target_pct + 0.1);
    }
}

/// A scoped reset (Fable) gives back only the share spent on those models: the all-models
/// meter falls from 80 to 30 and goes on from there. The 30 points that remain were consumed
/// before the reset: they are not new usage.
#[test]
fn a_partial_limit_reset_keeps_the_remainder_out_of_the_new_usage() {
    let h = 3600;
    let mut pts = ramp(900, 0.0, 70 * h, 80.0);
    pts.extend(ramp(70 * h + 900, 30.0, 80 * h - 60, 33.0));
    let input = current_week(13, 80.0, &pts);
    let out = run(&input);
    let m = &out.meters[0];
    assert!((m.used_pct - 33.0).abs() <= 1.0, "meter {}", m.used_pct);
    assert_eq!(m.resets.len(), 1, "{:?}", m.resets);
    assert_eq!(m.resets[0].kind, "scoped_reset");
    assert!((m.resets[0].to_pct - 30.0).abs() <= 1.0 && (m.resets[0].given_back_pts - 50.0).abs() <= 1.5, "{:?}", m.resets[0]);
    assert!((m.demand_so_far - 83.0).abs() <= 2.5, "80 before + 3 after, not 113: {}", m.demand_so_far);
    assert!(m.burn.pts_last_24h < 45.0, "the remainder is not a burst: {}", m.burn.pts_last_24h);
}

/// One lower reading with nothing after it proves nothing yet (a wrong or late reading looks
/// the same): the reset is taken once a second reading agrees.
#[test]
fn a_single_lower_reading_waits_for_a_second_one() {
    let h = 3600;
    let mut pts = ramp(900, 0.0, 70 * h, 74.0);
    pts.push((70 * h + 600, 0.0));
    let alone = run(&current_week(14, 70.5, &pts));
    assert!((alone.meters[0].used_pct - 74.0).abs() <= 1.0, "not yet: {}", alone.meters[0].used_pct);
    assert!(alone.meters[0].resets.is_empty());
    pts.push((70 * h + 1500, 1.0));
    let two = run(&current_week(14, 70.5, &pts));
    assert!(two.meters[0].used_pct <= 2.0, "confirmed: {}", two.meters[0].used_pct);
    assert_eq!(two.meters[0].resets.len(), 1);
}

/// The value an idle session re-sends from its cache (source `mod_idle`) only confirms the
/// level the fresh sources show: lower, it is a late reading; higher after a real reset, it is
/// the meter of before. Neither moves the meter nor counts as a reset.
#[test]
fn idle_readings_never_move_the_meter() {
    let h = 3600;
    let mut pts = ramp(900, 0.0, 70 * h, 74.0);
    pts.extend(ramp(70 * h + 600, 0.0, 80 * h - 60, 6.0));
    let mut input = current_week(15, 80.0, &pts);
    let start = ANCHOR - WEEK;
    let clean = run(&input);
    // before the reset: an idle session stuck at 20; after it: one stuck at the old 74
    let mut t = start + 30 * h + 420;
    while t < input.now {
        let pct = if t < start + 70 * h { 20.0 } else { 74.0 };
        input.meters[0].samples.push(MeterSample { ts: t, pct, resets_at: Some(ANCHOR), source: "mod_idle".into() });
        t += 600;
    }
    let out = run(&input);
    assert_eq!(out.windows[0].extra_resets, 1);
    assert!((out.meters[0].used_pct - clean.meters[0].used_pct).abs() <= 1.0, "{} vs {}", out.meters[0].used_pct, clean.meters[0].used_pct);
    assert!((out.meters[0].demand_so_far - clean.meters[0].demand_so_far).abs() <= 2.0, "{} vs {}", out.meters[0].demand_so_far, clean.meters[0].demand_so_far);
}

/// With the scoped meter in view, a fall of the all-models meter across a sampling gap is read
/// for what it is: only the Fable share was given back.
#[test]
fn the_scoped_meter_tells_a_scoped_reset_from_a_full_one() {
    let h = 3600;
    // all-models: 80 at hour 70, machine off for 6 hours, 34 at hour 76
    let mut pts = ramp(900, 0.0, 70 * h, 80.0);
    pts.extend(ramp(76 * h, 34.0, 80 * h - 60, 36.0));
    let mut input = current_week(16, 80.0, &pts);
    let start = ANCHOR - WEEK;
    // Fable (half of the allowance): 96 before, back to 0 after
    let mut fable: Vec<(i64, f64)> = ramp(900, 0.0, 70 * h, 96.0);
    fable.extend(ramp(76 * h, 0.0, 80 * h - 60, 2.0));
    input.meters.retain(|m| m.key == "weekly_all");
    input.meters.push(MeterInput {
        key: "weekly_scoped:fable".into(),
        label: "Hebdo · Fable".into(),
        families: vec!["fable".into()],
        window_s: WEEK,
        resets_at: Some(ANCHOR),
        parent: Some("weekly_all".into()),
        allowance_share: Some(0.5),
        samples: fable.iter().map(|&(dt, pct)| MeterSample { ts: start + dt, pct, resets_at: Some(ANCHOR), source: "mod".into() }).collect(),
    });
    let out = run(&input);
    let m = &out.meters[0];
    assert_eq!(m.resets.len(), 1, "{:?}", m.resets);
    assert_eq!(m.resets[0].kind, "scoped_reset");
    assert!((m.resets[0].to_pct - 32.0).abs() <= 1.5, "80 - 0.5 x 96 = 32 remained: {:?}", m.resets[0]);
    assert!((m.demand_so_far - 84.0).abs() <= 3.0, "80 before + about 4 after: {}", m.demand_so_far);
    let f = out.meters.iter().find(|x| x.key == "weekly_scoped:fable").unwrap();
    assert!(f.used_pct <= 3.0 && f.resets.len() == 1, "Fable restarted: {} {:?}", f.used_pct, f.resets);
}

/// What the reset left is not what the first reading after it shows: at 100, a reset, then 4
/// points spent before the next poll. That is still a full reset, and the 4 points are new usage.
#[test]
fn a_full_reset_stays_full_when_usage_resumes_at_once() {
    let h = 3600;
    let mut pts = ramp(900, 0.0, 70 * h, 100.0);
    pts.extend(ramp(70 * h + 900, 4.0, 80 * h - 60, 8.0));
    let out = run(&current_week(17, 80.0, &pts));
    let m = &out.meters[0];
    assert_eq!(m.resets.len(), 1, "{:?}", m.resets);
    let r = &m.resets[0];
    assert_eq!(r.kind, "limit_reset", "{r:?}");
    assert!(r.to_pct <= 0.01 && r.given_back_pts >= 99.0, "{r:?}");
    assert!((m.demand_so_far - 108.0).abs() <= 1.5, "100 before + 8 after: {}", m.demand_so_far);
}

/// The history Claude Desktop keeps is read from the account itself, never from the cache of an
/// idle session: a fall back to about zero there is a reset at the first reading. A partial fall,
/// or a return to the old level, still is not.
#[test]
fn a_desktop_reading_back_at_zero_is_a_reset_at_once() {
    let h = 3600;
    let at = |last: &[(i64, f64)]| {
        let mut input = current_week(18, 70.5, &ramp(900, 0.0, 70 * h, 100.0));
        for &(dt, pct) in last {
            input.meters[0].samples.push(MeterSample { ts: ANCHOR - WEEK + dt, pct, resets_at: None, source: "desktop_history".into() });
        }
        run(&input)
    };
    let out = at(&[(70 * h + 600, 1.0)]);
    let m = &out.meters[0];
    assert!(m.used_pct <= 2.0, "followed at the first reading: {}", m.used_pct);
    assert_eq!(m.resets.len(), 1);
    assert_eq!(m.resets[0].kind, "limit_reset");
    let partial = at(&[(70 * h + 600, 60.0)]);
    assert!(partial.meters[0].resets.is_empty(), "a partial fall waits: {:?}", partial.meters[0].resets);
    let back = at(&[(70 * h + 300, 1.0), (70 * h + 600, 100.0)]);
    assert!(back.meters[0].resets.is_empty(), "the meter came back: {:?}", back.meters[0].resets);
}

/// Changing plan also restarts the meter. Near a change the user made, the fall is named after it.
#[test]
fn a_fall_near_a_plan_change_is_not_a_limit_reset() {
    let h = 3600;
    let mut pts = ramp(900, 0.0, 70 * h, 100.0);
    pts.extend(ramp(70 * h + 900, 0.0, 80 * h - 60, 6.0));
    let mut input = current_week(19, 80.0, &pts);
    input.plan_changes = vec![ANCHOR - WEEK + 72 * h];
    let r = run(&input).meters[0].resets.clone();
    assert_eq!((r.len(), r[0].kind.as_str()), (1, "plan_change"), "{r:?}");
    input.plan_changes = vec![ANCHOR - WEEK + 20 * h];
    assert_eq!(run(&input).meters[0].resets[0].kind, "limit_reset", "a change two days earlier explains nothing");
}

// ------------------------------------------------------------------------------------------
// limit resets held by the user (grants)
// ------------------------------------------------------------------------------------------

fn grant(id: i64, kind: &str, expires_at: Option<i64>) -> ResetGrant {
    ResetGrant { id, kind: kind.into(), expires_at, planned_at: None }
}

/// The current window climbing to `pct` at `now` (mod readings every 15 minutes).
fn week_at(seed: u64, current_h: f64, pct: f64) -> EngineInput {
    let end = (current_h * 3600.0) as i64 - 60;
    current_week(seed, current_h, &ramp(900, 0.0, end - (end - 900) % 900, pct))
}

#[test]
fn no_grant_no_reset_advice() {
    let out = run(&week_at(21, 80.0, 40.0));
    assert!(out.resets.grants.is_empty());
    assert_eq!(out.resets.headline, "");
}

/// At 100 % with a weekly reset in hand, the first thing to do is to use it.
#[test]
fn a_weekly_grant_is_used_at_the_limit() {
    let mut input = week_at(22, 80.0, 100.0);
    let bare = run(&input);
    assert_eq!(bare.advice.code, "limit_reached");
    input.grants = vec![grant(1, "weekly", None)];
    let out = run(&input);
    let g = &out.resets.grants[0];
    assert_eq!((g.action.as_str(), g.label.as_str()), ("now", "Reset hebdomadaire"));
    assert_eq!(g.summary, "à utiliser maintenant");
    assert!(g.gives_back.iter().any(|v| v.meter == "weekly_all" && v.pct == 100.0), "{:?}", g.gives_back);
    assert_eq!(out.advice.code, "limit_reached");
    assert!(out.advice.actions[0].starts_with("Reset hebdomadaire en réserve : à utiliser maintenant"), "{:?}", out.advice.actions);
    assert_eq!(out.resets.headline, "Reset hebdomadaire à utiliser maintenant");
    // three hours before the weekly slot it is kept for the next week
    let mut late = week_at(22, 166.0, 100.0);
    late.grants = vec![grant(1, "weekly", None)];
    let out = run(&late);
    assert_eq!(out.resets.grants[0].action, "hold");
    assert_eq!(out.resets.grants[0].summary, "à garder pour la semaine suivante");
    assert!(!out.advice.actions.iter().any(|a| a.contains("en réserve")), "{:?}", out.advice.actions);
}

/// A reset that expires before the weekly slot is used before it expires, at the latest; one
/// that expires within hours is used now; an expired one is not listed.
#[test]
fn an_expiring_grant_gets_a_deadline() {
    let mut input = week_at(23, 80.0, 45.0);
    let now = input.now;
    input.grants = vec![grant(1, "weekly", Some(now + 2 * 86_400)), grant(2, "weekly", Some(now - 60)), grant(3, "weekly", Some(now + 30 * 86_400))];
    let out = run(&input);
    let ids: Vec<i64> = out.resets.grants.iter().map(|g| g.id).collect();
    assert_eq!(ids, vec![1, 3], "soonest deadline first, the expired one left out");
    let g = &out.resets.grants[0];
    assert_eq!(g.action, "soon");
    assert_eq!(g.use_by, Some(now + 2 * 86_400));
    assert!(g.summary.starts_with("à utiliser avant "), "{}", g.summary);
    assert!(g.advice.contains("il te rendrait"), "{}", g.advice);
    assert_eq!(out.resets.grants[1].action, "hold");
    assert!(out.advice.actions[0].starts_with("Reset hebdomadaire en réserve : à utiliser avant "), "{:?}", out.advice.actions);
    // last call
    input.grants = vec![grant(1, "weekly", Some(now + 2 * 3600))];
    let out = run(&input);
    assert_eq!(out.resets.grants[0].action, "now");
    assert!(out.resets.grants[0].advice.contains("Sinon il est perdu"), "{}", out.resets.grants[0].advice);
    // nothing on the meter: using it would give nothing back
    let mut empty = week_at(23, 20.0, 2.0);
    empty.grants = vec![grant(1, "weekly", Some(empty.now + 2 * 3600))];
    assert_eq!(run(&empty).resets.grants[0].action, "hold");
}

/// A limit that is coming is not a wall when a reset covers it: the advice says so.
#[test]
fn a_grant_softens_a_coming_limit() {
    let (input, _) = synth(SynthConfig { seed: 11, weeks: 12, mean_weekly: 85.0, current_h: 100.0, ..Default::default() });
    let mut hot = input.clone();
    let start = hot.meters[0].resets_at.unwrap() - WEEK;
    for s in hot.meters[0].samples.iter_mut().filter(|s| s.ts >= start) {
        s.pct = (s.pct * 1.8).min(99.0).round();
    }
    let bare = run(&hot);
    assert!(["will_hit", "may_hit"].contains(&bare.advice.code.as_str()), "{}", bare.advice.code);
    hot.grants = vec![grant(7, "weekly", None)];
    let out = run(&hot);
    assert_eq!(out.advice.code, bare.advice.code);
    assert_ne!(out.advice.tone, "danger");
    assert!(out.advice.actions[0].starts_with("Reset hebdomadaire en réserve : à garder pour quand tu atteins 100"), "{:?}", out.advice.actions);
    assert_eq!(out.resets.grants[0].action, "hold");
    assert!(out.resets.grants[0].advice.contains("Avec lui"), "{}", out.resets.grants[0].advice);
    assert!(out.advice.actions.len() <= 3);
}

/// A Fable reset gives back the Fable meter and its share of the week.
#[test]
fn a_scoped_grant_says_what_it_gives_back() {
    let mut input = week_at(24, 80.0, 67.0);
    let start = ANCHOR - WEEK;
    let fable = |pct: f64| MeterInput {
        key: "weekly_scoped:fable".into(),
        label: "Hebdo · Fable".into(),
        families: vec!["fable".into()],
        window_s: WEEK,
        resets_at: Some(ANCHOR),
        parent: Some("weekly_all".into()),
        allowance_share: Some(0.5),
        samples: ramp(900, 0.0, 80 * 3600 - 960, pct).iter().map(|&(dt, p)| MeterSample { ts: start + dt, pct: p, resets_at: Some(ANCHOR), source: "mod".into() }).collect(),
    };
    input.meters.retain(|m| m.key == "weekly_all");
    input.meters.push(fable(70.0));
    input.grants = vec![grant(1, "scoped:fable", None)];
    let out = run(&input);
    let g = &out.resets.grants[0];
    assert_eq!(g.label, "Reset Fable");
    let back = |k: &str| g.gives_back.iter().find(|v| v.meter == k).map(|v| v.pct);
    assert_eq!(back("weekly_scoped:fable"), Some(70.0));
    assert_eq!(back("weekly_all"), Some(35.0));
    assert_eq!(g.action, "hold");
    assert!(g.summary.starts_with("à garder pour quand Fable atteint 100"), "{}", g.summary);
    // Fable at its limit: now
    input.meters.pop();
    input.meters.push(fable(100.0));
    let out = run(&input);
    let g = &out.resets.grants[0];
    assert_eq!(g.action, "now");
    assert!(g.advice.starts_with("Fable est à 100") && g.advice.contains("rend 50 points à la semaine"), "{}", g.advice);
    // without a reading of the Fable meter its worth is unknown
    input.meters.pop();
    let out = run(&input);
    assert!(out.resets.grants[0].gives_back.is_empty());
    assert_eq!(out.resets.grants[0].summary, "compteur non mesuré");
}

/// Every checkpoint of the backtest on a real input dump, one line each:
/// `CLD_REAL=input.json cargo test -p cld-engine diag_backtest_points -- --ignored --nocapture`.
#[test]
#[ignore = "diagnostic: CLD_REAL=<engine input json>"]
fn diag_backtest_points() {
    let Ok(path) = std::env::var("CLD_REAL") else { return };
    let input: EngineInput = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let p = crate::engine::prepare(&input);
    let pi = p.primary.unwrap();
    let m = &p.meters[pi];
    let hy = crate::engine::sanitize(input.config.tuned.clone().unwrap_or_default());
    let pts = crate::backtest::points(&m.wins, &p.rfit, &input.calendar, m.w_s, p.hw, 1, &|ws| {
        crate::engine::hour_weights(&input.calendar, ws, m.n_h, &p.tz, &input.config)
    });
    eprintln!("hyper {hy:?}");
    // the same forecasts against the meter itself (what the user sees, never above 100)
    let (mut n, mut mae, mut cover) = (0.0f64, 0.0, 0.0);
    for (pt, pr) in pts.iter().zip(crate::backtest::predict(&pts, &hy)) {
        let w = &m.wins[pt.k];
        let l = crate::tz::civil(w.start);
        let end = (w.demand - w.given_back).clamp(0.0, 100.0);
        n += 1.0;
        mae += (pr.1.min(100.0) - end).abs();
        cover += f64::from(u8::from(pr.0 <= end + 1e-9 && pr.2.max(pr.0) >= end - 1e-9));
        eprintln!(
            "win {:02}-{:02} off {:>3}h known {:>5.1} budget_a {:.2} away_loss {:.2} | p10 {:>5.1} p50 {:>5.1} p90 {:>5.1} | actual {:>5.1} meter {:>5.1} err {:>+6.1} | lin {:>6.1} typ {:>5.1} | C {:?} R {:?}",
            l.month, l.mday, pt.off, pt.st.d, pt.st.budget_a, pt.st.away_loss, pr.0, pr.1, pr.2, pt.actual, end, pr.1 - pt.actual, pt.lin, pt.typ,
            pt.fx.c.iter().map(|x| x.round()).collect::<Vec<_>>(),
            pt.fx.r.iter().map(|x| x.at(1.0).round()).collect::<Vec<_>>()
        );
    }
    eprintln!("meter: {n} forecasts, mean error {:.2}, 80 % band {:.2}", mae / n, cover / n);
}

/// A meter that went unread for three weeks (the Fable meter while the mod could not see it):
/// its first new reading was consumed since the last weekly slot, not since the last reading.
#[test]
fn a_reading_after_weeks_of_silence_belongs_to_the_current_window() {
    let mut input = week_at(31, 80.0, 60.0);
    let start = ANCHOR - WEEK;
    let old_end = ANCHOR - 3 * WEEK;
    let mut samples: Vec<MeterSample> = (0..8)
        .map(|i| MeterSample { ts: old_end - 5 * 86_400 + i * 3600, pct: 40.0 + 6.0 * i as f64, resets_at: Some(old_end), source: "mod".into() })
        .collect();
    for (dt, pct) in [(79 * 3600, 70.0), (79 * 3600 + 900, 70.0), (79 * 3600 + 1800, 71.0)] {
        samples.push(MeterSample { ts: start + dt, pct, resets_at: Some(ANCHOR), source: "mod".into() });
    }
    input.meters.retain(|m| m.key == "weekly_all");
    input.meters.push(MeterInput {
        key: "weekly_scoped:fable".into(),
        label: "Hebdo · Fable".into(),
        families: vec!["fable".into()],
        window_s: WEEK,
        resets_at: Some(ANCHOR),
        parent: Some("weekly_all".into()),
        allowance_share: Some(0.5),
        samples,
    });
    let out = run(&input);
    let f = out.meters.iter().find(|m| m.key == "weekly_scoped:fable").unwrap();
    assert_eq!(f.window_start, start);
    assert_eq!(f.last_reset_ts, start);
    assert!((f.used_pct - 71.0).abs() < 0.01, "{}", f.used_pct);
    assert!((f.demand_so_far - 71.0).abs() <= 1.0, "all of it was used this week: {}", f.demand_so_far);
    assert!(f.resets.is_empty(), "{:?}", f.resets);
}

// ------------------------------------------------------------------------------------------
// a limit reset planned on a day of the week
// ------------------------------------------------------------------------------------------

/// The same week with a weekly reset planned at the start of its `k`-th day (0 = the first).
fn planned_on(input: &EngineInput, k: usize, expires_at: Option<i64>) -> (EngineInput, i64) {
    let day = run(input).meters[0].days[k].start;
    let mut with = input.clone();
    with.grants = vec![ResetGrant { id: 1, kind: "weekly".into(), expires_at, planned_at: Some(day) }];
    (with, day)
}

/// Planning a weekly reset on a day reshapes the plan like a day mode does: everything up to
/// 100 can be spent before it, a fresh allowance up to the target after it.
#[test]
fn a_planned_weekly_reset_reshapes_the_budgets() {
    let input = week_at(41, 26.0, 20.0);
    let plain = run(&input);
    let (with, day) = planned_on(&input, 3, None);
    let out = run(&with);
    let (m, m0) = (&out.meters[0], &plain.meters[0]);
    let u = m.used_pct_est;
    let k = m.days.iter().position(|d| d.planned_reset).expect("the planned day is flagged");
    assert_eq!(m.days[k].start, day);
    assert!(m0.days.iter().all(|d| !d.planned_reset));
    let today = m.days.iter().find(|d| d.when == "today").unwrap();
    let before: f64 = (today.budget_pts - m.pace.today_spent_pts) + m.days[..k].iter().filter(|d| d.when == "future").map(|d| d.budget_pts).sum::<f64>();
    let after: f64 = m.days[k..].iter().map(|d| d.budget_pts).sum();
    assert!((before - (100.0 - u)).abs() < 0.2, "before the reset: {before} vs {}", 100.0 - u);
    assert!((after - m.pace.target_pct).abs() < 0.2, "after it: {after} vs {}", m.pace.target_pct);
    assert!((m.days[k - 1].end_pct_budget - 100.0).abs() < 0.2, "100 on the eve: {}", m.days[k - 1].end_pct_budget);
    assert!(m.days[k].end_pct_budget < 60.0, "the meter restarts: {}", m.days[k].end_pct_budget);
    assert!((m.days.last().unwrap().end_pct_budget - m.pace.target_pct).abs() < 0.2);
    assert!(m.pace.max_pts_per_day > m0.pace.max_pts_per_day + 5.0, "{} vs {}", m.pace.max_pts_per_day, m0.pace.max_pts_per_day);
    assert!(m.pace.today_budget_pts >= m0.pace.today_budget_pts - 0.01);
    // the ideal curve climbs to 100 before the reset, restarts from zero, ends on the target
    let ideal = &m.series.ideal;
    let at = |ts: i64| ideal.iter().rev().find(|p| p[0] <= ts as f64).map(|p| p[1]).unwrap();
    assert!(at(day) >= 99.0 && at(day + 3600) < 30.0, "{} then {}", at(day), at(day + 3600));
    assert!((ideal.last().unwrap()[1] - m.pace.target_pct).abs() < 0.1);
    // the prognosis of that day, and the advice that carries it
    let g = &out.resets.grants[0];
    assert_eq!((g.action.as_str(), g.planned_at), ("planned", Some(day)));
    let p = g.plan.as_ref().expect("a prognosis");
    assert_eq!(p.at, day);
    assert!((p.gain_pts - m.days[k].reset_gain_pts).abs() < 0.01, "{} vs {}", p.gain_pts, m.days[k].reset_gain_pts);
    assert!((p.gain_pts - (p.meter_then_pct + p.usable_after_pts - 100.0).clamp(0.0, 100.0)).abs() < 0.02);
    assert!((p.lost_pts - (100.0 - p.gain_pts)).abs() < 0.02);
    assert!(g.summary.starts_with("prévu "), "{}", g.summary);
    assert!(out.advice.actions[0].starts_with("Reset hebdomadaire prévu "), "{:?}", out.advice.actions);
    assert!(out.resets.headline.starts_with("Reset hebdomadaire prévu "), "{}", out.resets.headline);
}

/// On the last day there is no time left to use what the reset gives back: the prognosis says
/// what is lost and names a better day.
#[test]
fn a_reset_planned_too_late_names_a_better_day() {
    let input = week_at(42, 26.0, 20.0);
    let n = run(&input).meters[0].days.len();
    let (with, day) = planned_on(&input, n - 1, None);
    let out = run(&with);
    let g = &out.resets.grants[0];
    let p = g.plan.as_ref().unwrap();
    assert_eq!(p.verdict, "poor");
    assert!(p.usable_after_pts < 40.0, "little time after it: {}", p.usable_after_pts);
    let best = p.best_at.expect("a better day");
    assert!(best < day && p.best_gain_pts >= p.gain_pts + 10.0, "{best} {} vs {}", p.best_gain_pts, p.gain_pts);
    assert!(g.advice.contains("Meilleur jour"), "{}", g.advice);
    assert!(g.summary.contains("serait mieux") || g.summary.contains("presque sans effet"), "{}", g.summary);
    // the best day itself is a good plan
    let k = out.meters[0].days.iter().position(|d| d.start.max(with.now) == best).unwrap();
    let (good, _) = planned_on(&input, k, None);
    assert_eq!(run(&good).resets.grants[0].plan.as_ref().unwrap().verdict, "good");
}

/// Planned today: the reset is for now, so today's budget is what is left plus today's share of
/// the fresh allowance. Planned after its expiry: the plan is refused with the reason.
#[test]
fn a_reset_planned_today_or_after_its_expiry() {
    let input = week_at(43, 50.0, 55.0);
    let plain = run(&input);
    let k = plain.meters[0].days.iter().position(|d| d.when == "today").unwrap();
    let (with, _) = planned_on(&input, k, None);
    let out = run(&with);
    let (m, m0) = (&out.meters[0], &plain.meters[0]);
    assert!(m.days[k].planned_reset);
    assert!(m.pace.today_budget_pts >= 100.0 - m.used_pct_est - 0.1, "{}", m.pace.today_budget_pts);
    assert!(m.pace.today_budget_pts > m0.pace.today_budget_pts + 20.0);
    assert!(out.resets.grants[0].summary.starts_with("prévu aujourd'hui"), "{}", out.resets.grants[0].summary);
    // a plan after the expiry
    let (late, day) = planned_on(&input, k + 2, Some(input.now + 86_400));
    let out = run(&late);
    let g = &out.resets.grants[0];
    assert!(day > input.now + 86_400);
    assert_eq!(g.plan.as_ref().unwrap().verdict, "expired");
    assert_eq!(g.action, "soon");
    assert!(g.advice.contains("avance-le"), "{}", g.advice);
    assert!(out.meters[0].days.iter().all(|d| !d.planned_reset), "an expired reset does not reshape the plan");
}

#[test]
fn english_no_data_advice_and_warnings() {
    crate::lang::set_for_thread(Some(crate::lang::Lang::En));
    let out = run(&bare(ANCHOR - 3 * 86_400));
    crate::lang::set_for_thread(None);
    assert_eq!(out.advice.code, "no_data");
    assert_eq!(out.advice.title, "No quota reading yet");
    assert!(out.advice.body.starts_with("No quota reading has been received"));
    assert_eq!(out.warnings, vec!["No quota meter provided".to_string()]);
}

#[test]
fn english_advice_on_synthetic_history_has_no_french() {
    crate::lang::set_for_thread(Some(crate::lang::Lang::En));
    let (input, _) = generate(&SynthConfig::default());
    let out = run(&input);
    crate::lang::set_for_thread(None);
    let all = format!("{} {} {} {}", out.advice.title, out.advice.body, out.advice.actions.join(" "), out.plan.body);
    for fr in [" à ", " du ", " ton ", "Tu ", "Passe", "Garde", "Reset hebd"] {
        assert!(!all.contains(fr), "French fragment {fr:?} in {all}");
    }
}
