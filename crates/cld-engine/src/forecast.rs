//! Weighted analog ensemble (spec section 6).
//!
//! `C_w` and `R_w` are taken on the *organic* curve of each analog (section 4.1: the deliberate
//! fill-up before the reset removed), so the forecast reads "at your usual rhythm", and the
//! backtest scores it against the organic demand of each week. The remaining demand of every
//! analog is weighted hour by hour by the user's day modes (6.10), after the analog itself was
//! read at its normal rhythm (`Win::pts_a`: the modes declared over it undone). The intensity multiplier is a
//! signed elasticity, damped before a full day and computed on winsorised hours (6.2);
//! `from_parent` is the method "parent" of 6.9.
//!
//! When the last meter sample is older than `now`, `U` only adds the local cost since
//! then, so each analog's points that local cost does not explain between that sample and the
//! same point of its week are moved from `C_w` to `R_w`. Without it every forecast made in a
//! sampling gap was biased low (synthetic backtest: bias -4.6 points at 6 h, -2.8 at 72 h).
//!
//! Everything that does not depend on the hyper-parameters is computed once per forecast origin
//! ([`fixed`]); `tune()` then evaluates its whole grid on those values.

use crate::curve::{cum_at, Win};
use crate::regime::Regime;
use crate::rng::Rng;
use crate::types::Hyper;
use crate::util::*;

pub(crate) struct Cand<'a> {
    pub w: &'a Win,
    /// Age in windows (1 = the previous window).
    pub age: f64,
}

/// Hour weights of a window from the user's day modes (section 6.10). Empty = every hour normal.
#[derive(Clone, Debug, Default)]
pub(crate) struct HourW {
    /// Weight of each window hour: 1 normal, `away_factor` inside an away span, `intense_factor`
    /// inside an intense span (prorated when a span covers part of the hour).
    pub w: Vec<f64>,
    /// Hours of an intense span between 08:00 and 24:00 local time: before weighting they count
    /// for at least a mean hour, so that an intense day is never empty.
    pub lift: Vec<bool>,
}

/// Share of an away hour's missing points that a budget-driven user does not make up elsewhere.
/// On the real history (several days declared away every week)
/// the share of the remaining headroom finally used only went from about 0.9 to about 0.75.
const AWAY_BUDGET_LOSS: f64 = 0.5;

impl HourW {
    pub fn neutral(&self) -> bool {
        self.w.iter().all(|x| *x == 1.0) && !self.lift.iter().any(|b| *b)
    }

    pub fn at(&self, j: usize) -> f64 {
        self.w.get(j).copied().unwrap_or(1.0)
    }

    pub fn lifted(&self, j: usize) -> bool {
        self.lift.get(j).copied().unwrap_or(false)
    }

    /// The user declared something about hour `j` (it is not a normal hour).
    pub fn declared(&self, j: usize) -> bool {
        self.at(j) != 1.0 || self.lifted(j)
    }

    /// More than half of the hours of window-day `d` (24-hour slices from the window start) are declared.
    pub fn day_declared(&self, d: usize) -> bool {
        (d * 24..d * 24 + 24).filter(|j| self.declared(*j)).count() > 12
    }

    /// Weighted points of hour `j` given its habitual points and the mean hourly points of the
    /// same series.
    pub fn eff(&self, j: usize, pts: f64, mean_h: f64) -> f64 {
        let v = if self.lifted(j) { pts.max(mean_h) } else { pts };
        v * self.at(j)
    }

    /// Weighted points of hour `j` in the budget term of the forecast (see [`fixed`]): a user
    /// who steers by the meter makes up on the other days for most of what an away day removes,
    /// so an away hour only loses `AWAY_BUDGET_LOSS` of its distance to a normal hour.
    pub fn eff_budget(&self, j: usize, pts: f64, mean_h: f64) -> f64 {
        let w = self.at(j);
        if w >= 1.0 {
            return self.eff(j, pts, mean_h);
        }
        pts * (1.0 - (1.0 - w) * AWAY_BUDGET_LOSS)
    }

