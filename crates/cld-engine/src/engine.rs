//! Orchestration of `compute()` and `tune()`.

use crate::advice::{self, MeterAdv};
use crate::backtest;
use crate::curve::{self, Block, Clock, Hourly, Phase1, Win, WinCtx};
use crate::fmt_fr;
use crate::forecast::{self, Cand, HourW, Mc, State};
use crate::grants::{self, MeterG};
use crate::modes::{self, MeterM, ModesIn};
use crate::pace::{self, PaceIn};
use crate::plan::{self, PlanIn};
use crate::rates::{self, Fit};
use crate::regime::{self, Post, Regime, RegimeFit};
use crate::rng::{mix_seed, str_hash, Rng};
use crate::types::*;
use crate::tz::Tz;
use crate::util::*;
use crate::windows::{self, Timeline};

const MIN_W: i64 = HOUR;
const MAX_W: i64 = 35 * DAY;
/// Windows of history behind the token-to-points rates (spec section 3 sets no limit).
const RATE_WINDOWS: i64 = 12;

pub(crate) struct Usage {
    pub fams: Vec<String>,
    /// Cost per family and hour.
    pub cost: Vec<Vec<f64>>,
    /// Session-hours per hour (all modes).
    pub sh: Vec<f64>,
}

fn norm_family(f: &str) -> String {
    let s = f.trim().to_ascii_lowercase();
    if s.is_empty() {
        "other".into()
    } else {
        s
    }
}

fn usage(input: &EngineInput, clock: &Clock) -> Usage {
    let mut fams: Vec<String> = input
        .hours
        .iter()
        .map(|h| norm_family(&h.family))
        .chain(input.mode_hours.iter().flat_map(|m| m.cost.iter().map(|c| norm_family(&c.family))))
        .collect();
    fams.sort();
    fams.dedup();
    let mut cost = vec![vec![0.0; clock.n]; fams.len()];
    for h in &input.hours {
        if h.hour_ts > clock.now || !(h.cost_usd.is_finite() && h.cost_usd > 0.0) {
            continue;
        }
        let fam = norm_family(&h.family);
        if let (Some(i), Some(f)) = (clock.idx(h.hour_ts), fams.iter().position(|x| *x == fam)) {
            cost[f][i] += h.cost_usd;
        }
    }
    let mut sh = vec![0.0; clock.n];
    for m in &input.mode_hours {
        if m.hour_ts > clock.now {
            continue;
        }
        if let Some(i) = clock.idx(m.hour_ts) {
            sh[i] += m.session_minutes as f64 / 60.0;
        }
    }
    Usage { fams, cost, sh }
}

pub(crate) struct Meter {
    pub key: String,
    pub label: String,
    pub parent: Option<String>,
    pub share: Option<f64>,
    pub w_s: i64,
    pub n_h: usize,
    /// Window of at least one day (sections 5 to 10 apply).
    pub long: bool,
    pub weekly: bool,
    pub mask: Vec<bool>,
    pub cost: Vec<Vec<f64>>,
    pub tl: Timeline,
    pub p1: Phase1,
    pub blocks: Vec<Block>,
    /// First hour index of the period the rates are fitted on.
    pub rate_from: usize,
    pub fit: Fit,
    pub nl_share: f64,
    pub hourly: Hourly,
    pub wins: Vec<Win>,
}

pub(crate) struct Prepared {
    pub warn: Vec<String>,
    pub tz: Tz,
    pub clock: Clock,
    pub us: Usage,
    pub meters: Vec<Meter>,
    pub primary: Option<usize>,
    pub rfit: RegimeFit,
    pub post: Post,
    pub hw: usize,
    /// Long-history shape of local usage over the 168 hours of the week (section 7.1).
    pub long: Option<Vec<f64>>,
}

pub(crate) fn sanitize(h: Hyper) -> Hyper {
    let d = Hyper::default();
    let ok = |x: f64, lo: f64, hi: f64, dv: f64| if x.is_finite() && x >= lo && x <= hi { x } else { dv };
    Hyper {
        kappa: ok(h.kappa, 0.1, 1000.0, d.kappa),
        sim_sigma: ok(h.sim_sigma, 0.05, 100.0, d.sim_sigma),
        recency_tau: ok(h.recency_tau, 0.1, 1000.0, d.recency_tau),
        noise_scale: ok(h.noise_scale, 0.0, 10.0, d.noise_scale),
        eta: ok(h.eta, -2.0, 2.0, d.eta),
    }
}

fn day_regime(c: &CalendarSpan) -> Option<bool> {
    match c.regime.trim().to_ascii_lowercase().as_str() {
        "away" => Some(true),
        "intense" => Some(false),
        _ => None,
    }
}

/// Hour weights of the window starting at `start` from the calendar's away and intense spans
/// (day modes, section 6.10). No such span over the window: every hour is normal.
fn intense_factor(cfg: &EngineConfig) -> f64 {
    if cfg.intense_factor.is_finite() {
        clampf(cfg.intense_factor, 1.0, 10.0)
    } else {
        2.0
    }
}

/// (away, intense) fractions of each hour of the window starting at `start` covered by the
/// calendar's day modes (where both are declared, away wins). None when no such span touches it.
fn mode_covers(cal: &[CalendarSpan], start: i64, n_h: usize) -> Option<Vec<(f64, f64)>> {
    let end = start + n_h as i64 * HOUR;
    let spans: Vec<(i64, i64, bool)> = cal
        .iter()
        .filter(|c| c.end_ts > start && c.start_ts < end && c.end_ts > c.start_ts)
        .filter_map(|c| day_regime(c).map(|away| (c.start_ts, c.end_ts, away)))
        .collect();
    if spans.is_empty() {
        return None;
    }
    Some(
        (0..n_h)
            .map(|j| {
                let (h0, h1) = (start + j as i64 * HOUR, start + (j as i64 + 1) * HOUR);
                let cover = |away: bool| -> f64 {
                    spans.iter().filter(|s| s.2 == away).map(|s| overlap(s.0, s.1, h0, h1)).sum::<i64>().min(HOUR) as f64 / HOUR as f64
                };
                let a = cover(true);
                (a, cover(false).min(1.0 - a))
            })
            .collect(),
    )
}

pub(crate) fn hour_weights(cal: &[CalendarSpan], start: i64, n_h: usize, tz: &Tz, cfg: &EngineConfig) -> HourW {
    let fi = intense_factor(cfg);
    let fa = if cfg.away_factor.is_finite() { clampf(cfg.away_factor, 0.0, 1.0) } else { 0.05 };
    let Some(cov) = mode_covers(cal, start, n_h) else {
        return HourW::default();
    };
    let mut w = vec![1.0; n_h];
    let mut lift = vec![false; n_h];
    for j in 0..n_h {
        let h0 = start + j as i64 * HOUR;
        let (a, i) = cov[j];
        if a > 0.0 || i > 0.0 {
            w[j] = a * fa + i * fi + (1.0 - a - i);
        }
        // an intense hour between 08:00 and 24:00 local counts for at least a mean hour
        lift[j] = i > 0.5 && tz.local(h0 + 1800).hour >= 8;
    }
    HourW { w, lift }
}

/// Mode of the day [s0, s1): the one covering most of it.
fn day_mode(cal: &[CalendarSpan], s0: i64, s1: i64) -> &'static str {
    let len = (s1 - s0).max(1);
    let cov = |away: bool| -> i64 {
        cal.iter().filter(|c| day_regime(c) == Some(away)).map(|c| overlap(c.start_ts, c.end_ts, s0, s1)).sum::<i64>().min(len)
    };
    if cov(true) * 2 > len {
        "away"
    } else if cov(false) * 2 > len {
        "intense"
    } else {
        "normal"
    }
}

