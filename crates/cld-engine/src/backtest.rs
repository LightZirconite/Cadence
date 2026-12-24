//! Rolling-origin backtest and hyper-parameter tuning (spec section 10).
//!
//! Which windows are scored. A window is evaluable when its final demand is known: a reading
//! within `TAIL_GAP_H` of its end (what was consumed after the last reading is invisible). How
//! many of its hours are covered by readings does not matter for that: a machine that sleeps
//! half of the week still reads the meter at the end, and the sum of the points between two
//! readings is exact whatever happened in between. (The first rule asked for half of the hours
//! covered and scored none of the real weeks, measured at a third.) Windows capped at 100 (their
//! true demand is unknown) are not evaluated but still serve as analogs. A window with a limit
//! reset inside is scored after its last reset, on the meter that restarted: what happens to a
//! week after a reset is what the user looks at most, and nothing measured it before. The demand
//! known at a checkpoint only uses samples up to the checkpoint (plus the local estimate after
//! the last one). The target is the window's organic demand (see forecast.rs). `tune()` keeps the
//! default hyper-parameters unless a grid point improves the loss by at least 2 %, so that a
//! handful of windows cannot push the model to an extreme corner of the grid.
//!
//! Each checkpoint keeps the hyper-independent part of its forecast (`forecast::Fixed`), and the
//! grid search reuses the analog picked by each draw for a given pair (`sim_sigma`,
//! `recency_tau`): the whole grid costs little more than one evaluation per weight setting.

use crate::curve::Win;
use crate::forecast::{self, Cand, Fixed, HourW, State};
use crate::regime::{self, RegimeFit};
use crate::rng::{mix_seed, Rng};
use crate::types::*;
use crate::util::*;

pub(crate) const OFFSETS: [u32; 7] = [6, 24, 48, 72, 96, 120, 144];
const DRAWS: usize = 500;
/// A reading this close to the end of a window pins its final demand.
const TAIL_GAP_H: f64 = 6.0;

pub(crate) struct Point {
    pub k: usize,
    pub off: u32,
    pub st: State,
    pub fx: Fixed,
    pub actual: f64,
    pub lin: f64,
    pub typ: f64,
    pub uz: Vec<(f64, f64)>,
}

/// `day_modes(window start)` gives the hour weights the user had declared for that window.
pub(crate) fn points(
    wins: &[Win],
    fit: &RegimeFit,
    cal: &[CalendarSpan],
    w_s: i64,
    hw: usize,
    seed: u64,
    day_modes: &dyn Fn(i64) -> HourW,
) -> Vec<Point> {
    let w_h = w_s as f64 / 3600.0;
    let mut out = Vec::new();
    for i in 1..wins.len() {
        let w = &wins[i];
        if !w.complete || !w.has_samples || w.tail_gap_h > TAIL_GAP_H || w.capped {
            continue;
        }
        let earlier: Vec<usize> = ((i + 1)..wins.len())
            .filter(|&j| wins[j].complete && wins[j].observed_frac >= 0.25)
            .take(hw)
            .collect();
        if earlier.len() < 2 {
            continue;
        }
        let refs: Vec<&Win> = wins[i + 1..].iter().filter(|x| x.complete).collect();
        let typ = median(&earlier.iter().map(|&j| wins[j].organic).collect::<Vec<_>>());
        let cands: Vec<Cand> = earlier.iter().map(|&j| Cand { w: &wins[j], age: (j - i) as f64 }).collect();
        let modes = day_modes(w.start);
        for off in OFFSETS {
            let x_h = off as f64;
            if x_h >= w_h {
                continue;
            }
            // the end of a week is only known after its last limit reset
            if w.resets.iter().any(|r| r.0 > x_h) {
                continue;
            }
            let back = w.given_back_by(x_h);
            let t = w.start + off as i64 * 3600;
            let ef = x_h / w_h;
            let d = w.demand_known_at(t);
            let nd = ((off / 24) as usize).min(w.daily.len());
            let post = regime::posterior(fit, &refs, w, x_h, t, cal);
            let x_obs = w.samples.iter().rev().find(|s| s.0 <= t).map(|s| (s.0 - w.start) as f64 / 3600.0).unwrap_or(0.0);
            let j0 = off as usize;
            let pts_now: Vec<f64> = w.pts.iter().take(j0).copied().collect();
            let st = State {
                x_h,
                x_obs,
                w_h,
                u: (d - back).max(0.0),
                d,
                pts_now,
                daily_now: w.daily[..nd].to_vec(),
                ef,
                p_busy: post.p_busy,
                two: fit.two,
                cal_away: post.cal_away,
                hw: modes.clone(),
                budget_a: forecast::budgeting(&cands),
                away_loss: forecast::away_loss(&cands),
            };
            let mut rng = Rng::new(mix_seed(seed, (i as u64) << 16 | off as u64));
            let uz: Vec<(f64, f64)> = (0..DRAWS).map(|_| (rng.f64(), rng.normal())).collect();
            out.push(Point {
                k: i,
                off,
                fx: forecast::fixed(&cands, &st, false),
                st,
                actual: (w.organic - back).max(0.0),
                lin: sdiv(d, ef) - back,
                typ: typ.max(d) - back,
                uz,
            });
        }
    }
    out
}

pub(crate) fn predict(points: &[Point], hy: &Hyper) -> Vec<(f64, f64, f64)> {
    let mut buf = Vec::new();
    points
        .iter()
        .map(|p| {
            let mut pk = forecast::picks(&p.fx, hy, &p.uz);
            forecast::quick(&p.fx, &mut pk, &p.st, hy, &p.uz, &mut buf)
        })
        .collect()
}

