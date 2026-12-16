//! Busy / free weeks (spec section 5).

use crate::curve::Win;
use crate::types::CalendarSpan;
use crate::util::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Regime {
    Busy,
    Free,
    Normal,
    Away,
}

impl Regime {
    pub fn code(self) -> &'static str {
        match self {
            Regime::Busy => "busy",
            Regime::Free => "free",
            Regime::Normal => "normal",
            Regime::Away => "away",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Regime::Busy => trs!("Semaine de cours", "School week"),
            Regime::Free => trs!("Vacances", "Holiday"),
            Regime::Normal => trs!("Semaine normale", "Normal week"),
            Regime::Away => trs!("Absence", "Away"),
        }
    }

    fn from_code(s: &str) -> Option<Regime> {
        match s.trim().to_ascii_lowercase().as_str() {
            "busy" => Some(Regime::Busy),
            "free" => Some(Regime::Free),
            "away" => Some(Regime::Away),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct RegimeFit {
    /// Two regimes are in use (detected clusters or calendar labels of both kinds).
    pub two: bool,
    pub detected: bool,
    pub c_busy: f64,
    pub c_free: f64,
}

/// Calendar span covering more than half of [start, end). Spans of the day modes that are no
/// week-level regime ("intense") never label a window.
fn calendar_label(cal: &[CalendarSpan], start: i64, end: i64) -> Option<Regime> {
    let len = (end - start).max(1);
    cal.iter()
        .filter(|c| overlap(c.start_ts, c.end_ts, start, end) * 2 > len)
        .find_map(|c| Regime::from_code(&c.regime))
}

/// Cluster complete windows and label every window (complete ones only; index 0 is skipped).
pub(crate) fn fit_and_label(wins: &mut [Win], cal: &[CalendarSpan]) -> RegimeFit {
    let elig: Vec<f64> =
        wins.iter().filter(|w| w.complete && w.observed_frac >= 0.5).map(|w| w.day_share).collect();
    let mut fit = RegimeFit::default();
    if elig.len() >= 6 {
        let mut c1 = elig.iter().copied().fold(f64::INFINITY, f64::min);
        let mut c2 = elig.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        for _ in 0..100 {
            let (mut s1, mut n1, mut s2, mut n2) = (0.0, 0.0, 0.0, 0.0);
            for v in &elig {
                if (v - c1).abs() <= (v - c2).abs() {
                    s1 += v;
                    n1 += 1.0;
                } else {
                    s2 += v;
                    n2 += 1.0;
                }
            }
            let nc1 = if n1 > 0.0 { s1 / n1 } else { c1 };
            let nc2 = if n2 > 0.0 { s2 / n2 } else { c2 };
            if (nc1 - c1).abs() < 1e-12 && (nc2 - c2).abs() < 1e-12 {
                break;
            }
            c1 = nc1;
            c2 = nc2;
        }
        if (c2 - c1).abs() >= 0.12 {
            fit.detected = true;
            fit.c_busy = c1.min(c2);
            fit.c_free = c1.max(c2);
        }
    }
    for w in wins.iter_mut() {
        if !w.complete {
            continue;
        }
        let mut r = if fit.detected {
            if (w.day_share - fit.c_busy).abs() <= (w.day_share - fit.c_free).abs() {
                Regime::Busy
            } else {
                Regime::Free
            }
        } else {
            Regime::Normal
        };
        if w.has_samples && w.observed_frac >= 0.25 && w.demand < 1.0 {
            r = Regime::Away;
        }
        if let Some(c) = calendar_label(cal, w.start, w.end) {
            r = c;
        }
        w.regime = r;
    }
    let nb = wins.iter().filter(|w| w.complete && w.regime == Regime::Busy).count();
    let nf = wins.iter().filter(|w| w.complete && w.regime == Regime::Free).count();
    fit.two = fit.detected || (nb > 0 && nf > 0);
    if fit.two && !fit.detected {
        let ds = |r: Regime| {
            let v: Vec<f64> = wins.iter().filter(|w| w.complete && w.regime == r).map(|w| w.day_share).collect();
            mean(&v)
        };
        fit.c_busy = ds(Regime::Busy);
        fit.c_free = ds(Regime::Free);
    }
    fit
}

#[derive(Clone, Debug)]
pub(crate) struct Post {
    pub p_busy: f64,
    pub basis: &'static str,
    pub current: Regime,
    pub cal_away: bool,
}

/// Posterior regime of the window `cur` at elapsed hours `x_h` (time `t`), given the complete
/// reference windows `refs` (newest first, the window itself excluded).
pub(crate) fn posterior(fit: &RegimeFit, refs: &[&Win], cur: &Win, x_h: f64, t: i64, cal: &[CalendarSpan]) -> Post {
    // A busy or free span covering `t` sets the regime. An away span only does when it covers
    // more than half of the window: shorter ones are day modes, handled hour by hour (6.10).
    let len = (cur.end - cur.start).max(1);
    let forced = cal.iter().filter(|c| c.start_ts <= t && t < c.end_ts).find_map(|c| {
        Regime::from_code(&c.regime).filter(|r| *r != Regime::Away || overlap(c.start_ts, c.end_ts, cur.start, cur.end) * 2 > len)
    });
    if let Some(r) = forced {
        return match r {
            Regime::Busy => Post { p_busy: 0.97, basis: "calendar", current: Regime::Busy, cal_away: false },
            Regime::Free => Post { p_busy: 0.03, basis: "calendar", current: Regime::Free, cal_away: false },
            _ => Post { p_busy: 0.5, basis: "calendar", current: Regime::Away, cal_away: true },
        };
    }
    if !fit.two {
        return Post { p_busy: 0.5, basis: "single", current: Regime::Normal, cal_away: false };
    }
    let last8: Vec<&&Win> = refs.iter().take(8).collect();
    let nb = last8.iter().filter(|w| w.regime == Regime::Busy).count() as f64;
    let nf = last8.iter().filter(|w| w.regime == Regime::Free).count() as f64;
    let prior = (nb + 1.0) / (nb + nf + 2.0);
    let label = |p: f64| if p >= 0.5 { Regime::Busy } else { Regime::Free };
    let jf = (x_h.max(0.0).floor() as usize).min(cur.pts.len());
    let hours: Vec<usize> = (0..jf).filter(|&j| cur.busy_h.get(j).copied().unwrap_or(false)).collect();
    if hours.is_empty() {
        return Post { p_busy: prior, basis: "prior", current: label(prior), cal_away: false };
    }
    let obs: f64 = hours.iter().map(|&j| cur.pts[j]).sum();
    let ll = |r: Regime| -> Option<f64> {
        let v: Vec<f64> = refs
            .iter()
            .filter(|w| w.regime == r)
            .take(26)
            .map(|w| hours.iter().map(|&j| w.pts.get(j).copied().unwrap_or(0.0)).sum())
            .collect();
        if v.is_empty() {
            return None;
        }
        let m = mean(&v);
        let sd = if v.len() >= 2 {
            (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (v.len() - 1) as f64).sqrt()
        } else {
            0.5 * m
        };
        let sd = sd.max(1.0);
        Some(-0.5 * ((obs - m) / sd).powi(2) - sd.ln())
    };
    match (ll(Regime::Busy), ll(Regime::Free)) {
        (Some(lb), Some(lf)) => {
            let pr = clampf(prior, 1e-6, 1.0 - 1e-6);
            let logit = (pr / (1.0 - pr)).ln() + lb - lf;
            let p = clampf(1.0 / (1.0 + (-logit).exp()), 0.01, 0.99);
            Post { p_busy: p, basis: "detected", current: label(p), cal_away: false }
        }
        _ => Post { p_busy: prior, basis: "prior", current: label(prior), cal_away: false },
    }
}