pub(crate) fn prepare(input: &EngineInput) -> Prepared {
    let mut warn: Vec<String> = Vec::new();
    let cfg = &input.config;
    let now = input.now;
    let (tz, tz_ok) = Tz::new(&input.tz);
    if !tz_ok {
        warn.push(tr!("Fuseau horaire « {} » inconnu : heure UTC utilisée", "Unknown time zone \"{}\": UTC used", input.tz));
    }
    let hw = cfg.history_windows.clamp(1, 104) as usize;
    let wsz: Vec<i64> = input
        .meters
        .iter()
        .map(|m| {
            let w = m.window_s.clamp(MIN_W, MAX_W);
            if w != m.window_s {
                warn.push(tr!(
                    "{} : durée de fenêtre invalide ({} s), ramenée à {} s",
                    "{}: invalid window length ({} s), set to {} s",
                    m.key,
                    m.window_s,
                    w
                ));
            }
            w
        })
        .collect();
    let wmax = wsz.iter().copied().max().unwrap_or(7 * DAY);
    let lo_ts = (now - (hw as i64 + 2) * wmax).min(now - 31 * DAY);
    let lo = lo_ts.div_euclid(HOUR);
    let hi = (now + wmax).div_euclid(HOUR) + 2;
    let clock = Clock::new(lo, (hi - lo).max(1) as usize, now, &tz);
    let us = usage(input, &clock);
    let nf = us.fams.len();
    let primary = input.meters.iter().position(|m| m.window_s >= 6 * DAY && m.parent.is_none());

    let mut meters: Vec<Meter> = Vec::new();
    let mut owns: Vec<Option<Fit>> = Vec::new();
    for (i, m) in input.meters.iter().enumerate() {
        let w_s = wsz[i];
        let n_h = ((w_s + HOUR - 1) / HOUR) as usize;
        let fl: Vec<String> = m.families.iter().map(|f| norm_family(f)).collect();
        let mask: Vec<bool> = us.fams.iter().map(|f| fl.is_empty() || fl.contains(f)).collect();
        let cost: Vec<Vec<f64>> =
            (0..nf).map(|f| if mask[f] { us.cost[f].clone() } else { vec![0.0; clock.n] }).collect();
        // A share of another meter without a reset time of its own uses its parent's window.
        let own_anchor = m.resets_at.is_some() || m.samples.iter().any(|s| s.resets_at.is_some());
        let parent_anchor = m.parent.as_ref().filter(|_| !own_anchor).and_then(|pk| {
            input.meters.iter().find(|x| &x.key == pk && x.window_s == m.window_s).and_then(|x| {
                x.resets_at.filter(|r| *r > 0).or_else(|| x.samples.iter().rev().find_map(|s| s.resets_at))
            })
        });
        // Scoped meters of this one: they tell a scoped reset from a full one (windows.rs).
        let scoped: Vec<windows::ScopedHint> = input
            .meters
            .iter()
            .filter(|x| x.parent.as_deref() == Some(m.key.as_str()) && x.key != m.key && x.window_s == m.window_s)
            .filter_map(|x| {
                let share = x.allowance_share.filter(|s| s.is_finite() && *s > 0.0)?;
                Some(windows::ScopedHint { share, samples: windows::clean(x, now).iter().map(|s| (s.ts, s.pct)).collect() })
            })
            .collect();
        let tl = match parent_anchor {
            Some(r) => windows::build(&MeterInput { resets_at: Some(r), ..m.clone() }, w_s, now, &scoped, &mut warn),
            None => windows::build(m, w_s, now, &scoped, &mut warn),
        };
        let p1 = curve::phase1(&tl, &clock);
        let blocks = curve::blocks(&p1, &clock, &cost);
        let integer = tl.samples.iter().filter(|s| (s.pct - s.pct.round()).abs() < 1e-6).count();
        let resolution = if tl.samples.is_empty() || integer * 20 >= tl.samples.len() * 19 { 1.0 } else { 0.1 };
        // Rates come from the last RATE_WINDOWS windows: quota accounting changes over time,
        // and the fit must stay cheap with a long history.
        let rate_from = clock.idx(now - RATE_WINDOWS * w_s.max(7 * DAY)).unwrap_or(0);
        let recent: Vec<Block> = blocks.iter().filter(|b| b.i0 >= rate_from).cloned().collect();
        let own = rates::fit(&recent, &mask, resolution);
        owns.push(own);
        meters.push(Meter {
            key: m.key.clone(),
            label: if m.label.is_empty() { m.key.clone() } else { m.label.clone() },
            parent: m.parent.clone().filter(|p| !p.is_empty() && *p != m.key),
            share: m.allowance_share,
            w_s,
            n_h,
            long: w_s >= DAY,
            weekly: w_s >= 6 * DAY,
            mask,
            cost,
            tl,
            p1,
            blocks,
            rate_from,
            fit: Fit::none(nf),
            nl_share: 0.0,
            hourly: Hourly { pts: Vec::new(), nl: Vec::new(), local: Vec::new(), fam_local: Vec::new() },
            wins: Vec::new(),
        });
    }

    // ---- exchange rates with fallbacks (parents first)
    for pass in 0..2 {
        for i in 0..meters.len() {
            let has_parent = meters[i].parent.is_some();
            if (pass == 0) == has_parent {
                continue;
            }
            let fit = if let Some(f) = owns[i].clone() {
                f
            } else if has_parent {
                let s = meters[i].share.filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0);
                let pk = meters[i].parent.clone().unwrap_or_default();
                let pb: Option<Vec<f64>> = meters
                    .iter()
                    .find(|x| x.key == pk && x.parent.is_none())
                    .map(|x| x.fit.beta.clone())
                    .filter(|b| b.iter().any(|v| *v > 0.0))
                    .or_else(|| cfg.default_pts_per_usd.filter(|d| d.is_finite() && *d > 0.0).map(|d| vec![d; nf]));
                match pb {
                    Some(b) => {
                        let scaled: Vec<f64> = b.iter().map(|v| v / s).collect();
                        Fit::prior(nf, &meters[i].mask, &scaled)
                    }
                    None => Fit::none(nf),
                }
            } else if Some(i) == primary && cfg.default_pts_per_usd.is_some_and(|d| d.is_finite() && d > 0.0) {
                Fit::prior(nf, &meters[i].mask, &vec![cfg.default_pts_per_usd.unwrap_or(0.0); nf])
            } else {
                Fit::none(nf)
            };
            if fit.stage == "none" && meters[i].long {
                warn.push(tr!(
                    "{} : pas encore de taux tokens → points, aucune estimation locale ni coût des modes",
                    "{}: no tokens → points rate yet, no local estimate or mode cost",
                    meters[i].label
                ));
            }
            let rf = meters[i].rate_from;
            let recent: Vec<Block> = meters[i].blocks.iter().filter(|b| b.i0 >= rf).cloned().collect();
            meters[i].nl_share = rates::non_local_share(&recent, &fit.beta);
            meters[i].fit = fit;
        }
    }

    // ---- long-history rhythm of local usage, before the primary meter's current window
    let until = primary.map(|pi| meters[pi].tl.anchor - meters[pi].w_s).unwrap_or(now).min(now);
    // First pass (winsorised, fill-ups not yet known): fallback shape of the gap redistribution,
    // which the hourly points behind the fill-up detection depend on.
    let tau_l = sanitize(cfg.tuned.clone().unwrap_or_default()).recency_tau;
    let long_pre = curve::long_shape(&us.cost, &clock, until, hw, tau_l, &[]);

    // ---- hourly points and grid windows
    let busy_from = cfg.busy_hours_from.min(24);
    let busy_to = cfg.busy_hours_to.min(24);
    for m in meters.iter_mut() {
        let hourly = curve::phase2(&m.p1, &m.blocks, &clock, &m.cost, &m.fit.beta, now - 8 * m.w_s.max(7 * DAY), long_pre.as_deref());
        let wins = {
            let ctx = WinCtx {
                clock: &clock,
                hourly: &hourly,
                p1: &m.p1,
                sh: &us.sh,
                cost: &m.cost,
                tl: &m.tl,
                tz: &tz,
                busy_from,
                busy_to,
                w_s: m.w_s,
                n_h: m.n_h,
            };
            let kmax = if m.long && m.tl.anchored { hw } else { 0 };
            let mut wins = Vec::new();
            for k in 0..=kmax {
                let start = m.tl.anchor - (k as i64 + 1) * m.w_s;
                if k > 0 && start < clock.lo * HOUR {
                    break;
                }
                wins.push(curve::build_window(&ctx, start));
            }
            while wins.len() > 1 && wins.last().is_some_and(|w| !w.has_data) {
                wins.pop();
            }
            wins
        };
        m.hourly = hourly;
        m.wins = wins;
    }
    // Second pass of the long-history shape: the fill-ups of the primary meter's past windows
    // are a burn of what was left, not a moment the user usually works.
    let long_l = match primary {
        Some(pi) => {
            let mut skip = vec![false; clock.n];
            for w in meters[pi].wins.iter().skip(1) {
                curve::mark_fillup(w, &clock, &mut skip);
            }
            curve::long_shape(&us.cost, &clock, until, hw, tau_l, &skip)
        }
        None => long_pre,
    };
    // Past windows used as analogs: their normal-rhythm equivalent for the day modes declared
    // over them (6.10). The fill shape of their away hours blends, per local hour of the week,
    // the long-history shape L with the mean organic points of every undeclared hour of the
    // meter's complete windows, with the weight of 7.1 (n_obs / (n_obs + 6)).
    let fi = intense_factor(cfg);
    for m in meters.iter_mut().filter(|m| m.long) {
        let covers: Vec<Option<Vec<(f64, f64)>>> =
            m.wins.iter().map(|w| if w.complete { mode_covers(&input.calendar, w.start, m.n_h) } else { None }).collect();
        if covers.iter().all(|c| c.is_none()) {
            continue;
        }
        let how = |t: i64| clock.idx(t).map(|i| (clock.how[i] as usize).min(167));
        let (mut sum, mut cnt) = (vec![0.0f64; 168], vec![0usize; 168]);
        let mut n_obs = 0.0;
        for (w, cov) in m.wins.iter().zip(&covers).filter(|(w, _)| w.complete) {
            n_obs += w.observed_frac;
            for (j, v) in w.pts_o.iter().enumerate() {
                if cov.as_ref().is_some_and(|c| c[j].0 > 0.0 || c[j].1 > 0.0) {
                    continue;
                }
                if let Some(b) = how(w.start + j as i64 * HOUR) {
                    sum[b] += v;
                    cnt[b] += 1;
                }
            }
        }
        let p: Vec<f64> = (0..168).map(|b| sdiv(sum[b], cnt[b] as f64)).collect();
        let tot_p: f64 = p.iter().sum();
        let wb = if tot_p > 1e-9 { n_obs / (n_obs + 6.0) } else { 0.0 };
        let shape168: Vec<f64> = (0..168)
            .map(|b| match &long_l {
                Some(l) => wb * sdiv(p[b], tot_p) + (1.0 - wb) * l[b],
                None if tot_p > 1e-9 => p[b] / tot_p,
                None => 1.0,
            })
            .collect();
        for (w, cov) in m.wins.iter_mut().zip(covers) {
            if let Some(cov) = cov {
                w.away_frac = sdiv(cov.iter().map(|c| c.0).sum(), cov.len() as f64);
                let shape: Vec<f64> = (0..m.n_h).map(|j| how(w.start + j as i64 * HOUR).map(|b| shape168[b]).unwrap_or(0.0)).collect();
                w.set_normal_equivalent(&cov, fi, &shape);
            }
        }
    }

    // ---- regimes from the primary meter
    let (rfit, post) = match primary {
        Some(pi) => {
            let fit = regime::fit_and_label(&mut meters[pi].wins, &input.calendar);
            let wins = &meters[pi].wins;
            let refs: Vec<&Win> = wins.iter().skip(1).filter(|w| w.complete).collect();
            let cur = &wins[0];
            let x_h = (now - cur.start) as f64 / 3600.0;
            let post = regime::posterior(&fit, &refs, cur, x_h, now, &input.calendar);
            (fit, post)
        }
        None => (RegimeFit::default(), Post { p_busy: 0.5, basis: "single", current: Regime::Normal, cal_away: false }),
    };
    if let Some(pi) = primary {
        let labels: Vec<(i64, Regime)> = meters[pi].wins.iter().map(|w| (w.start, w.regime)).collect();
        for (i, m) in meters.iter_mut().enumerate() {
            if i == pi {
                continue;
            }
            for w in m.wins.iter_mut().filter(|w| w.complete) {
                w.regime = labels.iter().find(|(s, _)| (s - w.start).abs() < HOUR).map(|x| x.1).unwrap_or(Regime::Normal);
            }
        }
    }
    Prepared { warn, tz, clock, us, meters, primary, rfit, post, hw, long: long_l }
}

