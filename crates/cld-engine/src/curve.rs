//! Hourly points and grid windows (spec sections 2 and 4).
//!
//! Variants versus the spec, kept on purpose:
//! - Gaps longer than 3 days are spread like shorter gaps (their hours stay unobserved) instead
//!   of being left empty: the meter difference across the gap is known, and dropping it would
//!   bias the demand of a window that is still used as an analog. On the real history this is
//!   the 5-day head of the first week (meter already at 41 at the first sample).
//! - Inside observed blocks the non-local points are spread in proportion to each hour's own
//!   unexplained points (observed minus local estimate) rather than by the hour-of-week profile,
//!   since the observed hours carry their own information.
//! - Each complete window also gets an *organic* demand (section 4.1): its hourly points minus
//!   the fill-up excess of its last 6 hours. Everything that uses a past window as evidence of
//!   what the user needs works on organic points.

use crate::tz::Tz;
use crate::util::*;
use crate::windows::Timeline;

/// Dense hourly clock over the range the engine looks at.
pub(crate) struct Clock {
    /// Index of the first hour (`ts / 3600`).
    pub lo: i64,
    pub n: usize,
    pub now: i64,
    /// Seconds of each hour that are not in the future (3600 for past hours).
    pub span: Vec<f64>,
    /// Local hour of week (weekday * 24 + hour) at mid-hour.
    pub how: Vec<u16>,
    /// Local day number at mid-hour.
    pub lday: Vec<i64>,
}

impl Clock {
    pub fn new(lo: i64, n: usize, now: i64, tz: &Tz) -> Clock {
        let mut span = vec![0.0; n];
        let mut how = vec![0u16; n];
        let mut lday = vec![0i64; n];
        for i in 0..n {
            let t = (lo + i as i64) * HOUR;
            span[i] = (now - t).clamp(0, HOUR) as f64;
            let l = tz.local(t + 1800);
            how[i] = l.wd as u16 * 24 + l.hour as u16;
            lday[i] = l.day;
        }
        Clock { lo, n, now, span, how, lday }
    }

    pub fn idx(&self, t: i64) -> Option<usize> {
        let h = t.div_euclid(HOUR) - self.lo;
        if h >= 0 && (h as usize) < self.n {
            Some(h as usize)
        } else {
            None
        }
    }

    /// Calls `f(i, seconds)` for every hour overlapping [t0, t1), clipped to the range and to now.
    pub fn for_hours(&self, t0: i64, t1: i64, mut f: impl FnMut(usize, f64)) {
        let lo_ts = self.lo * HOUR;
        let hi_ts = (self.lo + self.n as i64) * HOUR;
        let a = t0.max(lo_ts);
        let b = t1.min(hi_ts).min(self.now);
        if b <= a {
            return;
        }
        let mut h = a.div_euclid(HOUR);
        while h * HOUR < b {
            let s = (h * HOUR).max(a);
            let e = ((h + 1) * HOUR).min(b);
            if e > s {
                f((h - self.lo) as usize, (e - s) as f64);
            }
            h += 1;
        }
    }

    /// Seconds of [t0, t1) that fall inside the range and before now.
    pub fn clipped(&self, t0: i64, t1: i64) -> f64 {
        let lo_ts = self.lo * HOUR;
        let hi_ts = (self.lo + self.n as i64) * HOUR;
        overlap(t0, t1, lo_ts, hi_ts.min(self.now)) as f64
    }
}

pub(crate) struct Gap {
    pub t0: i64,
    pub t1: i64,
    pub du: f64,
}

/// What the samples alone say, per hour.
pub(crate) struct Phase1 {
    /// Points from non-gap (interpolated) parts.
    pub pts_ng: Vec<f64>,
    /// Seconds covered by non-gap parts.
    pub cov_ng: Vec<f64>,
    /// Seconds covered by any interval (gap or not).
    pub cov_any: Vec<f64>,
    /// Highest meter value seen in non-gap parts of the hour.
    pub umax: Vec<f64>,
    pub gaps: Vec<Gap>,
    /// Points with no duration (a sample exactly at a reset), added to their hour.
    pub masses: Vec<(i64, f64)>,
}

