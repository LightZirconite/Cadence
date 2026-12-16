//! Plan advisor (spec section 9).
//!
//! Every statistic and every plan simulation uses each window's organic demand (its points
//! minus the deliberate fill-up before the reset, section 4.1): a burn of what was left is not
//! something the user needs, and it does not happen when there is no surplus.
//!
//! With fewer than 4 well-observed windows, the windows added are those with `observed_frac`
//! of at least 0.25: below that a window is mostly reconstructed (`estimated`), e.g. the first
//! week of the real history, known from a single sample after a 5-day gap. The share of
//! consumption made elsewhere is only stated when local usage can be converted to points.

use crate::curve::Win;
use crate::fmt_fr;
use crate::regime::Regime;
use crate::types::*;
use crate::tz::Tz;
use crate::util::*;

/// Fill-ups smaller than this are noise, not a deliberate burn worth mentioning.
const FILLUP_MIN: f64 = 2.0;

pub(crate) struct PlanIn<'a> {
    pub wins: &'a [Win],
    pub input: &'a EngineInput,
    pub tz: &'a Tz,
    pub value_usd_30d: f64,
    pub beta0: Option<f64>,
}

pub(crate) fn advise(p: &PlanIn) -> PlanAdvice {
    let cfg = &p.input.config;
    let complete: Vec<&Win> = p.wins.iter().filter(|w| w.complete).take(12).collect();
    let mut used: Vec<&Win> = complete.iter().copied().filter(|w| w.observed_frac >= 0.5).collect();
    let good = used.len();
    if good < 4 {
        for w in &complete {
            if w.observed_frac < 0.5 && w.observed_frac >= 0.25 && w.has_samples {
                used.push(w);
            }
        }
        used.sort_by_key(|w| std::cmp::Reverse(w.start));
    }
    let mut out = PlanAdvice {
        value_usd_30d: r2(p.value_usd_30d),
        usd_per_point: p.beta0.filter(|b| *b > 0.0).map(|b| r3(1.0 / b)),
        weekly_allowance_usd: p.beta0.filter(|b| *b > 0.0).map(|b| r2(100.0 / b)),
        windows_used: used.len() as u32,
        confidence: if good < 4 {
            "low"
        } else if good < 8 {
            "medium"
        } else {
            "high"
        }
        .into(),
        ..Default::default()
    };
    let cur = p.input.plans.iter().find(|x| x.id == p.input.current_plan);
    if let Some(c) = cur {
        out.roi = r3(sdiv(p.value_usd_30d * cfg.usd_to_eur, c.price_eur));
    }
    if used.len() < 3 {
        out.verdict = "insufficient_data".into();
        out.title = trs!("Pas encore assez d'historique", "Not enough history yet").into();
        out.body = tr!(
            "Il faut au moins 3 semaines complètes mesurées pour juger le plan (actuellement {}).",
            "At least 3 full measured weeks are needed to assess the plan (currently {}).",
            used.len()
        );
        return out;
    }
    let n = used.len() as f64;
    let finals: Vec<f64> = used.iter().map(|w| w.organic).collect();
    out.mean_final_pct = r2(mean(&finals));
    out.median_final_pct = r2(median(&finals));
    out.max_final_pct = r2(finals.iter().copied().fold(0.0, f64::max));
    out.capped_windows = used.iter().filter(|w| w.capped).count() as u32;
    let unused: Vec<f64> = used.iter().map(|w| (100.0 - w.organic).max(0.0)).collect();
    out.mean_unused_pct = r2(mean(&unused));
    // regimes
    for r in [Regime::Busy, Regime::Free, Regime::Normal, Regime::Away] {
        let v: Vec<f64> = used.iter().filter(|w| w.regime == r).map(|w| w.organic).collect();
        if !v.is_empty() {
            out.by_regime.push(RegimeUsage {
                regime: r.code().into(),
                label: r.label().into(),
                windows: v.len() as u32,
                mean_final_pct: r2(mean(&v)),
                max_final_pct: r2(v.iter().copied().fold(0.0, f64::max)),
            });
        }
    }
    let nl: f64 = used.iter().map(|w| w.nl_pts).sum();
    let dm: f64 = used.iter().map(|w| w.demand).sum();
    let nl_share = clampf(sdiv(nl, dm), 0.0, 1.0);
    let Some(cur) = cur else {
        out.verdict = "keep".into();
        out.title = trs!("Plan actuel inconnu", "Current plan unknown").into();
        out.body = tr!(
            "Ta demande hebdo moyenne atteint {} du quota ; le plan « {} » n'est pas dans le catalogue.",
            "Your average weekly demand reaches {} of the quota; the plan \"{}\" is not in the catalog.",
            fmt_fr::pct(out.mean_final_pct),
            p.input.current_plan
        );
        return out;
    };
    out.unused_eur_per_month = r2(cur.price_eur * out.mean_unused_pct / 100.0);
    let cap_cur = if cur.capacity > 0.0 { cur.capacity } else { 1.0 };
    // simulate every plan
    let mut plans: Vec<&PlanSpec> = p.input.plans.iter().collect();
    plans.sort_by(|a, b| a.capacity.total_cmp(&b.capacity).then(a.price_eur.total_cmp(&b.price_eur)).then(a.id.cmp(&b.id)));
    for pl in &plans {
        let ratio = if pl.capacity > 0.0 { pl.capacity / cap_cur } else { 0.0 };
        let mut sims = Vec::new();
        let mut blocked = 0u32;
        let mut block_j: Vec<f64> = Vec::new();
        for w in &used {
            let (dem, cum) = (w.organic, &w.cum_o);
            let sim = if ratio > 0.0 { dem / ratio } else { 1e4 };
            sims.push(sim.min(1e4));
            if sim >= 100.0 - 1e-9 {
                blocked += 1;
                if ratio > 0.0 {
                    if let Some(j) = cum.iter().position(|c| c / ratio >= 100.0 - 1e-9) {
                        block_j.push(j.saturating_sub(1) as f64);
                    }
                }
            }
        }
        let p90 = quantile(&sims, 0.9);
        let typical_block = if block_j.is_empty() {
            None
        } else {
            let start = p.wins.first().map(|w| w.start).unwrap_or(0);
            Some(fmt_fr::weekday_hour(p.tz, start + (median(&block_j).round() as i64) * 3600))
        };
        out.by_plan.push(PlanSim {
            plan: pl.id.clone(),
            label: pl.label.clone(),
            price_eur: r2(pl.price_eur),
            capacity_ratio: r3(ratio),
            mean_pct: r2(mean(&sims)),
            p90_pct: r2(p90),
            blocked_windows: blocked,
            windows: used.len() as u32,
            typical_block,
            monthly_delta_eur: r2(pl.price_eur - cur.price_eur),
            fits: (blocked as f64) / n <= 0.1 + 1e-9 && p90 <= 95.0,
            is_current: pl.id == cur.id,
        });
    }
    let label_of = |id: &str| -> String {
        p.input.plans.iter().find(|x| x.id == id).map(|x| if x.label.is_empty() { x.id.clone() } else { x.label.clone() }).unwrap_or_default()
    };
    let cur_label = label_of(&cur.id);
    let sel = |id: &str| p.input.plans.iter().any(|x| x.id == id && x.selectable);
    let capped_share = out.capped_windows as f64 / n;
    if capped_share >= 0.3 {
        let up = out
            .by_plan
            .iter()
            .filter(|s| s.capacity_ratio > 1.0 + 1e-9 && sel(&s.plan))
            .min_by(|a, b| a.price_eur.total_cmp(&b.price_eur));
        match up {
            Some(s) => {
                out.verdict = "upgrade".into();
                out.target_plan = Some(s.plan.clone());
                out.title = tr!("Passe à {}", "Switch to {}", label_of(&s.plan));
                out.body = tr!(
                    "Tu as atteint la limite {} semaines sur {}. {} offrirait {} fois plus de quota pour {} de plus par mois.",
                    "You hit the limit in {} of {} weeks. {} would give you {} times the quota for {} more per month.",
                    out.capped_windows,
                    used.len(),
                    label_of(&s.plan),
                    fmt_fr::amount(s.capacity_ratio),
                    fmt_fr::eur(s.monthly_delta_eur)
                );
            }
            None => {
                // Already on the largest plan: there is nothing to change on the subscription.
                // Say so plainly; the limit is managed by spreading the week, or by paying usage.
                out.verdict = "keep".into();
                out.title = tr!("Garde {cur_label} : c'est déjà le plus grand forfait", "Keep {cur_label}: it is already the largest plan");
                out.confidence = "high".into();
                let extra = trs!(
                    "si ces blocages te gênent, la seule marge en plus est l'usage supplémentaire (facturé à l'usage, dans les réglages de Claude)",
                    "if these blocks bother you, the only extra room is extra usage (billed as you go, in Claude's settings)"
                );
                out.body = tr!(
                    "Tu as atteint la limite {0} semaine{1} sur {2}. Il n'existe pas de forfait au-dessus : pour ne plus être bloqué, étale ta semaine en suivant le budget du jour ; {3}.",
                    "You hit the limit in {0} of {2} week{1}. There is no larger plan: to avoid being blocked, spread your week by following the daily budget; {3}.",
                    out.capped_windows,
                    // French pluralises the count of capped weeks, English the total
                    if (if crate::lang::is_en() { used.len() } else { out.capped_windows as usize }) > 1 { "s" } else { "" },
                    used.len(),
                    extra
                );
            }
        }
    } else {
        let down = out
            .by_plan
            .iter()
            .filter(|s| s.price_eur < cur.price_eur - 1e-9 && sel(&s.plan) && s.fits)
            .min_by(|a, b| a.price_eur.total_cmp(&b.price_eur));
        match down {
            Some(s) => {
                out.verdict = "downgrade".into();
                out.target_plan = Some(s.plan.clone());
                out.title = tr!(
                    "{} suffirait : {} de moins par mois",
                    "{} would be enough: {} less per month",
                    label_of(&s.plan),
                    fmt_fr::eur(-s.monthly_delta_eur)
                );
                out.body = tr!(
                    "Avec {} tu aurais terminé en moyenne à {}, bloqué {} semaine(s) sur {}.",
                    "With {} you would have finished at {} on average, blocked in {} of {} week(s).",
                    label_of(&s.plan),
                    fmt_fr::pct(s.mean_pct),
                    s.blocked_windows,
                    s.windows
                );
            }
            None => {
                out.verdict = "keep".into();
                out.title = tr!("Garde ton plan {cur_label}", "Keep your {cur_label} plan");
                out.body = String::new();
            }
        }
    }
    // common body: under-use, regimes, non-local share, next cheaper plan
    let mut parts: Vec<String> = Vec::new();
    if !out.body.is_empty() {
        parts.push(out.body.clone());
    }
    parts.push(tr!(
        "Ta demande hebdo moyenne atteint {} du quota et tu laisses en moyenne {} inutilisés (≈ {} par mois).",
        "Your average weekly demand reaches {} of the quota and you leave {} unused on average (≈ {} per month).",
        fmt_fr::pct(out.mean_final_pct),
        fmt_fr::pct(out.mean_unused_pct),
        fmt_fr::eur(out.unused_eur_per_month)
    ));
    let rb: Vec<String> = out
        .by_regime
        .iter()
        .filter(|r| r.regime == "busy" || r.regime == "free")
        .map(|r| {
            format!(
                "{} {}",
                if r.regime == "busy" { trs!("en semaine de cours", "in school weeks") } else { trs!("en vacances", "on holiday") },
                fmt_fr::pct(r.mean_final_pct)
            )
        })
        .collect();
    if rb.len() == 2 {
        let s = rb.join(", ");
        let mut c = s.chars();
        let first = c.next().map(|f| f.to_uppercase().collect::<String>()).unwrap_or_default();
        parts.push(format!("{}{}.", first, c.as_str()));
    }
    let fills: Vec<f64> = used.iter().map(|w| w.fillup).filter(|f| *f >= FILLUP_MIN).collect();
    if !fills.is_empty() {
        parts.push(tr!(
            "Tu as brûlé le reste avant le reset {0} semaine{1} sur {2}, en moyenne {3} points.",
            "You burned what was left before the reset in {0} of {2} week{1}, {3} points on average.",
            fills.len(),
            if (if crate::lang::is_en() { used.len() } else { fills.len() }) > 1 { "s" } else { "" },
            used.len(),
            fmt_fr::amount(mean(&fills))
        ));
    }
    if p.beta0.is_some() && nl_share >= 0.05 {
        parts.push(tr!(
            "{} de ta consommation ne laisse aucune trace sur cette machine (sessions dans le cloud, web, mobile) : elle n'est visible que dans le compteur.",
            "{} of your usage leaves no trace on this machine (cloud, web and mobile sessions): it only shows in the meter.",
            fmt_fr::pct((nl_share * 100.0).round())
        ));
    }
    if out.verdict == "keep" && out.confidence != "high" {
        let smaller: Vec<&PlanSim> = out.by_plan.iter().filter(|s| s.price_eur < cur.price_eur - 1e-9 && sel(&s.plan)).collect();
        if !smaller.is_empty() && smaller.iter().all(|s| s.blocked_windows as f64 >= 0.5 * s.windows as f64) {
            out.confidence = "high".into();
        }
    }
    if out.verdict == "keep" {
        let next = out
            .by_plan
            .iter()
            .filter(|s| s.price_eur < cur.price_eur - 1e-9 && sel(&s.plan))
            .max_by(|a, b| a.price_eur.total_cmp(&b.price_eur));
        if let Some(s) = next {
            if !s.fits {
                let when = s.typical_block.as_ref().map(|t| tr!(", typiquement {t}", ", typically {t}")).unwrap_or_default();
                parts.push(tr!(
                    "Avec {}, tu aurais été bloqué {} semaine(s) sur {}{}.",
                    "With {}, you would have been blocked in {} of {} week(s){}.",
                    label_of(&s.plan),
                    s.blocked_windows,
                    s.windows,
                    when
                ));
            }
        }
    }
    out.body = parts.join(" ");
    out
}
