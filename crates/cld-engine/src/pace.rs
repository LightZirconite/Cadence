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
    /// Hours from the window start to a weekly limit reset the user plans to use (the start of
    /// the planned day; before `x_h` when that day is today: the reset is then for now).
    pub reset_h: Option<f64>,
    /// Hours from the window start to the last limit reset used inside the window (0 = none):
    /// the meter restarted there, so the ideal pace restarts there too.
    pub base_h: f64,
}

/// The plan of the rest of the window: what can be spent between two instants.
///
/// Without a planned reset: what is left before the target, shared by the rhythm. With a weekly
/// limit reset planned at `reset_h`: everything up to 100 can be spent before it (the reset
/// gives it back, and what is not spent by then is lost), then a fresh allowance up to the
/// target is shared over what follows.
pub(crate) struct Budget<'a> {
    pub a0: &'a [f64],
    pub target: f64,
    pub reset_h: Option<f64>,
}

impl Budget<'_> {
    fn end(&self) -> f64 {
        (self.a0.len().max(1) - 1) as f64
    }

    /// Share of the rhythm of [from, end) that falls in [from, to); everything when no rhythm
    /// is left in between (what remains is then for now).
    fn share(&self, from: f64, to: f64, end: f64) -> f64 {
        let (a, b, e) = (at(self.a0, from), at(self.a0, to), at(self.a0, end));
        if e - a > 1e-6 {
            ((b - a) / (e - a)).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    /// The planned reset as seen from `from`: not before it, and inside the window.
    fn reset_from(&self, from: f64) -> Option<f64> {
        self.reset_h.map(|r| r.max(from)).filter(|r| *r < self.end())
    }

    /// Points that can be spent between `from` (meter at `u`) and `to`.
    pub fn spend(&self, from: f64, to: f64, u: f64) -> f64 {
        let n = self.end();
        let to = to.min(n);
        if to <= from {
            return 0.0;
        }
        match self.reset_from(from) {
            None => (self.target - u).max(0.0) * self.share(from, to, n),
            Some(r) => {
                let before = (100.0 - u).max(0.0) * if to >= r { 1.0 } else { self.share(from, to, r) };
                let after = if to > r { self.target * self.share(r, to, n) } else { 0.0 };
                before + after
            }
        }
    }

    /// Meter value at `to` when the plan is followed from `from` (meter at `u`).
    pub fn meter(&self, from: f64, to: f64, u: f64) -> f64 {
        let n = self.end();
        match self.reset_from(from).filter(|r| to > *r) {
            Some(r) => self.target * self.share(r, to.min(n), n),
            None => u + self.spend(from, to, u),
        }
    }
}

pub(crate) struct PaceOut {
    pub pace: Pace,
    /// Cumulative share A0(j), j = 0..=n_h.
    pub a0: Vec<f64>,
    /// The same cumulative share from the neutral rhythm (no day-mode weights): the initial plan
    /// of the past days, which marking a day from today on must not move.
    pub a0n: Vec<f64>,
    /// Ideal meter value at each hour boundary, j = 0..=n_h: it restarts from zero at the last
    /// limit reset used, and climbs to 100 before a planned one.
    pub ideal: Vec<f64>,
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
    let plan = Budget { a0: &a0, target: t, reset_h: p.reset_h };
    // Ideal pace: from the last reset used (the window start otherwise) to the target at the
    // end; with a reset planned ahead, to 100 at that moment, then from zero to the target.
    let base = clampf(p.base_h, 0.0, p.x_h.max(0.0));
    let ab = at(&a0, base);
    let ahead = plan.reset_from(p.x_h);
    let ideal_at = |h: f64| -> f64 {
        let ah = at(&a0, h);
        if h < base {
            return t * ah;
        }
        match ahead {
            Some(r) if h <= r => {
                let span = at(&a0, r) - ab;
                if span > 1e-6 {
                    100.0 * ((ah - ab) / span).clamp(0.0, 1.0)
                } else {
                    100.0
                }
            }
            Some(r) => t * plan.share(r, h, n_h as f64),
            None => {
                if 1.0 - ab > 1e-6 {
                    t * ((ah - ab) / (1.0 - ab)).clamp(0.0, 1.0)
                } else {
                    t
                }
            }
        }
    };
    let ideal_now = ideal_at(p.x_h);
    let delta = p.u - ideal_now;
    let thr = f64::max(3.0, 0.05 * t);
    let status = if delta > thr {
        "ahead"
    } else if delta < -thr {
        "behind"
    } else {
        "on_track"
    };
    // everything that can still be spent before the weekly slot, and today's part of it
    let left = plan.spend(p.x_h, n_h as f64, p.u);
    let budget = plan.spend(p.x_h, p.day_end_h, p.u);
    // The same budget as it stood at the start of today, from the meter value at that moment.
    let planned = plan.spend(p.day_start_h.min(p.x_h), p.day_end_h, p.u_day_start);
    let throttle = if p.p50 - p.u >= 0.5 { Some(clampf(left / (p.p50 - p.u), 0.0, 10.0)) } else { None };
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
        ideal: (0..=n_h).map(|j| ideal_at(j as f64)).collect(),
        a0,
        a0n,
    }
}
