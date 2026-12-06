//! Exchange rate tokens -> points (spec section 3): one-sided robust pooled fit, then an optional
//! ridge-regularised non-negative per-family fit accepted only on leave-one-day-out evidence.

use crate::curve::Block;
use crate::util::*;

#[derive(Clone, Debug)]
pub(crate) struct Fit {
    /// "per_family" | "pooled" | "prior" | "none".
    pub stage: String,
    pub beta: Vec<f64>,
    pub fitted: Vec<bool>,
    pub pooled: Option<f64>,
    pub blocks: u32,
    pub mape: Option<f64>,
}

impl Fit {
    pub fn none(nf: usize) -> Fit {
        Fit { stage: "none".into(), beta: vec![0.0; nf], fitted: vec![false; nf], pooled: None, blocks: 0, mape: None }
    }

    pub fn prior(nf: usize, mask: &[bool], beta: &[f64]) -> Fit {
        let b: Vec<f64> = (0..nf).map(|f| if mask[f] { beta.get(f).copied().unwrap_or(0.0) } else { 0.0 }).collect();
        let vals: Vec<f64> = b.iter().copied().filter(|v| *v > 0.0).collect();
        Fit {
            stage: "prior".into(),
            pooled: if vals.is_empty() { None } else { Some(mean(&vals)) },
            beta: b,
            fitted: vec![false; nf],
            blocks: 0,
            mape: None,
        }
    }
}

/// `ln Phi(z)` without underflow in the far left tail.
fn ln_phi_cdf(z: f64) -> f64 {
    if z > -6.0 {
        norm_cdf(z).max(1e-300).ln()
    } else {
        // Mills ratio asymptotic: Phi(z) ~ phi(z) / -z * (1 - 1/z^2)
        -0.5 * z * z - 0.918_938_533_2 - (-z).ln() + (1.0 - 1.0 / (z * z)).ln()
    }
}

/// One-sided mixture of block residuals `r = du - pred`: clean blocks `N(0, s^2)` (measurement
/// noise), contaminated blocks `N(0, s^2) + Exp(mean mu)` (non-local usage only ever adds
/// points).
#[derive(Clone, Copy, Debug)]
struct Mix {
    pi: f64,
    mu: f64,
    s: f64,
    /// Noise floor: the meter's resolution makes a block's noise at least this (points).
    s_min: f64,
}

impl Mix {
    fn init(r: &[f64], s_min: f64) -> Mix {
        let neg: Vec<f64> = r.iter().copied().filter(|x| *x < 0.0).collect();
        let s = if neg.len() >= 3 { (neg.iter().map(|x| x * x).sum::<f64>() / neg.len() as f64).sqrt() } else { 0.5 };
        let s = clampf(s, s_min, 5.0_f64.max(s_min));
        let pos: Vec<f64> = r.iter().copied().filter(|x| *x > 0.0).collect();
        Mix { pi: 0.5, mu: mean(&pos).max(s), s, s_min }
    }

    /// Log-density of each component at residual `x`: (clean, contaminated), priors included.
    fn comps(&self, x: f64) -> (f64, f64) {
        let (pi, mu, s) = (self.pi, self.mu, self.s);
        let lc = pi.ln() - 0.5 * (x / s).powi(2) - s.ln() - 0.918_938_533_2;
        let lk = (1.0 - pi).ln() - mu.ln() + s * s / (2.0 * mu * mu) - x / mu + ln_phi_cdf(x / s - s / mu);
        (lc, lk)
    }

    /// `iters` EM steps on (pi, mu, s); returns the posterior probability that each block is clean.
    fn em(&mut self, r: &[f64], iters: usize) -> Vec<f64> {
        let n = r.len();
        let mut g = vec![0.5; n];
        if n == 0 {
            return g;
        }
        for _ in 0..iters.max(1) {
            let (pi, mu, s) = (self.pi, self.mu, self.s);
            for (i, &x) in r.iter().enumerate() {
                let (lc, lk) = self.comps(x);
                g[i] = 1.0 / (1.0 + clampf(lk - lc, -50.0, 50.0).exp());
            }
            let sg: f64 = g.iter().sum();
            let sk = n as f64 - sg;
            let ns = clampf((r.iter().zip(&g).map(|(x, w)| w * x * x).sum::<f64>() / sg.max(1e-9)).sqrt(), self.s_min, 5.0_f64.max(self.s_min));
            let nmu = clampf(r.iter().zip(&g).map(|(x, w)| (1.0 - w) * x).sum::<f64>() / sk.max(1e-9), 0.5 * ns, 1e4);
            let npi = clampf(sg / n as f64, 0.05, 0.98);
            let moved = (npi - pi).abs() + (nmu - mu).abs() / mu + (ns - s).abs() / s;
            *self = Mix { pi: npi, mu: nmu, s: ns, s_min: self.s_min };
            if moved < 1e-6 {
                break;
            }
        }
        g
    }
}

