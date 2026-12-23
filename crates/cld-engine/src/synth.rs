//! Synthetic data generator (spec section 12): weekly activity profiles in local time, two
//! regimes, log-normal weekly intensity, a known points-per-USD rate per family, integer meter
//! samples every 15 minutes with nightly and random multi-hour gaps, a share of non-local
//! consumption, optional off-cycle resets and last-minute fill-ups.

use crate::rng::Rng;
use crate::tz::Tz;
use crate::types::*;

pub const WEEK: i64 = 604_800;
/// 2026-11-19T20:00:00Z, a Thursday 20:00 UTC reset like the real account.
pub const ANCHOR: i64 = 1_795_118_400;

#[derive(Clone, Debug)]
pub struct SynthConfig {
    pub seed: u64,
    /// Complete weeks of history before the current one.
    pub weeks: usize,
    /// Hours elapsed in the current week at `now`.
    pub current_h: f64,
    /// End of the current window.
    pub anchor: i64,
    pub tz: String,
    /// Mean organic weekly demand (points).
    pub mean_weekly: f64,
    pub intensity_sigma: f64,
    /// Log-normal noise of each hour around the profile.
    pub hour_sigma: f64,
    /// Probability that a profile hour is actually used (bursty, idle hours in between).
    pub active_prob: f64,
    /// Alternate busy (even index) and free weeks; otherwise one mixed profile.
    pub regimes: bool,
    /// Force the regime of the current week.
    pub current_busy: Option<bool>,
    /// (family, points per USD, share of local hours).
    pub families: Vec<(String, f64, f64)>,
    /// Hours a family and effort persist before a new draw.
    pub family_block_h: usize,
    /// Every local hour mixes all families in fixed proportions (per-family rates unidentifiable).
    pub collinear: bool,
    /// Probability that an hour's consumption is non-local (no transcript).
    pub non_local_share: f64,
    pub gaps: bool,
    /// (week index from the oldest, hours into the week) of an off-cycle reset.
    pub off_cycle_reset: Option<(usize, f64)>,
    /// Probability that a complete week ends with a fill-up to 96..100.
    pub fill_up_prob: f64,
    /// The meter stops at 100 (demand beyond is blocked).
    pub cap: bool,
    pub with_hours: bool,
    pub with_modes: bool,
    pub sample_step_s: i64,
    /// One decimal instead of integer percentages.
    pub decimals: bool,
}