pub(crate) fn phase1(tl: &Timeline, clock: &Clock) -> Phase1 {
    let n = clock.n;
    let mut p = Phase1 {
        pts_ng: vec![0.0; n],
        cov_ng: vec![0.0; n],
        cov_any: vec![0.0; n],
        umax: vec![0.0; n],
        gaps: Vec::new(),
        masses: Vec::new(),
    };
    for seg in &tl.segments {
        for iv in &seg.intervals {
            let du = (iv.v1 - iv.v0).max(0.0);
            if iv.t1 <= iv.t0 {
                if du > 0.0 {
                    p.masses.push((iv.t1, du));
                }
                continue;
            }
            let len = (iv.t1 - iv.t0) as f64;
            if iv.gap {
                let inside = clock.clipped(iv.t0, iv.t1);
                if inside <= 0.0 {
                    continue;
                }
                clock.for_hours(iv.t0, iv.t1, |i, ov| p.cov_any[i] += ov);
                p.gaps.push(Gap { t0: iv.t0, t1: iv.t1, du: du * inside / len });
            } else {
                let vmax = iv.v1.max(iv.v0);
                clock.for_hours(iv.t0, iv.t1, |i, ov| {
                    p.pts_ng[i] += du * ov / len;
                    p.cov_ng[i] += ov;
                    p.cov_any[i] += ov;
                    p.umax[i] = p.umax[i].max(vmax);
                });
            }
        }
    }
    p
}

/// A run of consecutive observed hours (spec section 3).
#[derive(Clone, Debug)]
pub(crate) struct Block {
    pub i0: usize,
    pub i1: usize,
    pub du: f64,
    /// Local cost per family (already restricted to the meter's families), prorated by coverage.
    pub cost: Vec<f64>,
    pub umax: f64,
    pub day: i64,
}

impl Block {
    pub fn total_cost(&self) -> f64 {
        self.cost.iter().sum()
    }
}

pub(crate) fn blocks(p1: &Phase1, clock: &Clock, cost: &[Vec<f64>]) -> Vec<Block> {
    let nf = cost.len();
    let mut out = Vec::new();
    let mut cur: Option<Block> = None;
    for i in 0..clock.n {
        if p1.cov_ng[i] <= 0.0 {
            if let Some(b) = cur.take() {
                out.push(b);
            }
            continue;
        }
        let fr = (p1.cov_ng[i] / clock.span[i].max(1.0)).min(1.0);
        let b = cur.get_or_insert_with(|| Block {
            i0: i,
            i1: i,
            du: 0.0,
            cost: vec![0.0; nf],
            umax: 0.0,
            day: clock.lday[i],
        });
        b.i1 = i;
        b.du += p1.pts_ng[i];
        for (f, c) in cost.iter().enumerate() {
            b.cost[f] += c[i] * fr;
        }
        b.umax = b.umax.max(p1.umax[i]);
        if b.du >= 3.0 || b.i1 - b.i0 + 1 >= 24 {
            if let Some(b) = cur.take() {
                out.push(b);
            }
        }
    }
    if let Some(b) = cur {
        out.push(b);
    }
    out
}

/// Final hourly series of one meter.
pub(crate) struct Hourly {
    pub pts: Vec<f64>,
    pub nl: Vec<f64>,
    pub local: Vec<f64>,
    /// `beta_f * cost_f` per family and hour.
    pub fam_local: Vec<Vec<f64>>,
}

/// Mean observed points per local hour of week, shrunk to the global mean (1 pseudo-hour).
/// Without any well-observed hour, the long-history shape of local usage (or uniform).
fn profile(p1: &Phase1, clock: &Clock, from_ts: i64, fallback: Option<&[f64]>) -> Vec<f64> {
    let mut sum = [0.0f64; 168];
    let mut cnt = [0.0f64; 168];
    let (mut gs, mut gc) = (0.0, 0.0);
    for i in 0..clock.n {
        let t = (clock.lo + i as i64) * HOUR;
        if t < from_ts || clock.span[i] < HOUR as f64 || p1.cov_ng[i] < 2700.0 {
            continue;
        }
        let r = p1.pts_ng[i] * HOUR as f64 / p1.cov_ng[i];
        let b = (clock.how[i] as usize).min(167);
        sum[b] += r;
        cnt[b] += 1.0;
        gs += r;
        gc += 1.0;
    }
    if gc <= 0.0 {
        return match fallback {
            Some(l) if l.len() == 168 && l.iter().sum::<f64>() > 0.0 => l.to_vec(),
            _ => vec![1.0; 168],
        };
    }
    let gm = gs / gc;
    (0..168).map(|b| (sum[b] + gm) / (cnt[b] + 1.0)).collect()
}