/// Ridge-regularised NNLS by projected coordinate descent on the free families (200 sweeps),
/// pulled towards `beta0`, each block weighted by `w`. The objective only depends on the Gram
/// matrix of the free costs and on their products with the target, so those are accumulated
/// once and the sweeps run on an `nf x nf` system. `lam_scale[f]` multiplies the spec's
/// `lambda_f = 0.3 sum_b c_fb^2`.
fn per_family(blocks: &[Block], set: &[usize], w: &[f64], free: &[usize], beta0: f64, lam_scale: &[f64], nf: usize) -> Vec<f64> {
    let mut beta = vec![beta0; nf];
    let is_free: Vec<bool> = (0..nf).map(|f| free.contains(&f)).collect();
    let k = free.len();
    let mut g = vec![0.0; k * k];
    let mut h = vec![0.0; k];
    for (&b, &wb) in set.iter().zip(w) {
        if wb <= 0.0 {
            continue;
        }
        let c = &blocks[b].cost;
        let fixed: f64 = (0..nf).filter(|f| !is_free[*f]).map(|f| beta0 * c[f]).sum();
        let y = blocks[b].du - fixed;
        for (a, &fa) in free.iter().enumerate() {
            if c[fa] == 0.0 {
                continue;
            }
            h[a] += wb * c[fa] * y;
            for (bb, &fb) in free.iter().enumerate() {
                g[a * k + bb] += wb * c[fa] * c[fb];
            }
        }
    }
    let lam: Vec<f64> = (0..k).map(|a| 0.3 * g[a * k + a] * lam_scale.get(free[a]).copied().unwrap_or(1.0)).collect();
    for _ in 0..200 {
        let mut moved = 0.0f64;
        for a in 0..k {
            let others: f64 = (0..k).filter(|bb| *bb != a).map(|bb| g[a * k + bb] * beta[free[bb]]).sum();
            let den = g[a * k + a] + lam[a];
            if den <= 0.0 {
                continue;
            }
            let nb = ((h[a] - others + lam[a] * beta0) / den).max(0.0);
            moved = moved.max((nb - beta[free[a]]).abs());
            beta[free[a]] = nb;
        }
        if moved < 1e-12 {
            break;
        }
    }
    beta
}

fn predict(b: &Block, beta: &[f64]) -> f64 {
    b.cost.iter().zip(beta).map(|(c, k)| c * k).sum()
}

fn wratio(blocks: &[Block], set: &[usize], w: &[f64]) -> f64 {
    let du: f64 = set.iter().zip(w).map(|(&b, w)| w * blocks[b].du).sum();
    let c: f64 = set.iter().zip(w).map(|(&b, w)| w * blocks[b].total_cost()).sum();
    sdiv(du, c)
}

/// Typical size (points) of the eligible blocks: the median of their `du`.
fn ref_points(blocks: &[Block], set: &[usize]) -> f64 {
    median(&set.iter().map(|&b| blocks[b].du).collect::<Vec<_>>()).max(1.0)
}

/// Relative noise scale of a block whose predicted points are `pred`: 1 up to the typical block
/// size `refp`, then growing like `sqrt(pred / refp)` (variance proportional to the expected
/// points, as for a sum of many requests whose points-per-dollar varies). Variant versus the
/// spec, measured on the real data of 2026-11-12: with one noise level for every block, the few
/// large local bursts (430 USD, 37 points) sat 14 points under the pooled prediction, counted as
/// impossible and got no weight, so 20 small blocks with 15 to 20 % of non-local excess set
/// the rate (0.118 instead of about 0.08 measured on the bursts, and a Fable-scoped estimate
/// 17 points too high). Residuals are divided by this scale before the mixture; for blocks of
/// typical size nothing changes.
fn spread(pred: f64, refp: f64) -> f64 {
    (pred.max(0.0) / refp).max(1.0).sqrt()
}