impl Default for SynthConfig {
    fn default() -> Self {
        SynthConfig {
            seed: 1,
            weeks: 12,
            current_h: 72.0,
            anchor: ANCHOR,
            tz: "Europe/Paris".into(),
            mean_weekly: 70.0,
            intensity_sigma: 0.3,
            hour_sigma: 0.8,
            active_prob: 0.55,
            regimes: true,
            current_busy: None,
            families: vec![("fable".into(), 0.10, 0.5), ("opus".into(), 0.10, 0.4), ("sonnet".into(), 0.10, 0.1)],
            family_block_h: 4,
            collinear: false,
            non_local_share: 0.3,
            gaps: true,
            off_cycle_reset: None,
            fill_up_prob: 0.0,
            cap: true,
            with_hours: true,
            with_modes: true,
            sample_step_s: 900,
            decimals: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SynthTruth {
    pub week_start: Vec<i64>,
    pub busy: Vec<bool>,
    /// Organic points consumed per week (after the cap).
    pub organic: Vec<f64>,
    /// Organic points plus fill-ups.
    pub demand: Vec<f64>,
    pub local_pts: Vec<f64>,
}

/// Activity weight of a local (weekday, hour) for a regime (None = mixed).
pub fn profile(busy: Option<bool>, wd: u8, hour: u8) -> f64 {
    let weekday = wd < 5;
    let b = if weekday {
        match hour {
            8..=16 => 0.08,
            17 | 18 => 0.6,
            19..=22 => 1.6,
            23 | 0 | 1 => 0.4,
            _ => 0.02,
        }
    } else {
        match hour {
            10..=22 => 1.5,
            23 | 0 => 0.5,
            _ => 0.03,
        }
    };
    let f = match hour {
        9..=18 => 1.4,
        19..=22 => 1.2,
        23 | 0 => 0.5,
        _ => 0.03,
    };
    match busy {
        Some(true) => b,
        Some(false) => f,
        None => 0.5 * (b + f),
    }
}

struct Hr {
    ts: i64,
    m0: f64,
    pts: f64,
    local: f64,
    fam: usize,
    effort: &'static str,
}

const EFFORTS: [(&str, f64, f64); 4] = [("medium", 1.0, 0.3), ("high", 1.6, 0.3), ("xhigh", 2.3, 0.2), ("max", 3.2, 0.2)];

fn pick_weighted(rng: &mut Rng, w: &[f64]) -> usize {
    let tot: f64 = w.iter().sum();
    let mut u = rng.f64() * tot;
    for (i, x) in w.iter().enumerate() {
        if u < *x {
            return i;
        }
        u -= x;
    }
    w.len().saturating_sub(1)
}

pub fn generate(cfg: &SynthConfig) -> (EngineInput, SynthTruth) {
    let n_weeks = cfg.weeks + 1;
    let first = cfg.anchor - n_weeks as i64 * WEEK;
    let now = cfg.anchor - WEEK + (cfg.current_h * 3600.0).round() as i64;
    let tz = Tz::new(&cfg.tz).0;
    let mut rng = Rng::new(cfg.seed);
    let fam_w: Vec<f64> = cfg.families.iter().map(|f| f.2).collect();
    let mut hrs: Vec<Hr> = Vec::new();
    let mut truth = SynthTruth::default();
    for wi in 0..n_weeks {
        let ws = first + wi as i64 * WEEK;
        let busy = if cfg.regimes {
            Some(if wi == n_weeks - 1 { cfg.current_busy.unwrap_or(wi % 2 == 0) } else { wi % 2 == 0 })
        } else {
            None
        };
        let s = cfg.intensity_sigma;
        let intensity = cfg.mean_weekly * (s * rng.normal() - s * s / 2.0).exp();
        let hs = cfg.hour_sigma;
        let ap = cfg.active_prob.clamp(0.05, 1.0);
        let pw: Vec<f64> = (0..168)
            .map(|h| {
                let l = tz.local(ws + h * 3600 + 1800);
                let on = if rng.f64() < ap { 1.0 / ap } else { 0.0 };
                profile(busy, l.wd, l.hour) * on * (hs * rng.normal() - hs * hs / 2.0).exp()
            })
            .collect();
        let tot: f64 = pw.iter().sum::<f64>().max(1e-9);
        let reset_h = cfg.off_cycle_reset.filter(|r| r.0 == wi).map(|r| r.1.floor() as usize);
        let fill = rng.f64() < cfg.fill_up_prob && wi + 1 < n_weeks;
        let fill_target = rng.range(96.0, 100.0);
        let mut m: f64 = 0.0;
        let (mut org, mut dem, mut loc) = (0.0, 0.0, 0.0);
        let mut fam = 0usize;
        let mut effort = "medium";
        for (h, &pwh) in pw.iter().enumerate() {
            let nonlocal = rng.f64() < cfg.non_local_share;
            if h % cfg.family_block_h.max(1) == 0 {
                fam = pick_weighted(&mut rng, &fam_w);
                let ew: Vec<f64> = EFFORTS.iter().map(|e| e.2).collect();
                effort = EFFORTS[pick_weighted(&mut rng, &ew)].0;
            }
            let ts = ws + h as i64 * 3600;
            if ts >= now {
                break;
            }
            if reset_h == Some(h) {
                m = 0.0;
            }
            let mut p = intensity * pwh / tot;
            if cfg.cap {
                p = p.min((100.0 - m).max(0.0));
            }
            let mut f_add = 0.0;
            if fill && h >= 166 {
                let left = if h == 166 { 2.0 } else { 1.0 };
                f_add = ((fill_target - m - p) / left).max(0.0);
                if cfg.cap {
                    f_add = f_add.min((100.0 - m - p).max(0.0));
                }
            }
            let local = if nonlocal { 0.0 } else { p } + f_add;
            hrs.push(Hr { ts, m0: m, pts: p + f_add, local, fam: if f_add > 0.0 { 0 } else { fam }, effort });
            m += p + f_add;
            org += p;
            dem += p + f_add;
            loc += local;
        }
        truth.week_start.push(ws);
        truth.busy.push(busy.unwrap_or(false));
        truth.organic.push(org);
        truth.demand.push(dem);
        truth.local_pts.push(loc);
    }

    // gaps (UTC intervals)
    let mut gaps: Vec<(i64, i64)> = Vec::new();
    if cfg.gaps {
        // `day` walks UTC midnights; read as a local date, its local midnight is `day - offset`.
        let mut day = (first - 86_400).div_euclid(86_400) * 86_400;
        while day < now + 86_400 {
            let off = tz.offset(day);
            let midnight = day - off;
            if rng.f64() < 0.75 {
                let s = midnight + (23.5 * 3600.0 + rng.range(-1.5, 1.5) * 3600.0) as i64;
                let e = midnight + 86_400 + (8.0 * 3600.0 + rng.range(-1.0, 1.5) * 3600.0) as i64;
                gaps.push((s, e));
            }
            if rng.f64() < 0.25 {
                let s = midnight + (rng.range(9.0, 20.0) * 3600.0) as i64;
                gaps.push((s, s + (rng.range(2.0, 20.0) * 3600.0) as i64));
            }
            day += 86_400;
        }
    }
    let in_gap = |t: i64| gaps.iter().any(|g| t >= g.0 && t < g.1);

    // samples
    let mut samples = Vec::new();
    let mut t = first + 30;
    while t < now {
        let tj = t + (rng.f64() * 40.0) as i64;
        if tj < now && !in_gap(tj) {
            let i = ((tj - first) / 3600) as usize;
            if let Some(h) = hrs.get(i) {
                let v = h.m0 + h.pts * (tj - h.ts) as f64 / 3600.0;
                let v = if cfg.cap { v.min(100.0) } else { v };
                let v = if cfg.decimals { (v * 10.0).round() / 10.0 } else { v.round() };
                samples.push(MeterSample {
                    ts: tj,
                    pct: v,
                    resets_at: None,
                    source: if cfg.decimals { "mod".into() } else { "desktop_history".into() },
                });
            }
        }
        t += cfg.sample_step_s.max(60);
    }

    // local usage
    let mut hours = Vec::new();
    let mut mode_hours = Vec::new();
    let pi_sum: f64 = cfg.families.iter().map(|f| f.1 * f.2).sum();
    for h in &hrs {
        if h.local <= 0.0 {
            continue;
        }
        let costs: Vec<(usize, f64)> = if cfg.collinear {
            let c = h.local / pi_sum.max(1e-9);
            cfg.families.iter().enumerate().map(|(i, f)| (i, c * f.2)).collect()
        } else {
            vec![(h.fam, h.local / cfg.families[h.fam].1)]
        };
        if cfg.with_hours {
            for &(i, c) in &costs {
                hours.push(HourUsage {
                    hour_ts: h.ts,
                    family: cfg.families[i].0.clone(),
                    cost_usd: c,
                    input: (c * 2000.0) as u64,
                    output: (c * 20_000.0) as u64,
                    cache_write: (c * 50_000.0) as u64,
                    cache_read: (c * 400_000.0) as u64,
                    requests: (c * 4.0).ceil() as u32 + 1,
                    active_minutes: (15.0 + c * 2.0).min(60.0) as u16,
                    human_minutes: (10.0 + c).min(60.0) as u16,
                });
            }
        }
        if cfg.with_modes {
            let factor = EFFORTS.iter().find(|e| e.0 == h.effort).map(|e| e.1).unwrap_or(1.0);
            let rate = 1.2 * factor;
            mode_hours.push(ModeHour {
                hour_ts: h.ts,
                mode: format!("{}:{}", cfg.families[h.fam].0, h.effort),
                session_minutes: ((60.0 * h.local / rate).round() as u32).max(1),
                cost: costs.iter().map(|&(i, c)| FamilyCost { family: cfg.families[i].0.clone(), cost_usd: c }).collect(),
            });
        }
    }
    hours.sort_by(|a, b| a.hour_ts.cmp(&b.hour_ts).then(a.family.cmp(&b.family)));

    let input = EngineInput {
        now,
        tz: cfg.tz.clone(),
        meters: vec![MeterInput {
            key: "weekly_all".into(),
            label: trs!("Hebdo · tous modèles", "Weekly · all models").into(),
            families: Vec::new(),
            window_s: WEEK,
            resets_at: Some(cfg.anchor),
            parent: None,
            allowance_share: None,
            samples,
        }],
        hours,
        mode_hours,
        plans: default_plans(),
        current_plan: "ultra".into(),
        calendar: Vec::new(),
        grants: Vec::new(),
        plan_changes: Vec::new(),
        config: EngineConfig::default(),
    };
    (input, truth)
}

pub fn default_plans() -> Vec<PlanSpec> {
    vec![
        PlanSpec { id: "pro".into(), label: "Pro".into(), price_eur: 20.0, capacity: 1.0, selectable: true },
        PlanSpec { id: "max".into(), label: "Max".into(), price_eur: 100.0, capacity: 5.0, selectable: true },
        PlanSpec { id: "ultra".into(), label: "Ultra".into(), price_eur: 200.0, capacity: 10.0, selectable: true },
    ]
}