struct Live {
    out: MeterOutput,
    u: f64,
    /// Forecast draws summary (reused by scoped meters projected from this one).
    mc: Mc,
    /// Analog windows (indices into this meter's windows; the parent's for method "parent").
    cand_idx: Vec<usize>,
    weights: Vec<f64>,
    /// Cumulative pace profile A0(j).
    a0: Vec<f64>,
    /// What the user can consume in a week when pushing (at least 100): the capacity behind
    /// the gain of a planned limit reset.
    c_week: f64,
    x_h: f64,
    observed: bool,
    acc: Accuracy,
}

/// rho (6.9): expected share of the scoped families in the parent's future demand, a blend of
/// their share of this window's local points (weight D / (D + 20)) and of the last four windows.
fn scoped_share(parent: &Meter, mask: &[bool]) -> Option<f64> {
    let share = |ws: &[Win]| -> Option<f64> {
        let tot: f64 = ws.iter().map(|w| w.fam_pts.iter().sum::<f64>()).sum();
        let sc: f64 = ws.iter().map(|w| w.fam_pts.iter().zip(mask).filter(|(_, m)| **m).map(|(v, _)| *v).sum::<f64>()).sum();
        if tot > 1e-9 {
            Some(clampf(sc / tot, 0.0, 1.0))
        } else {
            None
        }
    };
    let cur = parent.wins.first()?;
    let past: Vec<Win> = parent.wins.iter().skip(1).filter(|w| w.complete).take(4).cloned().collect();
    let d = cur.demand.max(0.0);
    let w = d / (d + 20.0);
    match (share(std::slice::from_ref(cur)), share(&past)) {
        (Some(a), Some(b)) => Some(w * a + (1.0 - w) * b),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn local_between(m: &Meter, clock: &Clock, t0: i64, t1: i64) -> f64 {
    let mut s = 0.0;
    clock.for_hours(t0, t1, |i, ov| s += m.hourly.local[i] * ov / clock.span[i].max(1.0));
    s
}

fn live(p: &Prepared, mi: usize, input: &EngineInput, hy: &Hyper, parent: Option<(usize, &Live)>, warn: &mut Vec<String>) -> Live {
    let m = &p.meters[mi];
    let clock = &p.clock;
    let cfg = &input.config;
    let now = input.now;
    let target = 100.0 - clampf(cfg.safety_margin_pts, 0.0, 50.0);
    let draws = cfg.mc_draws.clamp(100, 100_000) as usize;
    let w_s = m.w_s;
    let w_h = w_s as f64 / 3600.0;
    let cur = &m.wins[0];
    let (start, end) = (cur.start, cur.end);
    let x_s = (now - start).clamp(0, w_s);
    let x_h = x_s as f64 / 3600.0;
    let ef = x_s as f64 / w_s as f64;

    // ---- current value and its estimate
    let last = m.tl.samples.last();
    let last_reset = m.tl.last_reset_le(now).unwrap_or(i64::MIN).max(start);
    // The meter value is the running maximum of its segment (small decreases are noise).
    let last_rm = m.tl.segments.iter().rev().find_map(|s| s.samples.last().copied());
    let (used, from_ts) = match last_rm {
        Some((ts, v)) if ts >= last_reset => (v, ts),
        _ => (0.0, last_reset),
    };
    let mut est = used + local_between(m, clock, from_ts, now);
    if est > 100.0 && used <= 100.0 {
        est = 100.0;
    }
    let observed = last.is_some_and(|s| s.ts >= start);
    let d = cur.demand;
    let stale = m.tl.stale_anchor
        || last.is_some_and(|s| {
            now - s.ts > 6 * HOUR || (now - s.ts > 1200 && local_between(m, clock, s.ts, now) > 1e-9)
        });

    // ---- burn
    let knots = m.tl.demand_knots();
    let cumd = |t: i64| -> f64 {
        if knots.is_empty() {
            return local_between(m, clock, clock.lo * HOUR, t);
        }
        let l = knots[knots.len() - 1];
        if t >= l.0 {
            return l.1 + local_between(m, clock, l.0, t);
        }
        if t <= knots[0].0 {
            return knots[0].1;
        }
        let i = knots.partition_point(|k| k.0 <= t);
        let (a, b) = (knots[i - 1], knots[i]);
        a.1 + (b.1 - a.1) * sdiv((t - a.0) as f64, (b.0 - a.0) as f64)
    };
    let c_now = cumd(now);
    let rate15 = ((c_now - cumd(now - 900)) / 0.25).max(0.0);
    let rate60 = (c_now - cumd(now - 3600)).max(0.0);
    let day_start = p.tz.rollover_before(now, cfg.day_start_hour);
    let pts_today = (c_now - cumd(day_start)).max(0.0);
    // What today's budget is compared with: only this window's points (a reset earlier today
    // starts a new budget; the previous window's consumption is not charged to it).
    let spent_in_window_today = (c_now - cumd(day_start.max(last_reset))).max(0.0);
    let last24 = (c_now - cumd(now - DAY)).max(0.0);
    let naive_hit_ts = if rate60 > 1e-9 && est < 100.0 {
        let t = now + ((100.0 - est) / rate60 * 3600.0).round() as i64;
        if t < end {
            Some(t)
        } else {
            None
        }
    } else {
        None
    };

    // ---- analogs, backtest
    let cand_idx: Vec<usize> = if m.long && m.tl.anchored {
        (1..m.wins.len()).filter(|&k| m.wins[k].complete && m.wins[k].observed_frac >= 0.25).take(p.hw).collect()
    } else {
        Vec::new()
    };
    let cands: Vec<Cand> = cand_idx.iter().map(|&k| Cand { w: &m.wins[k], age: k as f64 }).collect();
    let nd = ((x_h / 24.0).floor() as usize).min(cur.daily.len());
    let x_obs = last_rm.map(|(ts, _)| ((ts - start) as f64 / 3600.0).clamp(0.0, x_h)).unwrap_or(0.0);
    // day modes: what the user said about the days of this window
    let hw = hour_weights(&input.calendar, start, m.n_h, &p.tz, cfg);
    let st = State {
        x_h,
        x_obs,
        w_h,
        u: est,
        d,
        pts_now: cur.pts[..(x_h.ceil() as usize).min(cur.pts.len())].to_vec(),
        daily_now: cur.daily[..nd].to_vec(),
        ef,
        p_busy: p.post.p_busy,
        two: p.rfit.two,
        cal_away: p.post.cal_away,
        hw: hw.clone(),
        budget_a: forecast::budgeting(&cands),
        away_loss: forecast::away_loss(&cands),
    };
    let bpts = if m.long && m.tl.anchored {
        backtest::points(&m.wins, &p.rfit, &input.calendar, w_s, p.hw, mix_seed(cfg.seed, str_hash(&m.key)), &|ws| {
            hour_weights(&input.calendar, ws, m.n_h, &p.tz, cfg)
        })
    } else {
        Vec::new()
    };
    let acc = backtest::accuracy(&bpts, hy);
    let exp_err = backtest::expected_error(&acc, x_h);

    // ---- forecast
    let usable = !m.tl.samples.is_empty() || m.hourly.local.iter().any(|v| *v > 0.0);
    let mut rng = Rng::new(mix_seed(cfg.seed, str_hash(&m.key)));
    // method "parent": a scoped meter without enough history of its own
    let par = parent.filter(|(pi, pl)| {
        m.long
            && cands.len() < 2
            && p.meters[*pi].wins.first().is_some_and(|w| w.start == start)
            && (pl.out.forecast.method == "analog" || pl.out.forecast.method == "linear")
    });
    let k_par = par.map(|(pi, _)| {
        let s = m.share.filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0);
        scoped_share(&p.meters[pi], &m.mask).unwrap_or(s) / s
    });
    let fx = forecast::fixed(&cands, &st, true);
    let (method, mcr, weights, n_eff): (&str, Mc, Vec<f64>, f64) = if let (Some((_, pl)), Some(k)) = (par, k_par) {
        let r = forecast::from_parent(&pl.mc, pl.u, est, k, x_h, w_h);
        ("parent", r, pl.weights.clone(), pl.out.forecast.n_eff)
    } else if !usable {
        ("none", none_mc(&st), Vec::new(), 0.0)
    } else if !m.long {
        ("linear", forecast::linear(&st), Vec::new(), 0.0)
    } else if cands.len() >= 2 {
        let (w, n_eff) = forecast::weights(&fx, hy);
        let r = forecast::analog(&fx, &w, n_eff, &st, hy, draws, &mut rng);
        ("analog", r, w, n_eff)
    } else if cands.len() == 1 {
        let lin = forecast::linear(&st);
        let an = est + fx.r[0].at(1.0);
        let p50 = (lin.p50 + an) / 2.0;
        let k = 1.0 + 0.6 * (1.0 - ef).max(0.0).sqrt();
        let p10 = (p50 - (lin.p50 - lin.p10)).max(est);
        let p90 = p50 + (lin.p90 - lin.p50);
        let mut r = Mc { p10, p50, p90, p_hit: forecast::lognormal_hit(est, p50 - est, k), ..Default::default() };
        r.p_block = forecast::linear_block(&st, p50 - est, k);
        r.hit_p50 = forecast::linear_hit(&st, p50);
        r.hit_p10 = forecast::linear_hit(&st, p90);
        r.fan = forecast::linear_fan(&st, p10, p50, p90);
        ("linear", r, vec![1.0], 1.0)
    } else if x_h >= 6.0 {
        ("linear", forecast::linear(&st), Vec::new(), 0.0)
    } else {
        ("none", none_mc(&st), Vec::new(), 0.0)
    };
    let p10 = fin(mcr.p10).max(est);
    let p50 = fin(mcr.p50).max(p10);
    let p90 = fin(mcr.p90).max(p50);
    let p_hit = clampf(mcr.p_hit, 0.0, 1.0);
    let p_block = clampf(mcr.p_block, 0.0, p_hit);
    // analogs behind the pace profile and the typical curve: the parent's for method "parent"
    let (cand_meter, cand_idx) = match par {
        Some((pi, pl)) => (pi, pl.cand_idx.clone()),
        None => (mi, cand_idx),
    };
    let typ_scale = k_par.filter(|_| par.is_some()).unwrap_or(1.0);
    let pcands: Vec<Cand> = cand_idx.iter().map(|&k| Cand { w: &p.meters[cand_meter].wins[k], age: k as f64 }).collect();
    let capped_w: f64 = cands.iter().zip(&weights).filter(|(c, _)| c.w.capped).map(|(_, w)| *w).sum();
    let mut conf = if method != "analog" || n_eff < 3.0 || exp_err.is_some_and(|e| e > 15.0) || stale {
        "low"
    } else if n_eff >= 6.0 && exp_err.is_some_and(|e| e <= 6.0) {
        "high"
    } else {
        "medium"
    };
    if method == "analog" && capped_w > 1.0 / 3.0 {
        warn.push(tr!(
            "{} : plus d'un tiers du poids repose sur des semaines plafonnées à 100 % (leur vraie demande est plus haute) ; prévision prudente",
            "{}: more than a third of the weight rests on weeks capped at 100% (their real demand is higher); cautious forecast",
            m.label
        ));
        if conf == "high" {
            conf = "medium";
        }
    }
    let to_ts = |h: f64| start + (h * 3600.0).round() as i64;
    let forecast = Forecast {
        method: method.into(),
        p10: r2(p10),
        p50: r2(p50),
        p90: r2(p90),
        p_hit: r3(p_hit),
        p_block: r3(p_block),
        outcome: forecast::outcome(method, est, p_hit, p_block, w_h - x_h, w_h).into(),
        // A date for "100 % reached" only when it is more likely than not: with a 40 % risk the
        // median of the draws that hit is not when the meter will reach 100.
        hit_ts_p50: if p_hit >= 0.5 { mcr.hit_p50.map(to_ts) } else { None },
        hit_ts_p10: if p_hit >= 0.15 { mcr.hit_p10.map(to_ts) } else { None },
        waste_pts_p50: r2((100.0 - p50).max(0.0)),
        n_analogs: if par.is_some() { 0 } else { cands.len() as u32 },
        n_eff: r2(n_eff),
        confidence: conf.into(),
        expected_abs_error: exp_err,
    };

    // ---- pace
    let next_roll = p.tz.next_rollover(now, cfg.day_start_hour);
    let has_sessions = p.us.sh.iter().any(|v| *v > 0.0);
    // start of today for the plan: the day rollover, or the last reset when it is later
    let today_t0 = day_start.max(last_reset).min(now);
    let u_day_start = (est - spent_in_window_today).max(0.0);
    // A weekly limit reset the user plans to use on a day of this window (the earliest one):
    // valid while that day is not over and the reset has not expired by then.
    let planned_reset: Option<i64> = input
        .grants
        .iter()
        .filter(|g| m.weekly && !g.kind.trim().to_ascii_lowercase().starts_with("scoped:"))
        .filter_map(|g| g.planned_at.map(|t| (t, g.expires_at.filter(|x| *x > 0))))
        .filter(|(t, x)| *t < end && p.tz.next_rollover(*t, cfg.day_start_hour) > now && x.is_none_or(|x| x > (*t).max(now)))
        .map(|(t, _)| t)
        .min();
    let reset_h = planned_reset.map(|t| (t - start) as f64 / 3600.0);
    let pin = PaceIn {
        cands: &pcands,
        weights: &weights,
        n_h: m.n_h,
        x_h,
        target,
        u: est,
        p50,
        day_end_h: (next_roll.min(end) - start) as f64 / 3600.0,
        today_spent: spent_in_window_today,
        has_sessions,
        long: p.long.as_ref().filter(|_| m.weekly).map(|l| {
            (0..m.n_h)
                .map(|j| clock.idx(start + j as i64 * HOUR).map(|i| l[(clock.how[i] as usize).min(167)]).unwrap_or(0.0))
                .collect()
        }),
        hw: &hw,
        day_start_h: (today_t0 - start) as f64 / 3600.0,
        u_day_start,
        reset_h,
        base_h: (last_reset - start).max(0) as f64 / 3600.0,
    };
    let po = pace::pace(&pin);
    let budget = pace::Budget { a0: &po.a0, target, reset_h };
    // What the user can consume in a week when pushing (the capacity behind the worth of a
    // limit reset): the record day of the history, scaled by the share of the weekly rhythm
    // that its busiest day carries; never under the largest week observed. A week capped at
    // 100 hides its demand, a day seldom does.
    let max_week = m.wins.iter().skip(1).filter(|w| w.complete).map(|w| w.demand).fold(100.0, f64::max);
    let max_day = m.wins.iter().flat_map(|w| w.daily.iter().copied()).fold(0.0, f64::max);
    let max_share = (0..m.n_h.div_ceil(24)).map(|d| pace::at(&po.a0n, 24.0 * (d + 1) as f64) - pace::at(&po.a0n, 24.0 * d as f64)).fold(0.0, f64::max);
    let c_week = clampf(if max_share > 1e-6 { max_day / max_share } else { 0.0 }, max_week, 300.0);

    // ---- series
    let mut actual: Vec<[f64; 2]> = Vec::new();
    if let Some(seg) = m.tl.segments.iter().rev().find(|s| s.start <= now) {
        if seg.known_start && seg.start >= start && seg.samples.first().is_some_and(|s| s.0 > seg.start) {
            actual.push([seg.start as f64, 0.0]);
        }
    }
    let raw: Vec<[f64; 2]> =
        m.tl.samples.iter().filter(|s| s.ts >= start && s.ts <= now).map(|s| [s.ts as f64, r2(s.pct)]).collect();
    if raw.first().is_some_and(|f| actual.first().is_some_and(|a| a[0] >= f[0])) {
        actual.clear();
    }
    actual.extend(raw);
    if actual.len() > 400 {
        let step = actual.len().div_ceil(400);
        let lastp = actual[actual.len() - 1];
        let mut ds: Vec<[f64; 2]> = actual.iter().step_by(step).copied().collect();
        if ds.last() != Some(&lastp) {
            if ds.len() >= 400 {
                ds.pop();
            }
            ds.push(lastp);
        }
        actual = ds;
    }
    let hts = |j: usize| (start + j as i64 * HOUR).min(end) as f64;
    let ideal: Vec<[f64; 2]> = po.ideal.iter().enumerate().map(|(j, v)| [hts(j), r2(*v)]).collect();
    let mut typical: Vec<[f64; 2]> = Vec::new();
    if !pcands.is_empty() {
        let mut prev = 0.0f64;
        for j in 0..=m.n_h {
            let pairs: Vec<(f64, f64)> =
                pcands.iter().zip(&weights).map(|(c, w)| (c.w.cum_a[j.min(c.w.cum_a.len() - 1)] * typ_scale, *w)).collect();
            let v = wquantile(&pairs, 0.5).max(prev);
            prev = v;
            typical.push([hts(j), r2(v)]);
        }
    }
    let fan: Vec<[f64; 4]> =
        mcr.fan.iter().map(|r| [to_ts(r[0]).min(end) as f64, r2(r[1].max(est)), r2(r[2].max(est)), r2(r[3].max(est))]).collect();
    let mut fan = fan;
    forecast::tidy_fan(&mut fan, r2(est));
    let hourly: Vec<[f64; 3]> = (0..x_h.ceil() as usize)
        .filter(|j| *j < cur.pts.len())
        .map(|j| [hts(j), r3((cur.pts[j] - cur.nl[j]).max(0.0)), r3(cur.nl[j])])
        .collect();
    let mut split: Vec<FamilyShare> = Vec::new();
    for (f, name) in p.us.fams.iter().enumerate() {
        if m.mask[f] && (cur.fam_pts[f] > 0.0 || cur.cost_fam[f] > 0.0) {
            split.push(FamilyShare { family: name.clone(), pts: r2(cur.fam_pts[f]), cost_usd: r2(cur.cost_fam[f]) });
        }
    }
    split.push(FamilyShare { family: "non_local".into(), pts: r2(cur.nl_pts), cost_usd: 0.0 });

    // ---- day-by-day plan (section 7.2)
    let used_resets: Vec<(i64, f64, f64)> =
        m.tl.events.iter().filter(|e| !e.scheduled && e.ts > start + 1800 && e.ts <= now).map(|e| (e.ts, e.from, e.to)).collect();
    let mut pace_out = po.pace.clone();
    let days_rem = ((end - now).max(0) as f64 / 86_400.0).max(0.0);
    pace_out.days_remaining = r3(days_rem);
    // per normal day: with day modes the days left are counted in weighted hours (6.10)
    let days_w = if hw.neutral() { days_rem } else { hw.between(x_h, w_h) / 24.0 };
    // with a reset planned ahead: what is left before it, plus the fresh allowance after it
    pace_out.max_pts_per_day = r2(budget.spend(x_h, m.n_h as f64, est) / days_w.max(1.0 / 24.0));
    pace_out.runway_days_usual = forecast.hit_ts_p50.map(|t| r3(((t - now).max(0) as f64) / 86_400.0));
    // Pace of the last 24 hours, counted inside the current window only: nothing during the
    // first day after a reset (a burst right after it, or the previous week's fill-up, would
    // say nothing about the days to come).
    pace_out.runway_days_recent = if est >= 100.0 {
        Some(0.0)
    } else if now - last_reset >= DAY && last24 > 1e-9 {
        let d = (100.0 - est) / last24;
        if now as f64 + d * 86_400.0 <= end as f64 {
            Some(r3(d))
        } else {
            None
        }
    } else {
        None
    };
    let days = if m.long {
        day_plan(DayIn {
            tz: &p.tz,
            day_start_hour: cfg.day_start_hour,
            start,
            end,
            now,
            target,
            u: est,
            a0: &po.a0,
            a0n: &po.a0n,
            fan: &fan,
            pace: &pace_out,
            cumd: &cumd,
            cal: &input.calendar,
            t0: today_t0,
            u0: u_day_start,
            budget: &budget,
            planned_reset,
            c_week,
            used: &used_resets,
        })
    } else {
        Vec::new()
    };
    let out = MeterOutput {
        key: m.key.clone(),
        label: m.label.clone(),
        window_start: start,
        window_end: end,
        elapsed_frac: r3(ef),
        used_pct: r2(used),
        used_pct_est: r2(est),
        demand_so_far: r2(d),
        last_reset_ts: last_reset,
        estimated: !observed,
        last_sample_ts: last.map(|s| s.ts).unwrap_or(0),
        stale,
        burn: Burn {
            pts_per_h_15m: r2(rate15),
            pts_per_h_60m: r2(rate60),
            pts_today: r2(pts_today),
            pts_last_24h: r2(last24),
            naive_hit_ts,
        },
        forecast,
        pace: pace_out,
        series: Series { actual, ideal, typical, fan, hourly },
        split,
        days,
        resets: m
            .tl
            .events
            .iter()
            .filter(|e| !e.scheduled && e.ts > start + 1800 && e.ts <= now)
            .map(|e| ResetEvent {
                ts: e.ts,
                from_pct: r2(e.from),
                to_pct: r2(e.to),
                given_back_pts: r2((e.from - e.to).max(0.0)),
                kind: if !e.full {
                    "scoped_reset"
                } else if input.plan_changes.iter().any(|t| (t - e.ts).abs() <= DAY) {
                    "plan_change"
                } else {
                    "limit_reset"
                }
                .into(),
            })
            .collect(),
    };
    Live { out, u: est, mc: mcr, cand_idx, weights, a0: po.a0, c_week, x_h, observed, acc }
}

struct DayIn<'a> {
    tz: &'a Tz,
    day_start_hour: u8,
    start: i64,
    end: i64,
    now: i64,
    target: f64,
    u: f64,
    a0: &'a [f64],
    /// Neutral cumulative profile (no day modes): the plan of past days.
    a0n: &'a [f64],
    fan: &'a [[f64; 4]],
    pace: &'a Pace,
    cumd: &'a dyn Fn(i64) -> f64,
    cal: &'a [CalendarSpan],
    /// Start of today for the plan (day rollover or later reset) and the meter value then.
    t0: i64,
    u0: f64,
    /// What can be spent between two instants (with the planned weekly reset, if any).
    budget: &'a pace::Budget<'a>,
    /// Start of the day on which the user plans to use a weekly limit reset.
    planned_reset: Option<i64>,
    c_week: f64,
    /// Limit resets already used in the window: time, meter before and after.
    used: &'a [(i64, f64, f64)],
}