/// Blocks more likely clean than not, and at least the four most likely ones.
fn hard(set: &[usize], w: &[f64]) -> Vec<usize> {
    let mut ws: Vec<f64> = w.to_vec();
    sort_f(&mut ws);
    let cut = if ws.len() >= 4 { ws[ws.len() - 4].min(0.5) } else { 0.5 };
    set.iter().zip(w).filter(|(_, w)| **w >= cut && **w > 0.0).map(|(b, _)| *b).collect()
}

/// Refinements of stage A and of stage B (the spec refines stage A twice).
const REFINE: usize = 8;
/// EM steps of the mixture at each refinement.
const EM_ITERS: usize = 30;
/// Folds of the leave-days-out comparison of stage A and stage B.
const FOLDS: usize = 10;

struct Pool {
    beta0: f64,
    /// K': the blocks counted as clean.
    kp: Vec<usize>,
}

/// Stage A on a set of eligible blocks: the spec's start (`K` = P05..P60 of `du / cost`), then
/// `REFINE` refinements, each fitting the one-sided mixture to the residuals afresh and taking
/// the ratio estimator weighted by the blocks' probability of being clean.
fn pooled(blocks: &[Block], elig: &[usize], s_min: f64) -> Option<Pool> {
    if elig.len() < 4 {
        return None;
    }
    let q: Vec<f64> = elig.iter().map(|&b| blocks[b].du / blocks[b].total_cost()).collect();
    let (p05, p60) = (quantile(&q, 0.05), quantile(&q, 0.60));
    let k: Vec<usize> =
        elig.iter().zip(&q).filter(|(_, q)| **q >= p05 - 1e-12 && **q <= p60 + 1e-12).map(|(b, _)| *b).collect();
    let start = sdiv(k.iter().map(|&b| blocks[b].du).sum(), k.iter().map(|&b| blocks[b].total_cost()).sum());
    if start <= 0.0 {
        return None;
    }
    let refp = ref_points(blocks, elig);
    let resid = |beta: f64| -> Vec<f64> {
        elig.iter()
            .map(|&b| {
                let pred = beta * blocks[b].total_cost();
                (blocks[b].du - pred) / spread(pred, refp)
            })
            .collect()
    };
    let mut beta0 = start;
    let mut w = Vec::new();
    for _ in 0..REFINE {
        let r = resid(beta0);
        w = Mix::init(&r, s_min).em(&r, EM_ITERS);
        let nb = wratio(blocks, elig, &w);
        if !(nb > 0.0 && nb.is_finite()) {
            break;
        }
        let done = (nb - beta0).abs() <= 1e-5 * beta0;
        beta0 = nb;
        if done {
            break;
        }
    }
    let sw: f64 = w.iter().sum();
    let sdu: f64 = elig.iter().zip(&w).map(|(&b, w)| w * blocks[b].du).sum();
    if beta0 > 0.0 && sw >= 4.0 && sdu >= 12.0 {
        return Some(Pool { beta0, kp: hard(elig, &w) });
    }
    // The mixture found no usable clean group: the spec's two refinements instead.
    let mut beta0 = start;
    let mut kp: Vec<usize> = Vec::new();
    for _ in 0..2 {
        kp = elig
            .iter()
            .copied()
            .filter(|&b| {
                let c = blocks[b].total_cost();
                blocks[b].du - beta0 * c <= 1.5 + 0.2 * beta0 * c
            })
            .collect();
        let nb = wratio(blocks, &kp, &vec![1.0; kp.len()]);
        if nb <= 0.0 {
            return None;
        }
        beta0 = nb;
    }
    let sdu: f64 = kp.iter().map(|&b| blocks[b].du).sum();
    if kp.len() >= 4 && sdu >= 12.0 {
        Some(Pool { beta0, kp })
    } else {
        None
    }
}