pub(crate) fn phase2(
    p1: &Phase1,
    blocks: &[Block],
    clock: &Clock,
    cost: &[Vec<f64>],
    beta: &[f64],
    profile_from: i64,
    fallback: Option<&[f64]>,
) -> Hourly {
    let n = clock.n;
    let nf = cost.len();
    let mut fam_local = vec![vec![0.0; n]; nf];
    let mut local = vec![0.0; n];
    for f in 0..nf {
        let b = beta.get(f).copied().unwrap_or(0.0);
        if b > 0.0 {
            for i in 0..n {
                let v = fin(b * cost[f][i]);
                fam_local[f][i] = v;
                local[i] += v;
            }
        }
    }
    let mut pts = vec![0.0; n];
    let mut nl = vec![0.0; n];
    for i in 0..n {
        let sp = clock.span[i];
        if sp > 0.0 && local[i] > 0.0 {
            let unc = (sp - p1.cov_any[i]).max(0.0);
            pts[i] += local[i] * unc / sp;
        }
        pts[i] += p1.pts_ng[i];
    }
    let covfr = |i: usize| (p1.cov_ng[i] / clock.span[i].max(1.0)).min(1.0);
    // non-local points of observed blocks
    for b in blocks {
        let excess = |i: usize| (p1.pts_ng[i] - local[i] * covfr(i)).max(0.0);
        let lb: f64 = (b.i0..=b.i1).map(|i| local[i] * covfr(i)).sum();
        let rs: f64 = (b.i0..=b.i1).map(excess).sum();
        let nlb = (b.du - lb - 1.0).max(0.0);
        if nlb <= 0.0 {
            continue;
        }
        for (k, v) in nl[b.i0..=b.i1].iter_mut().enumerate() {
            let i = b.i0 + k;
            if rs > 1e-9 {
                *v += nlb * excess(i) / rs;
            } else if b.du > 1e-9 {
                *v += nlb * p1.pts_ng[i] / b.du;
            }
        }
    }
    // gaps: explained part by local cost, the rest by the hour-of-week profile
    let prof = profile(p1, clock, profile_from, fallback);
    let mut hs: Vec<(usize, f64)> = Vec::new();
    for g in &p1.gaps {
        hs.clear();
        clock.for_hours(g.t0, g.t1, |i, ov| hs.push((i, ov)));
        if hs.is_empty() || g.du <= 0.0 {
            continue;
        }
        let lw: Vec<f64> = hs.iter().map(|&(i, ov)| local[i] * ov / clock.span[i].max(1.0)).collect();
        let ls: f64 = lw.iter().sum();
        let e = g.du.min(ls);
        if e > 0.0 && ls > 0.0 {
            for (k, &(i, _)) in hs.iter().enumerate() {
                pts[i] += e * lw[k] / ls;
            }
        }
        let rest = g.du - e;
        if rest > 1e-12 {
            let mut pw: Vec<f64> = hs.iter().map(|&(i, ov)| prof[(clock.how[i] as usize).min(167)] * ov).collect();
            let mut ps: f64 = pw.iter().sum();
            if ps <= 1e-12 {
                pw = hs.iter().map(|&(_, ov)| ov).collect();
                ps = pw.iter().sum();
            }
            let nlg = (g.du - ls - 1.0).max(0.0);
            if ps > 0.0 {
                for (k, &(i, _)) in hs.iter().enumerate() {
                    pts[i] += rest * pw[k] / ps;
                    nl[i] += nlg * pw[k] / ps;
                }
            }
        }
    }
    for &(t, du) in &p1.masses {
        if let Some(i) = clock.idx(t) {
            pts[i] += du;
        }
    }
    for i in 0..n {
        pts[i] = fin(pts[i]).max(0.0);
        nl[i] = fin(nl[i]).clamp(0.0, pts[i]);
    }
    Hourly { pts, nl, local, fam_local }
}

