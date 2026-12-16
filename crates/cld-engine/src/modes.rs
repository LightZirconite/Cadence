//! What the user can afford per mode (spec section 8).
//!
//! Budgets are what is left on each meter (`T_M - U_M`); consumption made outside this machine
//! is not deducted. Hours are equivalent session-hours: the remaining work expected by the
//! forecast median, expressed at the user's usual rate (`H_eq`).

use std::collections::BTreeMap;

use crate::fmt_fr;
use crate::types::*;
use crate::util::*;

pub(crate) struct MeterM<'a> {
    pub key: &'a str,
    pub mask: &'a [bool],
    pub beta: &'a [f64],
    pub target: f64,
    pub u: f64,
    /// Cadence does not see this meter: no reading of its own in the window, and most of the
    /// usage happens off this machine, so the estimate from local tokens says little. A mode
    /// that counts against it is not recommended while another one fits.
    pub blind: bool,
}

pub(crate) struct ModesIn<'a> {
    /// Meters considered (windows of a day or more); the first one is the primary meter.
    pub meters: Vec<MeterM<'a>>,
    pub fams: &'a [String],
    pub input: &'a EngineInput,
    pub period_from: i64,
    pub recent_from: i64,
    pub now: i64,
    /// Forecast median of the primary meter (first in `meters`).
    pub p50: f64,
    /// Cumulative activity profile A0(j) of the primary meter's window (pace profile).
    pub a0: &'a [f64],
    pub x_h: f64,
    pub win_start: i64,
    /// A meter is at risk: never recommend a mode costlier than the current one.
    pub slow_down: bool,
}

/// Fractional hour at which the activity profile, from `x_h`, reaches the share `q` of what is
/// left of it.
fn profile_time(a0: &[f64], x_h: f64, q: f64) -> Option<f64> {
    if a0.len() < 2 {
        return None;
    }
    let n = a0.len() - 1;
    let at = |x: f64| -> f64 {
        let j = (x.max(0.0).floor() as usize).min(n);
        if j >= n {
            a0[n]
        } else {
            a0[j] + (x - j as f64) * (a0[j + 1] - a0[j])
        }
    };
    let ax = at(x_h);
    let left = 1.0 - ax;
    if left <= 1e-9 {
        return None;
    }
    let goal = ax + q * left;
    let mut t0 = x_h;
    let mut v0 = ax;
    let mut j = x_h.max(0.0).floor() as usize + 1;
    while j <= n {
        let v1 = a0[j];
        if v1 >= goal - 1e-12 {
            let t = if v1 > v0 { t0 + (goal - v0) / (v1 - v0) * (j as f64 - t0) } else { j as f64 };
            return Some(t.clamp(x_h, n as f64));
        }
        t0 = j as f64;
        v0 = v1;
        j += 1;
    }
    None
}

pub(crate) fn family_rank(f: &str) -> u8 {
    match f {
        "fable" => 0,
        "opus" => 1,
        "sonnet" => 2,
        "haiku" => 3,
        _ => 4,
    }
}

pub(crate) fn effort_rank(e: &str) -> u8 {
    match e {
        "max" => 0,
        "xhigh" => 1,
        "high" => 2,
        "medium" => 3,
        "low" => 4,
        _ => 5,
    }
}

pub(crate) fn split_mode(m: &str) -> (String, String) {
    let mut it = m.splitn(2, ':');
    let f = it.next().unwrap_or("").trim().to_ascii_lowercase();
    let e = it.next().unwrap_or("unknown").trim().to_ascii_lowercase();
    let e = match e.as_str() {
        "low" | "medium" | "high" | "xhigh" | "max" => e,
        _ => "unknown".into(),
    };
    (if f.is_empty() { "other".into() } else { f }, e)
}

#[derive(Default, Clone)]
struct Agg {
    sh: f64,
    cost: Vec<f64>,
    sh_recent: f64,
    sh_24h: f64,
}

fn factor(mults: &[EffortMultiplier], e: &str) -> f64 {
    let e = if e == "unknown" { "medium" } else { e };
    mults.iter().find(|m| m.effort == e).map(|m| m.factor).filter(|f| *f > 0.0 && f.is_finite()).unwrap_or(1.0)
}