/// Stage B fit on `elig`: alternate the mixture weights against the per-family prediction with
/// the weighted ridge fit. Returns (beta, clean weights).
fn stage_b(
    blocks: &[Block],
    elig: &[usize],
    free: &[usize],
    init: &[f64],
    beta0: f64,
    lam_scale: &[f64],
    s_min: f64,
) -> (Vec<f64>, Vec<f64>) {
    let nf = init.len();
    let mut beta = init.to_vec();
    let refp = ref_points(blocks, elig);
    let resid = |beta: &[f64]| -> Vec<f64> {
        elig.iter()
            .map(|&b| {
                let pred = predict(&blocks[b], beta);
                (blocks[b].du - pred) / spread(pred, refp)
            })
            .collect()
    };
    let mut w = vec![1.0; elig.len()];
    for _ in 0..REFINE {
        let r = resid(&beta);
        w = Mix::init(&r, s_min).em(&r, EM_ITERS);
        let nb = per_family(blocks, elig, &w, free, beta0, lam_scale, nf);
        let moved = nb.iter().zip(&beta).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        beta = nb;
        if moved <= 1e-6 * beta0 {
            break;
        }
    }
    (beta, w)
}

/// Own fit of a meter from its blocks. `mask` marks the families counted by the meter.
///
/// Variants versus the spec, measured on the synthetic generator (tests `rates_*`, 8 seeds,
/// true rate 0.10):
/// - The two refinements of stage A (`K'` = residual at most `1.5 + 20 %`) become `REFINE`
///   refinements by a one-sided mixture of the residuals (clean: Gaussian noise; contaminated:
///   the same noise plus an exponential excess, fitted by EM afresh at each refinement), the
///   rate being the ratio estimator weighted by each block's probability of being clean, and
///   `K'` the blocks more likely clean than not. With integer samples a block's noise is about
///   15 % of its points, as wide as the contamination of many blocks, and the fixed tolerance
///   biased the rate up by 11 % (20 % non-local) to 26 % (40 % non-local); with the mixture
///   every seed stays within 6.5 %. Iterating the mixture to convergence (or maximising its
///   full likelihood) was tried and drifts 7 to 10 % low: the model is misspecified for small
///   excesses, so the number of refinements is fixed, like the spec's. The spec's refinement
///   remains the fallback when the mixture leaves less than 4 blocks' worth of weight.
/// - Stage B does not start from stage A's K': a family whose rate is well above the pooled
///   one looks exactly like non-local contamination there and was dropped, so its rate could
///   never be fitted (fable at 0.15 came out at 0.06). Each candidate family first gets a
///   robust stage-A ratio on the blocks it dominates (at least 60 % of the cost, at least 6
///   such blocks, at least 10 % of the eligible cost); the joint fit then alternates the
///   mixture weights against the per-family prediction with the weighted ridge NNLS.
/// - `lambda_f = 0.3 sum_b c_fb^2 * 6 / n_f` (`n_f` = blocks dominated by `f`): the spec's value
///   at the minimum evidence of 6 blocks, decreasing as evidence accumulates. With the spec's
///   fixed share the pull towards `beta0` never fades (a family at 0.03 next to a pooled 0.10
///   stayed 25 % too high whatever the history length).
/// - The leave-one-day-out comparison holds out contiguous groups of days, at most 10 folds
///   (one day per fold up to 10 days): with 200 days of history the per-day version cost 1.8 s.
///   Errors are measured on the union of both selections, so that neither stage is judged only
///   on the blocks it chose itself; each fold refits both stages.
///
/// `resolution` is the step of the meter's samples (1 point for integer percentages): the noise
/// floor of a block is `0.3 * resolution` (two interpolated quantised ends), and at least 3 % of
/// the median block, so that the mixture cannot collapse onto a handful of blocks.
pub(crate) fn fit(blocks: &[Block], mask: &[bool], resolution: f64) -> Option<Fit> {
    let nf = mask.len();
    let pos: Vec<f64> = blocks.iter().map(|b| b.total_cost()).filter(|c| *c > 0.0).collect();
    if pos.is_empty() {
        return None;
    }
    let c_min = f64::max(0.5, 0.05 * median(&pos));
    let elig: Vec<usize> = (0..blocks.len())
        .filter(|&i| {
            let b = &blocks[i];
            b.umax < 99.5 && b.total_cost() >= c_min && b.du >= 1.0
        })
        .collect();
    let mdu = median(&elig.iter().map(|&b| blocks[b].du).collect::<Vec<_>>());
    let s_min = f64::max(0.3 * resolution.max(0.0), 0.03 * mdu).max(0.02);
    let pa = pooled(blocks, &elig, s_min)?;
    let beta0 = pa.beta0;
    let mut beta: Vec<f64> = (0..nf).map(|f| if mask[f] { beta0 } else { 0.0 }).collect();
    let mut stage = "pooled";
    let mut fitted = vec![false; nf];
    let mut final_set = pa.kp.clone();

    // ---- stage B candidates: robust ratio on the blocks each family dominates
    let tot: f64 = elig.iter().map(|&b| blocks[b].total_cost()).sum();
    let mut free: Vec<usize> = Vec::new();
    let mut init = vec![beta0; nf];
    let mut lam_scale = vec![1.0; nf];
    // with a single family carrying cost (a scoped meter), stage B is stage A
    let costly = (0..nf).filter(|&f| mask[f] && elig.iter().any(|&b| blocks[b].cost[f] > 0.0)).count();
    for f in (0..nf).filter(|&f| mask[f] && costly >= 2) {
        let cf: f64 = elig.iter().map(|&b| blocks[b].cost[f]).sum();
        let dom: Vec<usize> =
            elig.iter().copied().filter(|&b| blocks[b].cost[f] >= 0.6 * blocks[b].total_cost()).collect();
        if sdiv(cf, tot) < 0.1 || dom.len() < 6 {
            continue;
        }
        if let Some(pf) = pooled(blocks, &dom, s_min) {
            free.push(f);
            init[f] = pf.beta0;
            lam_scale[f] = 6.0 / dom.len() as f64;
        }
    }
    if !free.is_empty() {
        let (bb, w_b) = stage_b(blocks, &elig, &free, &init, beta0, &lam_scale, s_min);
        let set_b = hard(&elig, &w_b);
        let mut union: Vec<usize> = pa.kp.iter().chain(set_b.iter()).copied().collect();
        union.sort_unstable();
        union.dedup();
        let mut days: Vec<i64> = union.iter().map(|&b| blocks[b].day).collect();
        days.sort_unstable();
        days.dedup();
        if days.len() >= 2 && set_b.len() >= 4 {
            let (mut err_a, mut err_b) = (0.0, 0.0);
            // contiguous groups of days (one day per fold when there are at most FOLDS days)
            let nfold = days.len().min(FOLDS);
            let fold_of = |day: i64| -> usize {
                let i = days.partition_point(|x| *x < day).min(days.len() - 1);
                i * nfold / days.len()
            };
            for d in 0..nfold {
                let train: Vec<usize> = elig.iter().copied().filter(|&b| fold_of(blocks[b].day) != d).collect();
                let Some(ta) = pooled(blocks, &train, s_min) else { continue };
                let (bt, _) = stage_b(blocks, &train, &free, &init, ta.beta0, &lam_scale, s_min);
                for &b in union.iter().filter(|&&b| fold_of(blocks[b].day) == d) {
                    err_a += (blocks[b].du - ta.beta0 * blocks[b].total_cost()).abs();
                    err_b += (blocks[b].du - predict(&blocks[b], &bt)).abs();
                }
            }
            if err_a > 0.0 && err_b <= 0.95 * err_a {
                for f in 0..nf {
                    if mask[f] {
                        beta[f] = bb[f];
                    }
                }
                for &f in &free {
                    fitted[f] = true;
                }
                stage = "per_family";
                final_set = set_b;
            }
        }
    }
    let mape = {
        let e: Vec<f64> =
            final_set.iter().map(|&b| (blocks[b].du - predict(&blocks[b], &beta)).abs() / blocks[b].du).collect();
        Some(mean(&e))
    };
    Some(Fit { stage: stage.into(), beta, fitted, pooled: Some(beta0), blocks: final_set.len() as u32, mape })
}

/// Share of observed points that local cost does not explain (non-capped blocks).
pub(crate) fn non_local_share(blocks: &[Block], beta: &[f64]) -> f64 {
    let (mut un, mut tot) = (0.0, 0.0);
    for b in blocks.iter().filter(|b| b.umax < 99.5) {
        tot += b.du;
        un += (b.du - predict(b, beta)).max(0.0);
    }
    clampf(sdiv(un, tot), 0.0, 1.0)
}