    /// Weighted hours between the fractional hours `a` and `b` (`b - a` when every hour is normal).
    pub fn between(&self, a: f64, b: f64) -> f64 {
        if b <= a {
            return 0.0;
        }
        if self.neutral() {
            return b - a;
        }
        let mut s = 0.0;
        let mut j = a.max(0.0).floor() as usize;
        while (j as f64) < b {
            let lo = a.max(j as f64);
            let hi = b.min(j as f64 + 1.0);
            if hi > lo {
                s += self.at(j) * (hi - lo);
            }
            j += 1;
        }
        s
    }

    /// Fractional hour at which `need` weighted hours have elapsed since `a`; None when that is
    /// after `end`.
    pub fn advance(&self, a: f64, need: f64, end: f64) -> Option<f64> {
        if need <= 0.0 {
            return Some(a);
        }
        if self.neutral() {
            return Some(a + need).filter(|t| *t <= end);
        }
        let mut left = need;
        let mut j = a.max(0.0).floor() as usize;
        while (j as f64) < end {
            let lo = a.max(j as f64);
            let hi = end.min(j as f64 + 1.0);
            let w = self.at(j);
            let got = w * (hi - lo);
            if got >= left && w > 0.0 {
                return Some(lo + left / w);
            }
            left -= got;
            j += 1;
        }
        None
    }
}

#[derive(Clone, Debug)]
pub(crate) struct State {
    /// Elapsed hours since the window start (fractional).
    pub x_h: f64,
    /// Hours from the window start to the last meter sample (at most `x_h`; 0 when none).
    pub x_obs: f64,
    /// Window length in hours (fractional).
    pub w_h: f64,
    pub u: f64,
    pub d: f64,
    /// Points of each elapsed hour of the current window (the last one up to now).
    pub pts_now: Vec<f64>,
    /// Demand of each fully elapsed day of the window.
    pub daily_now: Vec<f64>,
    pub ef: f64,
    pub p_busy: f64,
    pub two: bool,
    pub cal_away: bool,
    /// Day modes of the window being forecast.
    pub hw: HourW,
    /// How much the user steers by the meter (0 = demand-driven, 1 = budget-driven), from
    /// [`budgeting`]: the weight of the budget term in each analog's remaining demand ([`blend`]).
    pub budget_a: f64,
}

/// Share of the user's behaviour that follows the meter rather than the work: a user who ends
/// almost every week between 85 and 100 % slows down when the meter is high and speeds up when
/// it is low, whatever the week looked like at the same point.
///
/// Measured on the candidates: the share of complete weeks whose peak reached 85 %, times 0.8
/// (some demand never adapts), with at least 3 weeks; 0.3 before that.
pub(crate) fn budgeting(c: &[Cand]) -> f64 {
    let full: Vec<&Cand> = c.iter().filter(|c| c.w.complete && c.w.has_samples).collect();
    if full.len() < 3 {
        return 0.3;
    }
    let near = full.iter().filter(|c| c.w.peak >= 85.0).count() as f64;
    clampf(0.8 * near / full.len() as f64, 0.0, 0.8)
}