/// One grid window of a meter with everything derived from it.
#[derive(Clone, Debug)]
pub(crate) struct Win {
    pub start: i64,
    pub end: i64,
    pub complete: bool,
    pub pts: Vec<f64>,
    pub cum: Vec<f64>,
    pub pts_o: Vec<f64>,
    pub cum_o: Vec<f64>,
    pub demand: f64,
    pub organic: f64,
    /// Analog view of the window (section 6.10): its organic points turned into their
    /// normal-rhythm equivalent for the day modes that covered it (intense hours divided by the
    /// intense factor, away hours refilled from the blended shape at the window's level).
    /// Equal to `pts_o`, `cum_o`, `organic` and `daily` when nothing was declared.
    pub pts_a: Vec<f64>,
    pub cum_a: Vec<f64>,
    pub organic_a: f64,
    pub daily_a: Vec<f64>,
    /// Points burned on purpose before the reset (`demand - organic`).
    pub fillup: f64,
    pub nl: Vec<f64>,
    pub local: Vec<f64>,
    pub sh: Vec<f64>,
    pub busy_h: Vec<bool>,
    pub daily: Vec<f64>,
    pub curve: Vec<f64>,
    pub peak: f64,
    pub extra_resets: u32,
    /// Points given back by the resets inside the window (`from - to` of each).
    pub given_back: f64,
    /// The same resets one by one: hours from the window start, points given back.
    pub resets: Vec<(f64, f64)>,
    /// Share of the window's hours the user declared away.
    pub away_frac: f64,
    pub capped: bool,
    pub observed_frac: f64,
    /// Hours between the last reading inside the window and its end (infinite without one):
    /// what was consumed after it is unknown, so a small value means the final demand is known.
    pub tail_gap_h: f64,
    pub has_samples: bool,
    pub has_data: bool,
    pub cost_fam: Vec<f64>,
    pub fam_pts: Vec<f64>,
    pub nl_pts: f64,
    pub session_hours: f64,
    pub day_share: f64,
    pub regime: crate::regime::Regime,
    /// Samples (running maximum) inside the window.
    pub samples: Vec<(i64, f64)>,
}

/// Fill-up threshold of a window: max(2.0, 3 x the median points of its active hours).
pub(crate) fn fillup_threshold(pts: &[f64]) -> f64 {
    let act: Vec<f64> = pts.iter().copied().filter(|v| *v > 0.05).collect();
    (3.0 * median(&act)).max(2.0)
}

/// Organic hourly points of a complete window: in its last 6 hours, the part of each hour's
/// points above the fill-up threshold is a deliberate burn of what was left, not demand.
pub(crate) fn organic_pts(pts: &[f64]) -> Vec<f64> {
    let cap = fillup_threshold(pts);
    let n = pts.len();
    pts.iter().enumerate().map(|(j, v)| if j + 6 >= n { v.min(cap) } else { *v }).collect()
}

/// Clock hours (indices of `clock`) that belong to the detected fill-up of a complete window:
/// the hours of its last 6 whose points exceed the fill-up threshold (see `organic_pts`).
/// Both clock hours a window hour straddles are flagged when the window is not hour-aligned.
pub(crate) fn mark_fillup(w: &Win, clock: &Clock, skip: &mut [bool]) {
    if !w.complete {
        return;
    }
    let cap = fillup_threshold(&w.pts);
    let n = w.pts.len();
    let aligned = w.start.rem_euclid(HOUR) == 0;
    for j in n.saturating_sub(6)..n {
        if w.pts[j] <= cap {
            continue;
        }
        let t = w.start + j as i64 * HOUR;
        for tt in [Some(t), (!aligned).then_some(t + HOUR)].into_iter().flatten() {
            if let Some(i) = clock.idx(tt) {
                if let Some(s) = skip.get_mut(i) {
                    *s = true;
                }
            }
        }
    }
}