/// Mode table and `H_eq`, the expected remaining work in equivalent session-hours.
pub(crate) fn modes(m: &ModesIn) -> (ModesOutput, f64) {
    let nf = m.fams.len();
    let fidx = |f: &str| m.fams.iter().position(|x| x == &f.trim().to_ascii_lowercase());
    let mut agg: BTreeMap<String, Agg> = BTreeMap::new();
    let mut minutes_total = 0.0;
    for mh in &m.input.mode_hours {
        if mh.hour_ts < m.period_from || mh.hour_ts > m.now {
            continue;
        }
        let (f, e) = split_mode(&mh.mode);
        let key = format!("{f}:{e}");
        let a = agg.entry(key).or_insert_with(|| Agg { cost: vec![0.0; nf], ..Default::default() });
        let sh = mh.session_minutes as f64 / 60.0;
        a.sh += sh;
        minutes_total += mh.session_minutes as f64;
        if mh.hour_ts >= m.recent_from {
            a.sh_recent += sh;
        }
        if mh.hour_ts >= m.now - 86_400 {
            a.sh_24h += sh;
        }
        for fc in &mh.cost {
            if let Some(i) = fidx(&fc.family) {
                if fc.cost_usd.is_finite() && fc.cost_usd > 0.0 {
                    a.cost[i] += fc.cost_usd;
                }
            }
        }
    }
    let mut active: BTreeMap<i64, f64> = BTreeMap::new();
    for h in &m.input.hours {
        if h.hour_ts < m.period_from || h.hour_ts > m.now {
            continue;
        }
        let e = active.entry(h.hour_ts).or_insert(0.0);
        *e = e.max(h.active_minutes.min(60) as f64);
    }
    let act: f64 = active.values().sum();
    let parallelism = r2(sdiv(minutes_total, act));
    let any_beta = m.meters.iter().any(|x| x.beta.iter().any(|b| *b > 0.0));
    let mut out = ModesOutput { parallelism, ..Default::default() };
    if agg.is_empty() || !any_beta {
        out.note = if agg.is_empty() {
            trs!(
                "Pas encore assez d'historique local pour estimer le coût des modes.",
                "Not enough local history yet to estimate the cost of the modes."
            )
            .into()
        } else {
            trs!(
                "Pas encore de taux tokens → points : le coût des modes est inconnu.",
                "No tokens → points rate yet: the cost of the modes is unknown."
            )
            .into()
        };
        return (out, 0.0);
    }
    // own rate of a mode on each meter
    let own_rates = |a: &Agg| -> Vec<f64> {
        m.meters
            .iter()
            .map(|mm| {
                let pts: f64 = (0..nf).filter(|f| mm.mask[*f]).map(|f| mm.beta[f] * a.cost[f]).sum();
                sdiv(pts, a.sh)
            })
            .collect()
    };
    // candidate rows
    let mut keys: Vec<String> = agg.iter().filter(|(_, a)| a.sh >= 0.5).map(|(k, _)| k.clone()).collect();
    let mut seen: Vec<String> = agg.iter().filter(|(_, a)| a.sh > 0.0).map(|(k, _)| split_mode(k).0).collect();
    seen.sort();
    seen.dedup();
    for f in &seen {
        for e in ["medium", "high", "xhigh", "max"] {
            keys.push(format!("{f}:{e}"));
        }
    }
    keys.sort();
    keys.dedup();
    let total_recent: f64 = agg.values().map(|a| a.sh_recent).sum();
    let mults = &m.input.config.effort_multipliers;
    let mut rows: Vec<(ModeRow, Vec<f64>)> = Vec::new();
    for key in keys {
        let (f, e) = split_mode(&key);
        let own = agg.get(&key).cloned().unwrap_or(Agg { cost: vec![0.0; nf], ..Default::default() });
        let (rates, estimated) = if own.sh >= 3.0 {
            (own_rates(&own), false)
        } else {
            let best = agg
                .iter()
                .filter(|(k, a)| split_mode(k).0 == f && a.sh > 0.0)
                .max_by(|a, b| a.1.sh.total_cmp(&b.1.sh).then(b.0.cmp(a.0)));
            match best {
                Some((bk, ba)) => {
                    let ratio = factor(mults, &e) / factor(mults, &split_mode(bk).1);
                    (own_rates(ba).iter().map(|r| r * ratio).collect(), true)
                }
                None => continue,
            }
        };
        let row = ModeRow {
            mode: key.clone(),
            label: fmt_fr::mode_label(&f, &e),
            family: f.clone(),
            effort: e.clone(),
            basis_session_hours: r2(own.sh),
            estimated,
            share_recent: r3(sdiv(own.sh_recent, total_recent)),
            ..Default::default()
        };
        rows.push((row, rates));
    }
    rows.sort_by(|a, b| {
        (family_rank(&a.0.family), effort_rank(&a.0.effort), &a.0.mode).cmp(&(
            family_rank(&b.0.family),
            effort_rank(&b.0.effort),
            &b.0.mode,
        ))
    });
    // A higher effort never costs less than a lower one of the same family: measured rates are
    // noisy (a few hours of very different work), and a table where "très élevé" looks cheaper
    // than "élevé" would recommend raising the effort to save quota. Weighted isotonic fit per
    // family and meter, measured hours as weights (estimated rows count little).
    monotone_rates(&mut rows, m.meters.len());
    // usual rate on the primary meter: known mode rates weighted by their recent share
    let known: Vec<(f64, f64)> = rows
        .iter()
        .filter(|r| !r.0.estimated && r.1.first().is_some_and(|x| x.is_finite() && *x > 0.0))
        .map(|r| (r.1[0], r.0.share_recent))
        .collect();
    let ws: f64 = known.iter().map(|k| k.1).sum();
    let r_bar = if ws > 1e-12 {
        known.iter().map(|k| k.0 * k.1).sum::<f64>() / ws
    } else if !known.is_empty() {
        known.iter().map(|k| k.0).sum::<f64>() / known.len() as f64
    } else {
        0.0
    };
    let u0 = m.meters.first().map(|x| x.u).unwrap_or(0.0);
    let h = if r_bar > 1e-12 { ((m.p50 - u0).max(0.0) / r_bar).min(1000.0) } else { 0.0 };
    for (row, rates) in rows.iter_mut() {
        let mut hours = f64::INFINITY;
        let (mut ok, mut tight) = (true, true);
        for (mm, r) in m.meters.iter().zip(rates.iter()) {
            if r.is_nan() || *r <= 1e-9 {
                continue;
            }
            row.rates.push(MeterRate { meter: mm.key.to_string(), pts_per_h: r3(*r) });
            let b = (mm.target - mm.u).max(0.0);
            hours = hours.min(b / r);
            let proj = mm.u + r * h;
            row.projected_final.push(MeterValue { meter: mm.key.to_string(), pct: r2(proj) });
            if proj > mm.target + 1e-9 {
                ok = false;
            }
            if proj >= 102.0 {
                tight = false;
            }
        }
        row.hours_affordable = r2(if hours.is_finite() { hours.min(1000.0) } else { 1000.0 });
        row.verdict = if ok {
            "ok"
        } else if tight {
            "tight"
        } else {
            "no"
        }
        .into();
        if h > 1e-9 && hours < h {
            let q = (hours / h).max(0.0);
            row.exhausts_ts = profile_time(m.a0, m.x_h, q).map(|t| m.win_start + (t * 3600.0).round() as i64);
        }
    }
    out.current = agg
        .iter()
        .filter(|(_, a)| a.sh_24h > 0.0)
        .max_by(|a, b| {
            let (fa, ea) = split_mode(a.0);
            let (fb, eb) = split_mode(b.0);
            a.1.sh_24h
                .total_cmp(&b.1.sh_24h)
                .then((family_rank(&fb), effort_rank(&eb)).cmp(&(family_rank(&fa), effort_rank(&ea))))
        })
        .map(|(k, _)| k.clone());
    out.recommended = recommend(&rows, out.current.as_deref(), m);
    // mix: most capable mode with a measured rate (and no meter Cadence cannot see behind it),
    // then the most used cheaper one
    let prim = rows
        .iter()
        .position(|r| !r.0.estimated && !touches_blind(&r.0, m))
        .or_else(|| rows.iter().position(|r| !touches_blind(&r.0, m)))
        .or(if rows.is_empty() { None } else { Some(0) });
    if let (Some(pi), true) = (prim, h > 0.0) {
        let rp0 = rows[pi].1.first().copied().unwrap_or(0.0);
        let fb = rows
            .iter()
            .enumerate()
            .filter(|(i, r)| *i != pi && r.1.first().copied().unwrap_or(0.0) < rp0 && r.0.basis_session_hours > 0.0)
            .max_by(|a, b| a.1 .0.share_recent.total_cmp(&b.1 .0.share_recent).then(b.0.cmp(&a.0)))
            .map(|(i, _)| i);
        if let Some(fi) = fb {
            let (rp, rf) = (&rows[pi].1, &rows[fi].1);
            let (mut hi, mut lo) = (h, 0.0f64);
            for (k, mm) in m.meters.iter().enumerate() {
                let (a, b) = (rp[k], rf[k]);
                let room = mm.target - mm.u - b * h;
                let d = a - b;
                if d > 1e-12 {
                    hi = hi.min(room / d);
                } else if d < -1e-12 {
                    lo = lo.max(room / d);
                } else if room < 0.0 {
                    hi = -1.0;
                }
            }
            let hp = clampf(hi, 0.0, h);
            if hp + 1e-9 >= lo {
                let (pl, fl) = (rows[pi].0.label.clone(), rows[fi].0.label.clone());
                let fh = h - hp;
                let text = if fh < 0.05 {
                    tr!("≈ {}{}h de {}", "≈ {}{}h of {}", fmt_fr::amount(hp), fmt_fr::NBSP, pl)
                } else if hp < 0.05 {
                    tr!("≈ {}{}h de {}", "≈ {}{}h of {}", fmt_fr::amount(fh), fmt_fr::NBSP, fl)
                } else {
                    tr!("≈ {}{}h de {}, puis {}", "≈ {}{}h of {}, then {}", fmt_fr::amount(hp), fmt_fr::NBSP, pl, fl)
                };
                out.mix = Some(ModeMix {
                    primary: rows[pi].0.mode.clone(),
                    primary_hours: r2(hp),
                    fallback: rows[fi].0.mode.clone(),
                    fallback_hours: r2(fh),
                    text,
                });
            }
        }
    }
    out.rows = rows.into_iter().map(|r| r.0).collect();
    out.note = trs!(
        "Heures de session possibles avec ce qui reste sur les compteurs, au rythme mesuré sur les 6 dernières semaines ; la consommation faite hors de cette machine n'est pas déduite.",
        "Session hours possible with what is left on the meters, at the pace measured over the last 6 weeks; usage made outside this machine is not deducted."
    )
    .into();
    (out, h)
}