/// Median meter value at `t` from the fan (U before now).
fn fan_p50(fan: &[[f64; 4]], t: i64, u: f64) -> f64 {
    let t = t as f64;
    match fan.iter().position(|r| r[0] >= t) {
        None => fan.last().map(|r| r[2]).unwrap_or(u),
        Some(0) => fan[0][2],
        Some(i) => {
            let (a, b) = (fan[i - 1], fan[i]);
            a[2] + (b[2] - a[2]) * sdiv(t - a[0], b[0] - a[0])
        }
    }
}

/// One entry per local day of the window (days roll over at `day_start_hour`).
fn day_plan(d: DayIn) -> Vec<DayPlan> {
    let hours = |t: i64| (t - d.start) as f64 / 3600.0;
    // the plan from now, and the same plan as it stood at the start of today
    let (xh, t0h) = (hours(d.now), hours(d.t0));
    let base = (d.cumd)(d.start);
    // The meter at a past moment: what was consumed since the start, minus what the resets used
    // by then gave back.
    let meter_at = |t: i64| {
        let back: f64 = d.used.iter().filter(|r| r.0 <= t).map(|r| (r.1 - r.2).max(0.0)).sum();
        clampf((d.cumd)(t) - base - back, 0.0, 100.0)
    };
    let last_used = d.used.iter().map(|r| r.0).max();
    let neutral = pace::Budget { a0: d.a0n, target: d.target, reset_h: None };
    let mut out = Vec::new();
    let mut s0 = d.start;
    let mut guard = 0;
    while s0 < d.end && guard < 64 {
        guard += 1;
        let s1 = d.tz.next_rollover(s0, d.day_start_hour).min(d.end).max(s0 + 60);
        let s1 = s1.min(d.end);
        let when = if s1 <= d.now {
            "past"
        } else if s0 <= d.now {
            "today"
        } else {
            "future"
        };
        // Past days: what could be spent that morning, like today's budget, but at the neutral
        // rhythm (marking a day from today on must not move them). A reset used that day gave
        // back everything spent before it, then opened a new allowance.
        let reset_used = d.used.iter().any(|r| r.0 >= s0 && r.0 < s1);
        let past = || {
            let (mut from, mut u, mut b) = (s0, meter_at(s0), 0.0);
            for r in d.used.iter().filter(|r| r.0 >= s0 && r.0 < s1) {
                b += (100.0 - u).max(0.0);
                (from, u) = (r.0, r.2);
            }
            let rest = neutral.spend(hours(from), hours(s1), u);
            (b + rest, u + rest)
        };
        let (past_budget, past_end) = if when == "past" { past() } else { (0.0, 0.0) };
        let actual = if when == "future" { 0.0 } else { ((d.cumd)(s1.min(d.now)) - (d.cumd)(s0)).max(0.0) };
        let (h0, h1) = (hours(s0), hours(s1));
        let budget = match when {
            "past" => past_budget,
            "today" => d.pace.today_spent_pts + d.pace.today_budget_pts,
            _ => (d.budget.spend(xh, h1, d.u) - d.budget.spend(xh, h0, d.u)).max(0.0),
        };
        let planned = match when {
            "past" => budget,
            "today" => d.pace.today_planned_pts,
            _ => (d.budget.spend(t0h, h1, d.u0) - d.budget.spend(t0h, h0, d.u0)).max(0.0),
        };
        // the meter at the end of the day when the budgets are followed: it restarts from zero
        // at a planned reset
        let end_pct_budget = match when {
            "past" => past_end,
            _ => d.budget.meter(xh, h1, d.u),
        };
        let (e_exp, end_exp) = match when {
            "past" => (0.0, meter_at(s1)),
            _ => {
                let from = s0.max(d.now);
                let v1 = fan_p50(d.fan, s1, d.u);
                ((v1 - fan_p50(d.fan, from, d.u)).max(0.0), v1)
            }
        };
        // past days against their budget, unless a reset wiped them since; today against what was
        // planned at its start (this window's points only), and never "under" before the day is over
        let status = match when {
            "future" => "",
            "today" => {
                if d.pace.today_spent_pts > 1.15 * planned + 1.0 {
                    "over"
                } else {
                    "ok"
                }
            }
            _ if last_used.is_some_and(|r| s1 <= r) => "ok",
            _ => {
                if actual > 1.15 * budget + 1.0 {
                    "over"
                } else if actual < 0.6 * budget - 1.0 && day_mode(d.cal, s0, s1) != "away" {
                    "under"
                } else {
                    "ok"
                }
            }
        };
        let l = d.tz.local(d.tz.rollover_before(s0, d.day_start_hour));
        out.push(DayPlan {
            start: s0,
            end: s1,
            label: fmt_fr::day_label(l.wd, l.mday),
            when: when.into(),
            mode: day_mode(d.cal, s0, s1).into(),
            actual_pts: r2(actual),
            budget_pts: r2(budget),
            planned_pts: r2(planned),
            expected_pts: r2(e_exp),
            end_pct_budget: r2(end_pct_budget),
            end_pct_expected: r2(end_exp),
            status: status.into(),
            reset_used,
            planned_reset: d.planned_reset.is_some_and(|t| t >= s0 && t < s1) && when != "past",
            reset_gain_pts: if when == "past" { 0.0 } else { r2(grants::weekly_gain_day(d.a0, xh, d.u, d.c_week, h0, h1).gain) },
        });
        s0 = s1;
    }
    out
}