/// Window-hour slice of an hourly array, prorated when the window is not hour-aligned.
pub(crate) fn slice(clock: &Clock, arr: &[f64], start: i64, n_h: usize) -> Vec<f64> {
    let h0 = start.div_euclid(HOUR);
    let phi = (start - h0 * HOUR) as f64 / HOUR as f64;
    let get = |h: i64| -> f64 {
        let i = h - clock.lo;
        if i >= 0 && (i as usize) < arr.len() {
            arr[i as usize]
        } else {
            0.0
        }
    };
    (0..n_h)
        .map(|j| {
            let h = h0 + j as i64;
            if phi == 0.0 {
                get(h)
            } else {
                (1.0 - phi) * get(h) + phi * get(h + 1)
            }
        })
        .collect()
}

pub(crate) fn cumsum(v: &[f64]) -> Vec<f64> {
    let mut c = Vec::with_capacity(v.len() + 1);
    let mut s = 0.0;
    c.push(0.0);
    for x in v {
        s += x;
        c.push(s);
    }
    c
}

/// Cumulative value at fractional hour `x_h` of a window.
pub(crate) fn cum_at(cum: &[f64], pts: &[f64], x_h: f64) -> f64 {
    if x_h <= 0.0 || pts.is_empty() {
        return 0.0;
    }
    let n = pts.len();
    let j0 = x_h.floor() as usize;
    if j0 >= n {
        return cum[n];
    }
    cum[j0] + (x_h - j0 as f64) * pts[j0]
}

pub(crate) struct WinCtx<'a> {
    pub clock: &'a Clock,
    pub hourly: &'a Hourly,
    pub p1: &'a Phase1,
    pub sh: &'a [f64],
    pub cost: &'a [Vec<f64>],
    pub tl: &'a Timeline,
    pub tz: &'a Tz,
    pub busy_from: u8,
    pub busy_to: u8,
    pub w_s: i64,
    pub n_h: usize,
}

