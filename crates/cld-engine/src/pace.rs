//! Ideal pace and daily budget (spec section 7).

use crate::forecast::{Cand, HourW};
use crate::types::Pace;
use crate::util::*;

pub(crate) struct PaceIn<'a> {
    pub cands: &'a [Cand<'a>],
    pub weights: &'a [f64],
    pub n_h: usize,
    pub x_h: f64,
    pub target: f64,
    pub u: f64,
    pub p50: f64,
    /// Hours from the window start to the next day rollover (capped at the window end).
    pub day_end_h: f64,
    pub today_spent: f64,
    /// Whether any session-hour history exists at all.
    pub has_sessions: bool,
    /// Long-history shape L_j of the window's hours (local usage by hour of week), if any.
    pub long: Option<Vec<f64>>,
    /// Day modes of the window (hour weights).
    pub hw: &'a HourW,
    /// Hours from the window start to the start of today (the day rollover, or the last reset
    /// when it is later), and the meter value at that moment.
    pub day_start_h: f64,
    pub u_day_start: f64,
}

pub(crate) struct PaceOut {
    pub pace: Pace,
    /// Cumulative share A0(j), j = 0..=n_h.
    pub a0: Vec<f64>,
    /// The same cumulative share from the neutral rhythm (no day-mode weights): the initial plan
    /// of the past days, which marking a day from today on must not move.
    pub a0n: Vec<f64>,
}

fn cumulative(a: &[f64]) -> Vec<f64> {
    let n_h = a.len();
    let tot: f64 = a.iter().sum();
    let mut a0 = Vec::with_capacity(n_h + 1);
    let mut acc = 0.0;
    a0.push(0.0);
    for v in a {
        acc += v / tot;
        a0.push(acc.min(1.0));
    }
    a0[n_h] = 1.0;
    a0
}

pub(crate) fn at(a0: &[f64], x: f64) -> f64 {
    if a0.len() < 2 {
        return 0.0;
    }
    let n = a0.len() - 1;
    if x <= 0.0 {
        return 0.0;
    }
    let j = x.floor() as usize;
    if j >= n {
        return a0[n];
    }
    a0[j] + (x - j as f64) * (a0[j + 1] - a0[j])
}

pub(crate) fn pace(p: &PaceIn) -> PaceOut {
    let n_h = p.n_h.max(1);
    let mut a = vec![0.0; n_h];
    let mut shp = vec![0.0; n_h];
    for (c, w) in p.cands.iter().zip(p.weights) {
        for j in 0..n_h {
            a[j] += w * c.w.pts_a.get(j).copied().unwrap_or(0.0);
            shp[j] += w * c.w.sh.get(j).copied().unwrap_or(0.0);
        }
    }
    // Blend with the long-history shape: a = w P + (1 - w) L, w = n_obs / (n_obs + 6).
    let n_obs: f64 = p.cands.iter().map(|c| c.w.observed_frac).sum();
    let tot_p: f64 = a.iter().sum();
    let l = p.long.as_ref().filter(|l| l.len() >= n_h && l.iter().take(n_h).sum::<f64>() > 1e-12);
    if let Some(l) = l {
        let tot_l: f64 = l.iter().take(n_h).sum();
        let w = if tot_p.is_finite() && tot_p > 1e-9 { n_obs / (n_obs + 6.0) } else { 0.0 };
        a = (0..n_h).map(|j| w * sdiv(a[j], tot_p) + (1.0 - w) * l[j] / tot_l).collect();
    }
    let tot: f64 = a.iter().sum();
    if tot.is_nan() || tot <= 1e-9 {
        a = vec![1.0; n_h];
    }
    let a0n = cumulative(&a);
    // Day modes (7.1): an intense hour between 08:00 and 24:00 counts for at least a mean hour,
    // then every hour is weighted by the user's intent.
    if !p.hw.neutral() {
        let mean = a.iter().sum::<f64>() / n_h as f64;
        let plain = a.clone();
        for (j, v) in a.iter_mut().enumerate() {
            *v = p.hw.eff(j, *v, mean);
        }
        let tot: f64 = a.iter().sum();
        if tot.is_nan() || tot <= 1e-12 {
            // every hour weighted to nothing: keep the habitual rhythm
            a = plain;
        }
    }
    let a0 = cumulative(&a);
    let t = p.target;
    let a0x = at(&a0, p.x_h);
    let ideal_now = t * a0x;
    let delta = p.u - ideal_now;
    let thr = f64::max(3.0, 0.05 * t);
    let status = if delta > thr {
        "ahead"
    } else if delta < -thr {
        "behind"
    } else {
        "on_track"
    };
    let left = (t - p.u).max(0.0);
    let budget = if 1.0 - a0x > 1e-6 {
        left * ((at(&a0, p.day_end_h) - a0x) / (1.0 - a0x)).clamp(0.0, 1.0)
    } else {
        left
    };
    // The same budget as it stood at the start of today, from the meter value at that moment.
    let a0d = at(&a0, p.day_start_h.min(p.x_h));
    let left0 = (t - p.u_day_start).max(0.0);
    let planned = if 1.0 - a0d > 1e-6 {
        left0 * ((at(&a0, p.day_end_h) - a0d) / (1.0 - a0d)).clamp(0.0, 1.0)
    } else {
        left0
    };
    let throttle = if p.p50 - p.u >= 0.5 { Some(clampf((t - p.u) / (p.p50 - p.u), 0.0, 10.0)) } else { None };
    let j0 = p.x_h.max(0.0).floor() as usize;
    let frac = p.x_h - j0 as f64;
    let mut exp_sh = 0.0;
    for (j, v) in shp.iter().enumerate() {
        if j > j0 {
            exp_sh += v;
        } else if j == j0 {
            exp_sh += (1.0 - frac) * v;
        }
    }
    let needed = if p.has_sessions { Some(left / exp_sh.max(0.5)) } else { None };
    PaceOut {
        pace: Pace {
            target_pct: r2(t),
            ideal_now_pct: r2(ideal_now),
            delta_pts: r2(delta),
            status: status.into(),
            today_budget_pts: r2(budget),
            today_spent_pts: r2(p.today_spent),
            today_planned_pts: r2(planned),
            throttle: throttle.map(r3),
            needed_pts_per_session_h: needed.map(r3),
            expected_session_h_remaining: r2(exp_sh),
            ..Default::default()
        },
        a0,
        a0n,
    }
}