/// Pool-adjacent-violators fit of the rates of each family, ordered by effort (low to max), so
/// that the rate never decreases when the effort rises. Weights: measured session-hours, 0.3 for
/// a row estimated from another effort.
fn monotone_rates(rows: &mut [(ModeRow, Vec<f64>)], n_meters: usize) {
    let mut fams: Vec<String> = rows.iter().map(|r| r.0.family.clone()).collect();
    fams.sort();
    fams.dedup();
    for f in fams {
        let mut idx: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].0.family == f && rows[i].0.effort != "unknown").collect();
        // low effort first
        idx.sort_by_key(|&i| std::cmp::Reverse(effort_rank(&rows[i].0.effort)));
        if idx.len() < 2 {
            continue;
        }
        for k in 0..n_meters {
            let pts: Vec<(usize, f64, f64)> = idx
                .iter()
                .filter_map(|&i| {
                    let v = *rows[i].1.get(k)?;
                    if !v.is_finite() || v <= 0.0 {
                        return None;
                    }
                    let w = if rows[i].0.estimated { 0.3 } else { rows[i].0.basis_session_hours.max(0.3) };
                    Some((i, v, w))
                })
                .collect();
            // blocks of (sum w*v, sum w, members)
            let mut blocks: Vec<(f64, f64, Vec<usize>)> = Vec::new();
            for (i, v, w) in pts {
                blocks.push((v * w, w, vec![i]));
                while blocks.len() >= 2 {
                    let n = blocks.len();
                    let (a, b) = (&blocks[n - 2], &blocks[n - 1]);
                    if a.0 / a.1 > b.0 / b.1 {
                        let b = blocks.pop().unwrap_or_default();
                        let a = blocks.last_mut().expect("two blocks");
                        a.0 += b.0;
                        a.1 += b.1;
                        a.2.extend(b.2);
                    } else {
                        break;
                    }
                }
            }
            for (sw, w, members) in blocks {
                let v = sw / w;
                for i in members {
                    rows[i].1[k] = v;
                }
            }
        }
    }
}