fn none_mc(st: &State) -> Mc {
    Mc {
        p10: st.u,
        p50: st.u,
        p90: st.u,
        p_hit: if st.u >= 100.0 { 1.0 } else { 0.0 },
        p_block: if st.u >= 100.0 && st.w_h - st.x_h > forecast::late_h(st.w_h) { 1.0 } else { 0.0 },
        fan: vec![[st.x_h, st.u, st.u, st.u], [st.w_h, st.u, st.u, st.u]],
        ..Default::default()
    }
}

fn window_summary(p: &Prepared, mi: usize, w: &Win, current: Regime) -> WindowSummary {
    let m = &p.meters[mi];
    let mut by_family: Vec<FamilyShare> = Vec::new();
    for (f, name) in p.us.fams.iter().enumerate() {
        if m.mask[f] && (w.fam_pts[f] > 0.0 || w.cost_fam[f] > 0.0) {
            by_family.push(FamilyShare { family: name.clone(), pts: r2(w.fam_pts[f]), cost_usd: r2(w.cost_fam[f]) });
        }
    }
    by_family.push(FamilyShare { family: "non_local".into(), pts: r2(w.nl_pts), cost_usd: 0.0 });
    let scoped: Vec<MeterValue> = p
        .meters
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != mi)
        .filter_map(|(_, o)| {
            o.wins
                .iter()
                .find(|x| (x.start - w.start).abs() < HOUR && x.has_samples)
                .map(|x| MeterValue { meter: o.key.clone(), pct: r2(x.demand) })
        })
        .collect();
    WindowSummary {
        start: w.start,
        end: w.end,
        complete: w.complete,
        final_pct: r2(w.demand),
        peak_pct: r2(w.peak),
        extra_resets: w.extra_resets,
        given_back_pts: r2(w.given_back),
        observed_frac: r3(w.observed_frac),
        estimated: w.observed_frac < 0.25,
        capped: w.capped,
        fillup_pts: r2(w.fillup),
        regime: if w.complete { w.regime.code() } else { current.code() }.into(),
        day_share: r3(w.day_share),
        cost_usd: r2(w.cost_fam.iter().sum()),
        non_local_pts: r2(w.nl_pts),
        by_family,
        session_hours: r2(w.session_hours),
        daily_pts: w.daily.iter().map(|v| r2(*v)).collect(),
        curve: w.curve.iter().map(|v| r2(*v)).collect(),
        scoped,
    }
}