pub(crate) fn build_window(c: &WinCtx, start: i64) -> Win {
    let n_h = c.n_h;
    let now = c.clock.now;
    let end = start + c.w_s;
    let complete = end <= now;
    let pts = slice(c.clock, &c.hourly.pts, start, n_h);
    let nl = slice(c.clock, &c.hourly.nl, start, n_h);
    let local = slice(c.clock, &c.hourly.local, start, n_h);
    let cov = slice(c.clock, &c.p1.cov_ng, start, n_h);
    let sh = slice(c.clock, c.sh, start, n_h);
    let nf = c.cost.len();
    let cost_fam: Vec<f64> =
        (0..nf).map(|f| slice(c.clock, &c.cost[f], start, n_h).iter().sum()).collect();
    let mut fam_pts = vec![0.0; nf];
    let mut extra_nl = 0.0;
    let fam_local: Vec<Vec<f64>> =
        (0..nf).map(|f| slice(c.clock, &c.hourly.fam_local[f], start, n_h)).collect();
    for j in 0..n_h {
        let lp = (pts[j] - nl[j]).max(0.0);
        if lp <= 0.0 {
            continue;
        }
        if local[j] > 1e-12 {
            for f in 0..nf {
                fam_pts[f] += lp * fam_local[f][j] / local[j];
            }
        } else {
            extra_nl += lp;
        }
    }
    let nl_pts = nl.iter().sum::<f64>() + extra_nl;
    let elapsed = (end.min(now) - start).max(0) as f64;
    let observed_frac = clampf(sdiv(cov.iter().sum::<f64>(), elapsed), 0.0, 1.0);
    let demand: f64 = pts.iter().sum();
    let cum = cumsum(&pts);
    // organic demand: hourly points minus the fill-up excess of the last 6 hours
    let pts_o = if complete { organic_pts(&pts) } else { pts.clone() };
    let cum_o = cumsum(&pts_o);
    let organic = cum_o[n_h];
    let fillup = (demand - organic).max(0.0);
    let busy_h: Vec<bool> = (0..n_h)
        .map(|j| {
            let l = c.tz.local(start + j as i64 * HOUR + 1800);
            l.wd < 5 && l.hour >= c.busy_from && l.hour < c.busy_to
        })
        .collect();
    let day_share = clampf(
        sdiv(pts.iter().zip(&busy_h).filter(|(_, b)| **b).map(|(v, _)| *v).sum(), demand),
        0.0,
        1.0,
    );
    let n_days = n_h.div_ceil(24).max(1);
    let mut daily = vec![0.0; n_days];
    for (j, v) in pts.iter().enumerate() {
        daily[(j / 24).min(n_days - 1)] += v;
    }
    let curve: Vec<f64> = (0..=n_h / 6).map(|q| cum[(q * 6).min(n_h)]).collect();
    // samples, peak, resets and capped time
    let mut samples: Vec<(i64, f64)> = Vec::new();
    let mut capped_s = 0i64;
    let cap_end = (end - HOUR).min(now);
    for seg in &c.tl.segments {
        for s in &seg.samples {
            if s.0 >= start && s.0 < end {
                samples.push(*s);
            }
        }
        for q in seg.samples.windows(2) {
            if q[0].1 >= 99.5 && q[1].1 >= 99.5 {
                capped_s += overlap(q[0].0, q[1].0, start, cap_end);
            }
        }
        if let Some(l) = seg.samples.last() {
            if l.1 >= 99.5 {
                let tail_end = seg.end.unwrap_or(now).min(now);
                capped_s += overlap(l.0, tail_end, start, cap_end);
            }
        }
    }
    let peak = c
        .tl
        .samples
        .iter()
        .filter(|s| s.ts >= start && s.ts < end)
        .map(|s| s.pct)
        .fold(0.0, f64::max);
    let inside = |t: i64| t > start + 1800 && t < end - 1800 && t <= now;
    let extra_resets = c.tl.resets.iter().filter(|r| inside(**r)).count() as u32;
    let resets: Vec<(f64, f64)> = c
        .tl
        .events
        .iter()
        .filter(|e| inside(e.ts))
        .map(|e| ((e.ts - start) as f64 / HOUR as f64, (e.from - e.to).max(0.0)))
        .collect();
    let given_back: f64 = resets.iter().map(|r| r.1).sum();
    let capped_hours = capped_s as f64 / HOUR as f64;
    let cost: f64 = cost_fam.iter().sum();
    let has_samples = !samples.is_empty();
    let tail_gap_h = samples.last().map(|s| (end.min(now) - s.0).max(0) as f64 / HOUR as f64).unwrap_or(f64::INFINITY);
    Win {
        start,
        end,
        complete,
        cum,
        pts_a: pts_o.clone(),
        cum_a: cum_o.clone(),
        organic_a: organic,
        daily_a: daily.clone(),
        pts_o,
        cum_o,
        demand,
        organic,
        fillup,
        nl,
        local,
        session_hours: sh.iter().sum(),
        sh,
        busy_h,
        daily,
        curve,
        peak,
        extra_resets,
        given_back,
        resets,
        away_frac: 0.0,
        capped: capped_hours >= 1.0,
        observed_frac,
        tail_gap_h,
        has_samples,
        has_data: has_samples || cost > 0.0 || demand > 0.0,
        cost_fam,
        fam_pts,
        nl_pts,
        day_share,
        regime: crate::regime::Regime::Normal,
        samples,
        pts,
    }
}

impl Win {
    /// Points given back by the limit resets used in the first `x_h` hours of the window. The
    /// meter at that moment is the demand so far minus this.
    pub fn given_back_by(&self, x_h: f64) -> f64 {
        self.resets.iter().filter(|r| r.0 <= x_h).map(|r| r.1).sum()
    }