/// The mode counts against a meter Cadence cannot see (`MeterM::blind`).
fn touches_blind(r: &ModeRow, m: &ModesIn) -> bool {
    r.rates.iter().any(|q| m.meters.iter().any(|x| x.blind && x.key == q.meter))
}

/// Mode to recommend. When a meter is at risk or the forecast median is over the target, the
/// user has to slow down:
/// the most capable affordable mode that costs no more than the current one (keeping the current
/// mode when it is affordable). Otherwise the most capable affordable mode.
fn recommend(rows: &[(ModeRow, Vec<f64>)], current: Option<&str>, m: &ModesIn) -> Option<String> {
    let over = m.slow_down || m.meters.first().is_some_and(|x| m.p50 > x.target + 1e-9);
    let rate0 = |r: &(ModeRow, Vec<f64>)| r.1.first().copied().filter(|v| v.is_finite()).unwrap_or(f64::INFINITY);
    let cur = current.and_then(|c| rows.iter().find(|r| r.0.mode == c));
    if over {
        if let Some(c) = cur {
            if c.0.verdict == "ok" {
                return Some(c.0.mode.clone());
            }
            let cap = rate0(c);
            let fits = |r: &&(ModeRow, Vec<f64>)| r.0.verdict == "ok" && rate0(r) <= cap + 1e-9;
            if let Some(r) = rows.iter().find(|r| fits(r) && !touches_blind(&r.0, m)).or_else(|| rows.iter().find(fits)) {
                return Some(r.0.mode.clone());
            }
        }
    }
    // never towards a meter Cadence cannot see while a mode that avoids it fits
    let ok = |r: &&(ModeRow, Vec<f64>)| r.0.verdict == "ok";
    rows.iter().find(|r| ok(r) && !touches_blind(&r.0, m)).or_else(|| rows.iter().find(ok)).map(|r| r.0.mode.clone())
}