pub(crate) fn evaluated(points: &[Point]) -> usize {
    let mut ks: Vec<usize> = points.iter().map(|p| p.k).collect();
    ks.sort_unstable();
    ks.dedup();
    ks.len()
}

pub(crate) fn accuracy(points: &[Point], hy: &Hyper) -> Accuracy {
    let preds = predict(points, hy);
    let ev = evaluated(points);
    let mut acc = Accuracy { evaluated_windows: ev as u32, ..Default::default() };
    for off in OFFSETS {
        let idx: Vec<usize> = (0..points.len()).filter(|&i| points[i].off == off).collect();
        if idx.is_empty() {
            continue;
        }
        let n = idx.len() as f64;
        let e = |f: &dyn Fn(usize) -> f64| idx.iter().map(|&i| f(i)).sum::<f64>() / n;
        acc.rows.push(AccuracyRow {
            offset_h: off,
            mae: r2(e(&|i| (preds[i].1 - points[i].actual).abs())),
            bias: r2(e(&|i| preds[i].1 - points[i].actual)),
            coverage_80: r3(e(&|i| {
                if points[i].actual >= preds[i].0 - 1e-9 && points[i].actual <= preds[i].2 + 1e-9 {
                    1.0
                } else {
                    0.0
                }
            })),
            mae_linear: r2(e(&|i| (points[i].lin - points[i].actual).abs())),
            mae_typical: r2(e(&|i| (points[i].typ - points[i].actual).abs())),
            n: idx.len() as u32,
        });
    }
    acc.skill_vs_linear =
        acc.rows.iter().find(|r| r.offset_h == 72 && r.mae > 0.0).map(|r| r3(r.mae_linear / r.mae));
    acc.note = if ev == 0 {
        trs!(
            "Pas encore assez d'historique pour mesurer la précision : il faut des semaines complètes dont la fin a été mesurée, précédées d'au moins deux autres.",
            "Not enough history yet to measure accuracy: it takes full weeks whose end was measured, preceded by at least two others."
        )
        .into()
    } else {
        tr!(
            "Évaluation glissante sur {ev} semaine(s) passée(s), comparée à la demande hors remplissage final volontaire.",
            "Rolling evaluation over {ev} past week(s), compared with demand excluding deliberate end-of-week filling."
        )
    };
    acc
}

/// MAE of p50 interpolated at `x_h` hours; None with fewer than 3 evaluated windows.
pub(crate) fn expected_error(acc: &Accuracy, x_h: f64) -> Option<f64> {
    if acc.evaluated_windows < 3 || acc.rows.is_empty() {
        return None;
    }
    let r = &acc.rows;
    if x_h <= r[0].offset_h as f64 {
        return Some(r[0].mae);
    }
    for q in r.windows(2) {
        let (a, b) = (q[0].offset_h as f64, q[1].offset_h as f64);
        if x_h <= b {
            let t = (x_h - a) / (b - a).max(1e-9);
            return Some(r2(q[0].mae + t * (q[1].mae - q[0].mae)));
        }
    }
    Some(r[r.len() - 1].mae)
}

fn pinball(points: &[Point], preds: &[(f64, f64, f64)]) -> f64 {
    let pl = |y: f64, q: f64, t: f64| if y >= q { t * (y - q) } else { (1.0 - t) * (q - y) };
    let s: f64 = points
        .iter()
        .zip(preds)
        .map(|(p, (a, b, c))| pl(p.actual, *a, 0.1) + pl(p.actual, *b, 0.5) + pl(p.actual, *c, 0.9))
        .sum();
    sdiv(s, (3 * points.len()) as f64)
}

pub(crate) const KAPPAS: [f64; 5] = [5.0, 10.0, 15.0, 25.0, 40.0];
pub(crate) const SIM_SIGMAS: [f64; 3] = [0.6, 1.0, 1.6];
pub(crate) const NOISE_SCALES: [f64; 3] = [0.6, 1.0, 1.5];
pub(crate) const RECENCY_TAUS: [f64; 3] = [6.0, 10.0, 20.0];
/// Neutral first: at equal loss the model infers nothing from the intensity so far.
pub(crate) const ETAS: [f64; 6] = [0.0, -0.6, -0.3, 0.3, 0.6, 1.0];

pub(crate) fn tune(points: &[Point]) -> Option<Hyper> {
    if evaluated(points) < 5 {
        return None;
    }
    let def = Hyper::default();
    let base = pinball(points, &predict(points, &def));
    let mut best = (base, def.clone());
    let mut buf = Vec::new();
    let mut preds = vec![(0.0, 0.0, 0.0); points.len()];
    for sim_sigma in SIM_SIGMAS {
        for recency_tau in RECENCY_TAUS {
            // the weights, and so the analog picked by each draw, only depend on these two
            let wh = Hyper { sim_sigma, recency_tau, ..def.clone() };
            let mut pks: Vec<forecast::Picks> = points.iter().map(|p| forecast::picks(&p.fx, &wh, &p.uz)).collect();
            for eta in ETAS {
                // kappa only acts through eta: one value is enough when eta is 0
                let kappas: &[f64] = if eta == 0.0 { std::slice::from_ref(&def.kappa) } else { &KAPPAS };
                for &kappa in kappas {
                    for noise_scale in NOISE_SCALES {
                        let hy = Hyper { kappa, sim_sigma, recency_tau, noise_scale, eta };
                        for (i, p) in points.iter().enumerate() {
                            preds[i] = forecast::quick(&p.fx, &mut pks[i], &p.st, &hy, &p.uz, &mut buf);
                        }
                        let l = pinball(points, &preds);
                        if l < best.0 - 1e-12 {
                            best = (l, hy);
                        }
                    }
                }
            }
        }
    }
    if best.0 <= base * 0.98 {
        Some(best.1)
    } else {
        Some(def)
    }
}