/// Remaining demand of one analog, seen from the current window (6.2b).
///
/// A share `a` of the user follows the meter and the rest follows the work:
/// `(1 - a) * d + a * room * phi`. `d` is the analog's remaining demand weighted by the day modes
/// (what the work would ask for). The budget term spends the fraction `phi` of the headroom left
/// now (`room = 100 - U`) that the analog spent of the headroom it had at the same point
/// (`room_w = cap - C_w`): `phi = b / room_w`, at most 1, with `b` the analog's remaining demand
/// under the softened day weights of [`HourW::eff_budget`]. A week with a limit reset had more
/// than one allowance: its cap counts what the reset gave back.
///
/// Without day modes `b = d`, and the expression is the previous
/// `d * ((1 - a) + a * room / room_w)`. With them it no longer multiplies the headroom ratio by a
/// demand that the away days had already removed: on the real history that forecast 30 % a week
/// that ended at 88 %, a day after its start.
fn blend(d: f64, b: f64, a: f64, room: f64, room_w: f64) -> f64 {
    if a <= 0.0 {
        return d;
    }
    let phi = clampf(b / room_w.max(5.0), 0.0, 1.0);
    let v = (1.0 - a) * d + a * room.max(0.0) * phi;
    if v.is_finite() {
        v
    } else {
        d
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Mc {
    pub p10: f64,
    pub p50: f64,
    pub p90: f64,
    pub p_hit: f64,
    /// Hours from the window start.
    pub hit_p50: Option<f64>,
    pub hit_p10: Option<f64>,
    /// (hours from window start, p10, p50, p90), from now to the window end.
    pub fan: Vec<[f64; 4]>,
    /// Sorted final demand of every draw (analog method only).
    pub finals: Vec<f64>,
}

/// What one forecast origin knows about its analogs, whatever the hyper-parameters.
#[derive(Clone, Debug, Default)]
pub(crate) struct Fixed {
    age: Vec<f64>,
    /// ln(regime factor) + ln(quality).
    base: Vec<f64>,
    /// Squared distance of the daily demand so far (declared days left out).
    dist2: Vec<f64>,
    /// `C_w`: organic demand by the same point of the week, minus what the meter has not shown yet.
    pub c: Vec<f64>,
    /// `R_w`: remaining organic demand, weighted by the day modes.
    pub r: Vec<f64>,
    /// ln of the clipped intensity ratio `(D' + 1) / (C'_w + 1)`.
    lr: Vec<f64>,
    /// Weighted remaining demand by each hour boundary (index = hours from the window start);
    /// only filled for the live forecast.
    pub rem: Vec<Vec<f64>>,
}

/// Points of an analog between hours `a` and `b` that its local cost does not explain.
fn unexplained(w: &Win, a: f64, b: f64) -> f64 {
    if b <= a {
        return 0.0;
    }
    let n = w.pts_a.len();
    let mut s = 0.0;
    let mut j = a.max(0.0).floor() as usize;
    while j < n && (j as f64) < b {
        let lo = a.max(j as f64);
        let hi = b.min(j as f64 + 1.0);
        if hi > lo {
            s += (w.pts_a[j] - w.local.get(j).copied().unwrap_or(0.0)).max(0.0) * (hi - lo);
        }
        j += 1;
    }
    s
}

/// h_cap = max(2.0, 90th percentile of the positive hourly organic points of the candidates).
pub(crate) fn hour_cap(c: &[Cand]) -> f64 {
    let mut v: Vec<f64> = c.iter().flat_map(|c| c.w.pts_a.iter().copied().filter(|x| *x > 0.0)).collect();
    if v.is_empty() {
        return 2.0;
    }
    // linear-interpolated 90th percentile, by selection rather than a full sort
    quantile_sel(&mut v, 0.9).max(2.0)
}

/// Cumulative points at fractional hour `x_h` with every hour winsorised at `cap`; hours the
/// user declared (day modes) are left out.
fn capped_cum(pts: &[f64], x_h: f64, cap: f64, hw: &HourW) -> f64 {
    if x_h <= 0.0 {
        return 0.0;
    }
    let j0 = (x_h.floor() as usize).min(pts.len());
    let mut s: f64 = pts[..j0].iter().enumerate().filter(|(j, _)| !hw.declared(*j)).map(|(_, v)| v.min(cap)).sum();
    if j0 < pts.len() && !hw.declared(j0) {
        s += (x_h - j0 as f64) * pts[j0].min(cap);
    }
    s
}

/// The hyper-independent part of a forecast made at `st` from the candidates `c`. `curves` also
/// fills the hourly remaining-demand curves (fan and hit times of the live forecast).
pub(crate) fn fixed(c: &[Cand], st: &State, curves: bool) -> Fixed {
    let n = c.len();
    let mut fx = Fixed {
        age: Vec::with_capacity(n),
        base: Vec::with_capacity(n),
        dist2: Vec::with_capacity(n),
        c: Vec::with_capacity(n),
        r: Vec::with_capacity(n),
        lr: Vec::with_capacity(n),
        rem: Vec::new(),
    };
    if n == 0 {
        return fx;
    }
    let hw = &st.hw;
    let neutral = hw.neutral();
    let demands: Vec<f64> = c.iter().map(|c| c.w.organic_a).collect();
    let s = (median(&demands) / 7.0).max(2.0);
    // Days the user declared away or intense are not compared: the declaration explains them.
    let days: Vec<usize> = (0..st.daily_now.len()).filter(|d| !hw.day_declared(*d)).collect();
    // `C_w` minus what the meter has not shown yet: U only adds local cost after the last
    // sample, so the analog's unexplained points since then belong to the remainder.
    let x_obs = clampf(st.x_obs, 0.0, st.x_h);
    // Hot start (6.2): the intensity ratio is taken on hourly points winsorised at h_cap so that
    // one burst does not set the week's pace.
    let h_cap = hour_cap(c);
    let d_r = st
        .pts_now
        .iter()
        .enumerate()
        .filter(|(j, _)| !hw.declared(*j))
        .map(|(_, v)| v.max(0.0).min(h_cap))
        .sum::<f64>()
        .min(st.d.max(0.0));
    let j0 = st.x_h.max(0.0).floor() as usize;
    let frac = clampf(st.x_h - j0 as f64, 0.0, 1.0);
    for cand in c {
        let w = cand.w;
        let mut reg = if st.two {
            match w.regime {
                Regime::Busy => st.p_busy,
                Regime::Free => 1.0 - st.p_busy,
                _ => 1.0,
            }
        } else {
            1.0
        };
        if w.regime == Regime::Away {
            reg = if st.cal_away { 5.0 } else { 0.2 * reg };
        } else if st.cal_away {
            reg *= 0.05;
        }
        let dist2 = if days.is_empty() {
            0.0
        } else {
            let acc: f64 =
                days.iter().map(|&d| ((st.daily_now[d] - w.daily_a.get(d).copied().unwrap_or(0.0)) / s).powi(2)).sum();
            acc / days.len() as f64
        };
        let mut q = 0.4 + 0.6 * (w.observed_frac / 0.6).min(1.0);
        if w.extra_resets > 0 {
            // a reset in the middle of a week changes how the rest of it is used
            q *= 0.5;
        }
        fx.age.push(cand.age);
        fx.base.push(reg.max(0.0).ln() + q.ln());
        fx.dist2.push(dist2);

        let n_h = w.pts_a.len();
        let cx = cum_at(&w.cum_a, &w.pts_a, st.x_h);
        let cw = (cx - unexplained(w, x_obs, st.x_h)).max(0.0);
        // headroom now, and the headroom the analog had at the same point
        let (a, room) = (st.budget_a, 100.0 - st.u);
        let room_w = 100.0 + w.given_back.max(0.0) - cw;
        let r = if neutral {
            if curves {
                fx.rem.push(
                    (0..=n_h)
                        .map(|j| {
                            let d = (w.cum_a[j] - cw).max(0.0);
                            blend(d, d, a, room, room_w)
                        })
                        .collect(),
                );
            }
            let d = (w.organic_a - cw).max(0.0);
            blend(d, d, a, room, room_w)
        } else {
            let mean_h = sdiv(w.organic_a, n_h as f64);
            let mut rem = vec![0.0; n_h + 1];
            // demand weighted by the day modes, and the same under the softened budget weights
            let (mut acc, mut acc_b) = ((cx - cw).max(0.0), (cx - cw).max(0.0));
            for j in j0.min(n_h)..n_h {
                let part = if j == j0 { 1.0 - frac } else { 1.0 };
                acc += part * hw.eff(j, w.pts_a[j], mean_h);
                acc_b += part * hw.eff_budget(j, w.pts_a[j], mean_h);
                rem[j + 1] = blend(acc, acc_b, a, room, room_w);
            }
            if curves {
                fx.rem.push(rem);
            }
            blend(acc, acc_b, a, room, room_w)
        };
        fx.c.push(cw);
        fx.r.push(r);
        let c_r = (capped_cum(&w.pts_a, st.x_h, h_cap, hw) - (cx - cw)).max(0.0);
        fx.lr.push(clampf((d_r + 1.0) / (c_r + 1.0), 0.25, 4.0).ln());
    }
    fx
}

/// Normalised analog weights and their effective number.
pub(crate) fn weights(fx: &Fixed, hy: &Hyper) -> (Vec<f64>, f64) {
    let n = fx.age.len();
    if n == 0 {
        return (Vec::new(), 0.0);
    }
    let tau = hy.recency_tau.max(0.1);
    let sig = hy.sim_sigma.max(0.05);
    let lw: Vec<f64> = (0..n)
        .map(|k| {
            let l = -fx.age[k] / tau + fx.base[k] - fx.dist2[k] / (2.0 * sig * sig);
            if l.is_nan() {
                f64::NEG_INFINITY
            } else {
                l
            }
        })
        .collect();
    let mx = lw.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mut w: Vec<f64> = if mx.is_finite() { lw.iter().map(|l| (l - mx).exp()).collect() } else { vec![1.0; n] };
    let tot: f64 = w.iter().sum();
    if tot.is_nan() || tot <= 0.0 || tot.is_infinite() {
        w = vec![1.0; n];
    }
    let tot: f64 = w.iter().sum();
    for x in w.iter_mut() {
        *x /= tot;
    }
    let n_eff = sdiv(1.0, w.iter().map(|x| x * x).sum());
    (w, n_eff)
}

/// C_typ (6.2): weighted median of `C_w`.
fn c_typ(fx: &Fixed, w: &[f64]) -> f64 {
    let pairs: Vec<(f64, f64)> = fx.c.iter().copied().zip(w.iter().copied()).collect();
    wquantile(&pairs, 0.5).max(0.0)
}

/// lambda (6.2): credibility of the intensity so far; nothing is inferred before a full day.
fn lambda(c_typ: f64, st: &State, hy: &Hyper) -> f64 {
    c_typ / (c_typ + hy.kappa.max(0.01)) * clampf(st.x_h / 24.0, 0.0, 1.0)
}

/// mult_w (6.2) = exp(eta * lambda * ln(clipped intensity ratio)); 1 when `eta` is 0.
fn mults(fx: &Fixed, lam: f64, hy: &Hyper) -> Vec<f64> {
    fx.lr
        .iter()
        .map(|lr| {
            let m = (hy.eta * lam * lr).exp();
            if m.is_finite() {
                m
            } else {
                1.0
            }
        })
        .collect()
}

/// Spread of the residual log-normal noise (6.3).
fn sigma(st: &State, n_eff: f64, hy: &Hyper) -> f64 {
    let mut s = hy.noise_scale.max(0.0) * 0.35 * (1.0 - clampf(st.ef, 0.0, 1.0)).sqrt();
    if n_eff < 3.0 {
        s += 0.25;
    }
    s
}

fn cumulative(w: &[f64]) -> Vec<f64> {
    let mut cumw = Vec::with_capacity(w.len());
    let mut acc = 0.0;
    for x in w {
        acc += x;
        cumw.push(acc);
    }
    cumw
}

pub(crate) fn pick(cumw: &[f64], u: f64) -> usize {
    let tot = cumw.last().copied().unwrap_or(0.0);
    let target = u * tot;
    let i = cumw.partition_point(|x| *x <= target);
    i.min(cumw.len().saturating_sub(1))
}

/// What the backtest keeps per origin for one pair (`sim_sigma`, `recency_tau`): the weights,
/// the analog each draw picks, and the noise factors already computed (one list per spread).
pub(crate) struct Picks {
    n_eff: f64,
    c_typ: f64,
    idx: Vec<u32>,
    g: Vec<(u64, Vec<f64>)>,
}

pub(crate) fn picks(fx: &Fixed, hy: &Hyper, uz: &[(f64, f64)]) -> Picks {
    let (w, n_eff) = weights(fx, hy);
    let cumw = cumulative(&w);
    let idx = uz.iter().map(|&(u, _)| pick(&cumw, u) as u32).collect();
    Picks { c_typ: c_typ(fx, &w), n_eff, idx, g: Vec::new() }
}

/// Quantiles p10/p50/p90 of the final demand only (backtest and tuning). Same formulas as
/// [`analog`]; `pk` must come from [`picks`] with the same `sim_sigma` and `recency_tau`.
pub(crate) fn quick(fx: &Fixed, pk: &mut Picks, st: &State, hy: &Hyper, uz: &[(f64, f64)], buf: &mut Vec<f64>) -> (f64, f64, f64) {
    if fx.r.is_empty() {
        return (st.u, st.u, st.u);
    }
    let mr: Vec<f64> = mults(fx, lambda(pk.c_typ, st, hy), hy).iter().zip(&fx.r).map(|(m, r)| m * r).collect();
    let s = sigma(st, pk.n_eff, hy);
    let key = s.to_bits();
    let gi = match pk.g.iter().position(|(k, _)| *k == key) {
        Some(i) => i,
        None => {
            let mu = -s * s / 2.0;
            pk.g.push((key, uz.iter().map(|&(_, z)| (mu + s * z).exp()).collect()));
            pk.g.len() - 1
        }
    };
    let g = &pk.g[gi].1;
    buf.clear();
    buf.extend(g.iter().zip(&pk.idx).map(|(g, i)| st.u + g * mr[*i as usize]));
    (quantile_sel(buf, 0.1), quantile_sel(buf, 0.5), quantile_sel(buf, 0.9))
}

/// Full live forecast from at least two analogs (`fx` built with its curves).
pub(crate) fn analog(fx: &Fixed, w: &[f64], n_eff: f64, st: &State, hy: &Hyper, n: usize, rng: &mut Rng) -> Mc {
    let mult = mults(fx, lambda(c_typ(fx, w), st, hy), hy);
    let cumw = cumulative(w);
    let s = sigma(st, n_eff, hy);
    let mu = -s * s / 2.0;
    // (candidate, g * mult) for each draw
    let ds: Vec<(usize, f64)> = (0..n.max(1))
        .map(|_| {
            let (u, z) = (rng.f64(), rng.normal());
            let i = pick(&cumw, u);
            (i, (mu + s * z).exp() * mult[i])
        })
        .collect();
    let mut f: Vec<f64> = ds.iter().map(|(i, gm)| st.u + gm * fx.r[*i]).collect();
    let p_hit = if st.u >= 100.0 { 1.0 } else { f.iter().filter(|v| **v >= 100.0).count() as f64 / f.len() as f64 };
    sort_f(&mut f);
    let mut out = Mc {
        p10: quantile_sorted(&f, 0.1),
        p50: quantile_sorted(&f, 0.5),
        p90: quantile_sorted(&f, 0.9),
        p_hit,
        ..Default::default()
    };
    let n_h = fx.rem.first().map(|r| r.len().saturating_sub(1)).unwrap_or(0);
    let j0 = st.x_h.max(0.0).floor() as usize;
    let val = |k: usize, gm: f64, j: usize| st.u + gm * fx.rem[k][j.min(n_h)];
    // hit times
    if st.u >= 100.0 {
        out.hit_p50 = Some(st.x_h);
        out.hit_p10 = Some(st.x_h);
    } else {
        let mut hits: Vec<f64> = Vec::new();
        for &(k, gm) in &ds {
            if st.u + gm * fx.r[k] < 100.0 || j0 >= n_h {
                continue;
            }
            let (mut lo, mut hi) = (j0 + 1, n_h);
            while lo < hi {
                let mid = (lo + hi) / 2;
                if val(k, gm, mid) >= 100.0 {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            let j = lo;
            let (pt, pv) = if j == j0 + 1 { (st.x_h, st.u) } else { ((j - 1) as f64, val(k, gm, j - 1)) };
            let vj = val(k, gm, j);
            let t = if vj > pv { pt + (100.0 - pv) / (vj - pv) * (j as f64 - pt) } else { j as f64 };
            hits.push(clampf(t, st.x_h, st.w_h));
        }
        if !hits.is_empty() {
            sort_f(&mut hits);
            out.hit_p50 = Some(quantile_sorted(&hits, 0.5));
            out.hit_p10 = Some(quantile_sorted(&hits, 0.1));
        }
    }
    // fan
    out.fan.push([st.x_h, st.u, st.u, st.u]);
    let mut col: Vec<f64> = vec![0.0; ds.len()];
    for j in (j0 + 1)..=n_h {
        for (q, &(k, gm)) in ds.iter().enumerate() {
            col[q] = val(k, gm, j);
        }
        sort_f(&mut col);
        out.fan.push([j as f64, quantile_sorted(&col, 0.1), quantile_sorted(&col, 0.5), quantile_sorted(&col, 0.9)]);
    }
    if st.w_h > n_h as f64 + 1e-9 || out.fan.last().is_some_and(|l| l[0] < st.w_h - 1e-9) {
        // window not hour-aligned in length: close the fan at the exact end
        let last = *out.fan.last().unwrap_or(&[st.x_h, st.u, st.u, st.u]);
        out.fan.push([st.w_h, last[1].max(out.p10), last[2].max(out.p50), last[3].max(out.p90)]);
    }
    tidy_fan(&mut out.fan, st.u);
    out.finals = f;
    out
}

/// First time a fan column reaches 100, interpolated between fan points.
fn crossing(fan: &[[f64; 4]], col: usize) -> Option<f64> {
    for (i, r) in fan.iter().enumerate() {
        if r[col] >= 100.0 {
            if i == 0 {
                return Some(r[0]);
            }
            let q = fan[i - 1];
            let t = if r[col] > q[col] { q[0] + (100.0 - q[col]) / (r[col] - q[col]) * (r[0] - q[0]) } else { r[0] };
            return Some(clampf(t, q[0], r[0]));
        }
    }
    None
}

/// Forecast "parent" (6.9): a scoped meter without history of its own, projected from its
/// parent's forecast. `k = rho / allowance_share` turns parent points into scoped points.
pub(crate) fn from_parent(pm: &Mc, up: f64, us: f64, k: f64, x_h: f64, w_h: f64) -> Mc {
    let k = if k.is_finite() { k.max(0.0) } else { 0.0 };
    let proj = |f: f64| us + (f - up).max(0.0) * k;
    let mut out = Mc { p10: proj(pm.p10), p50: proj(pm.p50), p90: proj(pm.p90), ..Default::default() };
    out.p_hit = if us >= 100.0 {
        1.0
    } else if !pm.finals.is_empty() {
        pm.finals.iter().filter(|f| proj(**f) >= 100.0).count() as f64 / pm.finals.len() as f64
    } else {
        let rem = out.p50 - us;
        let k90 = if rem > 1e-9 { (out.p90 - us) / rem } else { 1.0 };
        lognormal_hit(us, rem, k90)
    };
    out.fan = pm.fan.iter().map(|r| [r[0], proj(r[1]), proj(r[2]), proj(r[3])]).collect();
    if out.fan.is_empty() {
        out.fan = vec![[x_h, us, us, us], [w_h, out.p10, out.p50, out.p90]];
    }
    tidy_fan(&mut out.fan, us);
    if us >= 100.0 {
        out.hit_p50 = Some(x_h);
        out.hit_p10 = Some(x_h);
    } else {
        out.hit_p50 = crossing(&out.fan, 2);
        out.hit_p10 = crossing(&out.fan, 3);
    }
    out
}

/// Enforce p10 <= p50 <= p90, values >= U and monotonicity in time.
pub(crate) fn tidy_fan(fan: &mut [[f64; 4]], u: f64) {
    let mut prev = [u, u, u];
    for row in fan.iter_mut() {
        let mut a = fin(row[1]).max(u);
        let mut b = fin(row[2]).max(a);
        let mut c = fin(row[3]).max(b);
        a = a.max(prev[0]);
        b = b.max(prev[1]).max(a);
        c = c.max(prev[2]).max(b);
        row[1] = a;
        row[2] = b;
        row[3] = c;
        prev = [a, b, c];
    }
}

/// P(U + rem * LogNormal >= 100) with the spread implied by the p90/p50 ratio `k`.
pub(crate) fn lognormal_hit(u: f64, rem: f64, k: f64) -> f64 {
    if u >= 100.0 {
        return 1.0;
    }
    if rem <= 0.0 {
        return 0.0;
    }
    let need = 100.0 - u;
    let sig = (k.max(1.0001)).ln() / 1.281_551_6;
    clampf(norm_cdf((rem.ln() - need.ln()) / sig), 0.0, 1.0)
}

/// Rule of three on the demand so far (spec 6.6). Elapsed and remaining time are counted in
/// weighted hours (6.10): an away day ahead adds almost nothing, an intense one counts double.
pub(crate) fn linear(st: &State) -> Mc {
    let hw = &st.hw;
    let d_days = (hw.between(0.0, st.x_h) / 24.0).max(0.25);
    let rem_days = (hw.between(st.x_h, st.w_h) / 24.0).max(0.0);
    let rate = (st.d / d_days).max(0.0);
    let rem = rate * rem_days;
    let k = 1.0 + 0.6 * (1.0 - clampf(st.ef, 0.0, 1.0)).sqrt();
    let mut m = Mc {
        p10: st.u + rem / k,
        p50: st.u + rem,
        p90: st.u + rem * k,
        p_hit: lognormal_hit(st.u, rem, k),
        ..Default::default()
    };
    if st.u >= 100.0 {
        m.hit_p50 = Some(st.x_h);
        m.hit_p10 = Some(st.x_h);
    } else if rate > 0.0 {
        m.hit_p50 = hw.advance(st.x_h, (100.0 - st.u) / rate * 24.0, st.w_h);
        m.hit_p10 = hw.advance(st.x_h, (100.0 - st.u) / (rate * k) * 24.0, st.w_h);
    }
    m.fan = linear_fan(st, m.p10, m.p50, m.p90);
    m
}

/// Hours from the window start at which a meter going from `u` to `p` over the weighted
/// remaining hours reaches 100.
pub(crate) fn linear_hit(st: &State, p: f64) -> Option<f64> {
    if st.u >= 100.0 {
        return Some(st.x_h);
    }
    if p < 100.0 || p <= st.u {
        return None;
    }
    let total = st.hw.between(st.x_h, st.w_h);
    st.hw.advance(st.x_h, total * (100.0 - st.u) / (p - st.u), st.w_h)
}

pub(crate) fn linear_fan(st: &State, p10: f64, p50: f64, p90: f64) -> Vec<[f64; 4]> {
    let mut fan = vec![[st.x_h, st.u, st.u, st.u]];
    let span = (st.w_h - st.x_h).max(1e-9);
    let total = st.hw.between(st.x_h, st.w_h);
    let mut j = st.x_h.max(0.0).floor() + 1.0;
    loop {
        let t = j.min(st.w_h);
        let a = if total > 1e-9 { clampf(st.hw.between(st.x_h, t) / total, 0.0, 1.0) } else { clampf((t - st.x_h) / span, 0.0, 1.0) };
        fan.push([t, st.u + (p10 - st.u) * a, st.u + (p50 - st.u) * a, st.u + (p90 - st.u) * a]);
        if t >= st.w_h - 1e-9 {
            break;
        }
        j += 1.0;
    }
    tidy_fan(&mut fan, st.u);
    fan
}