    /// Normal-rhythm equivalent of a past window used as an analog (section 6.10). `cover[j]` =
    /// (away, intense) fractions of hour `j` declared by the calendar, `fi` the intense factor,
    /// `shape[j]` the blended habitual shape of the window's hours. An hour more than half away
    /// is missing and refilled with `k * shape[j]`, `k` = the window's level on the hours that
    /// remain; an intense hour is divided by `1 + i (fi - 1)`. A window with no hour left keeps
    /// its points (an away week is handled by its regime).
    pub fn set_normal_equivalent(&mut self, cover: &[(f64, f64)], fi: f64, shape: &[f64]) {
        let n = self.pts_o.len();
        if cover.len() < n || shape.len() < n {
            return;
        }
        let mut pts = self.pts_o.clone();
        let missing: Vec<bool> = cover.iter().take(n).map(|c| c.0 >= 0.5).collect();
        for j in 0..n {
            let i = cover[j].1;
            if !missing[j] && i > 0.0 {
                pts[j] /= 1.0 + i * (fi - 1.0);
            }
        }
        let n_present = missing.iter().filter(|m| !**m).count();
        if n_present == 0 {
            return;
        }
        if n_present < n {
            let present_p: f64 = (0..n).filter(|j| !missing[*j]).map(|j| pts[j]).sum();
            let present_s: f64 = (0..n).filter(|j| !missing[*j]).map(|j| shape[j]).sum();
            for j in (0..n).filter(|j| missing[*j]) {
                pts[j] = if present_s > 1e-12 {
                    present_p / present_s * shape[j]
                } else {
                    present_p / n_present as f64
                };
            }
        }
        let n_days = self.daily.len().max(1);
        let mut daily = self.daily.clone();
        for j in 0..n {
            daily[(j / 24).min(n_days - 1)] += pts[j] - self.pts_o[j];
        }
        self.cum_a = cumsum(&pts);
        self.organic_a = self.cum_a[n];
        self.daily_a = daily.iter().map(|v| v.max(0.0)).collect();
        self.pts_a = pts;
    }

    /// Demand known at time `t` (inside the window): observed curve up to the last sample at or
    /// before `t`, plus the local estimate after it. Used by the backtest to avoid peeking at gap
    /// fills that only later samples reveal.
    pub fn demand_known_at(&self, t: i64) -> f64 {
        let x_t = (t - self.start) as f64 / HOUR as f64;
        let s = self.samples.iter().rev().find(|s| s.0 <= t).map(|s| s.0);
        match s {
            None => cum_at(&cumsum(&self.local), &self.local, x_t),
            Some(s) => {
                let x_s = (s - self.start) as f64 / HOUR as f64;
                let lc = cumsum(&self.local);
                cum_at(&self.cum, &self.pts, x_s) + (cum_at(&lc, &self.local, x_t) - cum_at(&lc, &self.local, x_s)).max(0.0)
            }
        }
    }
}

/// Long-history shape L over the 168 local hours of the week (section 7.1): share of local
/// cost per local weekday and hour over the last `weeks` weeks, each hour weighted by
/// exp(-age / tau), age in weeks, before `until` (the start of the current window, so that
/// the week being forecast does not define its own rhythm). None without local usage.
///
/// The shape says WHEN the user works, not how much one burst cost: each hour's cost is
/// winsorised at the 90th percentile of the positive hourly costs of the period, and the clock
/// hours flagged in `skip` (the detected fill-ups of past windows, section 4.1) are left out.
pub(crate) fn long_shape(cost: &[Vec<f64>], clock: &Clock, until: i64, weeks: usize, tau: f64, skip: &[bool]) -> Option<Vec<f64>> {
    let mut l = vec![0.0f64; 168];
    let from = until - weeks as i64 * 7 * DAY;
    let tau = tau.max(0.1);
    let hours: Vec<(usize, f64)> = (0..clock.n)
        .filter(|i| {
            let t = (clock.lo + *i as i64) * HOUR;
            t >= from && t + HOUR <= until.min(clock.now) && !skip.get(*i).copied().unwrap_or(false)
        })
        .map(|i| (i, cost.iter().map(|f| f[i]).sum::<f64>()))
        .filter(|(_, c)| *c > 0.0 && c.is_finite())
        .collect();
    let cap = quantile(&hours.iter().map(|h| h.1).collect::<Vec<f64>>(), 0.9);
    for (i, c) in hours {
        let t = (clock.lo + i as i64) * HOUR;
        let age = (until - t) as f64 / (7 * DAY) as f64;
        l[(clock.how[i] as usize).min(167)] += c.min(cap) * (-age / tau).exp();
    }
    let tot: f64 = l.iter().sum();
    if tot > 1e-12 && tot.is_finite() {
        Some(l.iter().map(|v| v / tot).collect())
    } else {
        None
    }
}