pub(crate) fn run(input: &EngineInput) -> EngineOutput {
    let cfg = &input.config;
    let now = input.now;
    let hy = sanitize(cfg.tuned.clone().unwrap_or_default());
    let mut out = EngineOutput { generated_at: now, engine_version: crate::ENGINE_VERSION.into(), ..Default::default() };
    let mut p = prepare(input);
    let mut warn = std::mem::take(&mut p.warn);
    if input.meters.is_empty() {
        warn.push(trs!("Aucun compteur de quota fourni", "No quota meter provided").into());
    }
    // parents first: a scoped meter may be projected from its parent's forecast
    let mut slots: Vec<Option<Live>> = (0..p.meters.len()).map(|_| None).collect();
    for i in (0..p.meters.len()).filter(|i| p.meters[*i].parent.is_none()) {
        slots[i] = Some(live(&p, i, input, &hy, None, &mut warn));
    }
    for i in (0..p.meters.len()).filter(|i| p.meters[*i].parent.is_some()) {
        let pk = p.meters[i].parent.clone().unwrap_or_default();
        let pi = p.meters.iter().position(|x| x.key == pk && x.parent.is_none());
        let l = live(&p, i, input, &hy, pi.and_then(|pi| slots[pi].as_ref().map(|l| (pi, l))), &mut warn);
        slots[i] = Some(l);
    }
    let mut lives: Vec<Live> = slots.into_iter().flatten().collect();
    let target = 100.0 - clampf(cfg.safety_margin_pts, 0.0, 50.0);

    // ---- regime output
    let rf = &p.rfit;
    out.regime = RegimeOutput {
        current: p.post.current.code().into(),
        p_busy: r3(p.post.p_busy),
        label: p.post.current.label().into(),
        basis: p.post.basis.into(),
        clusters: None,
    };
    if let (true, Some(pi)) = (rf.two, p.primary) {
        let ws = &p.meters[pi].wins;
        let fin_of = |r: Regime| -> (f64, u32) {
            let v: Vec<f64> = ws.iter().filter(|w| w.complete && w.regime == r).map(|w| w.organic).collect();
            (mean(&v), v.len() as u32)
        };
        let (bm, nb) = fin_of(Regime::Busy);
        let (fm, nfr) = fin_of(Regime::Free);
        out.regime.clusters = Some(RegimeClusters {
            busy_day_share: r3(rf.c_busy),
            free_day_share: r3(rf.c_free),
            busy_mean_final: r2(bm),
            free_mean_final: r2(fm),
            n_busy: nb,
            n_free: nfr,
        });
    }

    // ---- modes
    let mi_ref = p.primary.or_else(|| p.meters.iter().position(|m| m.long));
    let mut mm: Vec<MeterM> = Vec::new();
    let order: Vec<usize> = mi_ref.into_iter().chain((0..p.meters.len()).filter(|i| Some(*i) != mi_ref)).collect();
    for &i in &order {
        let m = &p.meters[i];
        if !m.long {
            continue;
        }
        // a scoped meter without a reading of its own, on an account used mostly elsewhere
        let nl = m.parent.as_ref().and_then(|pk| p.meters.iter().find(|x| &x.key == pk)).map(|x| x.nl_share).unwrap_or(m.nl_share);
        let blind = !lives[i].observed && nl >= 0.3;
        mm.push(MeterM { key: &m.key, mask: &m.mask, beta: &m.fit.beta, target, u: lives[i].u, blind });
    }
    let (period_from, recent_from, p50, a0, x_h, win_start) = match mi_ref {
        Some(i) => {
            let m = &p.meters[i];
            (
                m.tl.anchor - 7 * m.w_s,
                m.tl.anchor - 4 * m.w_s,
                lives[i].out.forecast.p50,
                lives[i].a0.clone(),
                lives[i].x_h,
                m.wins[0].start,
            )
        }
        None => (now - 49 * DAY, now - 28 * DAY, 0.0, Vec::new(), 0.0, now),
    };
    // Any meter Cadence sees at risk of reaching 100: the advice must not suggest a costlier mode.
    let slow_down = order.iter().any(|&i| {
        p.meters[i].long
            && lives[i].observed
            && (matches!(lives[i].out.forecast.outcome.as_str(), "blocked" | "will_block" | "may_block")
                || lives[i].out.forecast.p50 > target)
    });
    let (modes_out, h_eq) = modes::modes(&ModesIn {
        meters: mm,
        fams: &p.us.fams,
        input,
        period_from,
        recent_from,
        now,
        p50,
        a0: &a0,
        x_h,
        win_start,
        slow_down,
    });
    out.modes = modes_out;
    // remaining work in equivalent session-hours, and the rate it allows on each meter (section 8)
    let has_rates = out.modes.rows.iter().any(|r| !r.rates.is_empty());
    for (i, l) in lives.iter_mut().enumerate() {
        if !p.meters[i].long {
            continue;
        }
        l.out.pace.expected_session_h_remaining = r2(h_eq);
        l.out.pace.needed_pts_per_session_h =
            if has_rates { Some(r3((target - l.u).max(0.0) / h_eq.max(0.5))) } else { None };
    }

    // ---- plan
    let value_30d: f64 = p
        .us
        .cost
        .iter()
        .map(|c| {
            let mut s = 0.0;
            p.clock.for_hours(now - 30 * DAY, now, |i, ov| s += c[i] * ov / p.clock.span[i].max(1.0));
            s
        })
        .sum();
    let empty: Vec<Win> = Vec::new();
    let pwins = p.primary.map(|i| &p.meters[i].wins).unwrap_or(&empty);
    let beta0 = p.primary.and_then(|i| if p.meters[i].fit.stage == "none" { None } else { p.meters[i].fit.pooled });
    out.plan = plan::advise(&PlanIn { wins: pwins, input, tz: &p.tz, value_usd_30d: value_30d, beta0 });

    // ---- advice
    let adv: Vec<MeterAdv> = p
        .meters
        .iter()
        .zip(&lives)
        .enumerate()
        .map(|(i, (m, l))| MeterAdv {
            key: &m.key,
            label: &m.label,
            observed: l.observed,
            weekly: m.weekly,
            primary: Some(i) == p.primary,
            u: l.u,
            target,
            end: l.out.window_end,
            forecast: &l.out.forecast,
            pace: &l.out.pace,
            days: &l.out.days,
            reset: l.out.resets.iter().rev().find(|r| r.kind != "plan_change"),
            // Use of a scoped meter also counts against its parent: what it can still take
            // before the reset is capped by the room the parent will leave (in this meter's points).
            room_cap: m.parent.as_ref().and_then(|pk| p.meters.iter().position(|x| &x.key == pk)).map(|j| {
                lives[j].out.forecast.waste_pts_p50.max(0.0) / m.share.filter(|s| *s > 0.0).unwrap_or(1.0)
            }),
        })
        .collect();
    out.advice = advice::advise(&adv, &out.modes, &p.tz, now, cfg.day_start_hour);

    // ---- limit resets held by the user
    let held: Vec<MeterG> = p
        .meters
        .iter()
        .zip(&lives)
        .enumerate()
        .map(|(i, (m, l))| MeterG {
            key: &m.key,
            parent: m.parent.as_deref(),
            share: m.share,
            weekly: m.weekly,
            primary: Some(i) == p.primary,
            observed: l.observed,
            u: l.u,
            end: l.out.window_end,
            target,
            forecast: &l.out.forecast,
            pace: &l.out.pace,
            fan: &l.out.series.fan,
            start: l.out.window_start,
            x_h: l.x_h,
            a0: &l.a0,
            c_week: l.c_week,
            days: &l.out.days,
        })
        .collect();
    out.resets = grants::advise(&held, &input.grants, &p.tz, now);
    grants::amend(&mut out.advice, &out.resets);

    // ---- windows, rates, accuracy
    if let Some(pi) = p.primary {
        out.windows = p.meters[pi].wins.iter().map(|w| window_summary(&p, pi, w, p.post.current)).collect();
        out.accuracy = lives[pi].acc.clone();
    } else {
        out.accuracy.note = trs!(
            "Pas de compteur hebdomadaire principal : précision non évaluée.",
            "No primary weekly meter: accuracy not assessed."
        )
        .into();
    }
    out.rates = p
        .meters
        .iter()
        .map(|m| {
            let fams: Vec<FamilyRate> = p
                .us
                .fams
                .iter()
                .enumerate()
                .filter(|(f, _)| m.mask[*f])
                .map(|(f, name)| FamilyRate { family: name.clone(), pts_per_usd: rd(m.fit.beta[f], 5), fitted: m.fit.fitted[f] })
                .collect();
            RateFit {
                meter: m.key.clone(),
                stage: m.fit.stage.clone(),
                pts_per_usd: fams,
                pooled_pts_per_usd: m.fit.pooled.map(|v| rd(v, 5)),
                blocks: m.fit.blocks,
                mape: m.fit.mape.map(r3),
                non_local_share: r3(m.nl_share),
            }
        })
        .collect();
    out.meters = lives.into_iter().map(|l| l.out).collect();
    out.warnings = warn;
    out
}

pub(crate) fn tune(input: &EngineInput) -> Option<Hyper> {
    let p = prepare(input);
    let pi = p.primary?;
    let m = &p.meters[pi];
    if !m.tl.anchored {
        return None;
    }
    let pts = backtest::points(&m.wins, &p.rfit, &input.calendar, m.w_s, p.hw, mix_seed(input.config.seed, str_hash(&m.key)), &|ws| {
        hour_weights(&input.calendar, ws, m.n_h, &p.tz, &input.config)
    });
    backtest::tune(&pts)
}
