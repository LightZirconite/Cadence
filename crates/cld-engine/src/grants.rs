//! Limit resets the user holds ("Reset for free" in Claude's usage settings) and what to do
//! with each of them now.
//!
//! Claude grants such resets now and then (a model launch, an incident). A weekly reset puts
//! every weekly meter back to zero at once; a scoped one (Fable) gives back only what was spent
//! on those models: its own meter restarts from zero and the all-models meter falls by
//! `share x that meter`. The weekly slot does not move. A reset is worth the points on the meter
//! when it is used, so the best moment is when the meter is at its highest: at 100 %, or just
//! before the reset expires. Used right before the weekly slot it is wasted.
//!
//! A reset can be planned on a day of the week, like the "away" and "intense" day modes. Its
//! worth that day is counted in capacity, not in habit (at the usual rhythm a week fits in one
//! allowance, with or without a reset): `C` being what the user can consume in a week when
//! pushing (the record day of the history scaled to a week by the rhythm) and `A0` the rhythm
//! of the window, the meter can be at `then = min(100, U + C (A0(r) - A0(x)))`
//! when the reset is used, and `after = min(100, C (1 - A0(r)))` points of the fresh allowance
//! can still be consumed before the weekly slot. The reset adds `then + after - 100` points:
//! used too early it throws away what was not consumed yet, too late it gives back points
//! there is no time left to use.
//!
//! Nothing here reads the grants from Claude (no surface exposes them): the user declares them,
//! and the core removes one when the meter shows it was used (`MeterOutput::resets`).

use crate::fmt_fr::{self, amount, pct};
use crate::pace;
use crate::types::*;
use crate::tz::Tz;
use crate::util::*;

pub(crate) struct MeterG<'a> {
    pub key: &'a str,
    pub parent: Option<&'a str>,
    pub share: Option<f64>,
    pub weekly: bool,
    pub primary: bool,
    /// The meter has readings of its own in this window.
    pub observed: bool,
    pub u: f64,
    pub end: i64,
    pub target: f64,
    pub forecast: &'a Forecast,
    pub pace: &'a Pace,
    /// [ts, p10, p50, p90] from now to the end of the window.
    pub fan: &'a [[f64; 4]],
    pub start: i64,
    /// Elapsed hours of the window.
    pub x_h: f64,
    /// Cumulative rhythm of the window (day modes applied).
    pub a0: &'a [f64],
    /// What the user can consume in a week when pushing, at least 100.
    pub c_week: f64,
    pub days: &'a [DayPlan],
}

pub(crate) struct Gain {
    /// Points the reset adds to what can be consumed before the weekly slot (0..100).
    pub gain: f64,
    /// Meter value when it is used, spending freely until then.
    pub then: f64,
    /// Points of the fresh allowance there is time to consume after it.
    pub after: f64,
}

/// What a weekly limit reset used `r_h` hours into the window brings (module header).
pub(crate) fn weekly_gain(a0: &[f64], x_h: f64, u: f64, c_week: f64, r_h: f64) -> Gain {
    let r = r_h.max(x_h);
    let (ax, ar) = (pace::at(a0, x_h), pace::at(a0, r));
    let then = (u + c_week * (ar - ax).max(0.0)).min(100.0);
    let after = (c_week * (1.0 - ar).max(0.0)).min(100.0);
    Gain { gain: clampf(then + after - 100.0, 0.0, 100.0), then, after }
}

/// The same for a day of the plan, from `h0` to `h1` hours into the window: used at its start,
/// except today, where the reset waits for the meter to reach 100, tonight at the latest (the
/// better of now and the end of the day).
pub(crate) fn weekly_gain_day(a0: &[f64], x_h: f64, u: f64, c_week: f64, h0: f64, h1: f64) -> Gain {
    let at_start = weekly_gain(a0, x_h, u, c_week, h0);
    if h0 > x_h {
        return at_start;
    }
    let tonight = weekly_gain(a0, x_h, u, c_week, h1);
    if tonight.gain > at_start.gain {
        tonight
    } else {
        at_start
    }
}

/// The day of the plan the user chose for a reset, while it is not over.
fn planned_day<'a>(m: &MeterG<'a>, at: Option<i64>) -> Option<&'a DayPlan> {
    let at = at?;
    m.days.iter().find(|d| d.start <= at && at < d.end && d.when != "past")
}

/// "aujourd'hui", "samedi".
fn day_word(d: &DayPlan, tz: &Tz) -> String {
    if d.when == "today" {
        "aujourd'hui".into()
    } else {
        fmt_fr::weekday(tz.local(d.start).wd).into()
    }
}

/// Under this many points a reset gives back nothing worth a click.
const WORTH_PTS: f64 = 5.0;
/// A reset expiring within this delay is used now or lost.
const LAST_CALL_S: i64 = 6 * HOUR;
/// This close to the weekly slot a reset is better kept for the next week.
const TOO_LATE_S: i64 = 3 * HOUR;

/// Median projected meter value at `t`.
fn projected(fan: &[[f64; 4]], t: i64, u: f64) -> f64 {
    let t = t as f64;
    match fan.iter().position(|r| r[0] >= t) {
        None => fan.last().map(|r| r[2]).unwrap_or(u),
        Some(0) => fan[0][2],
        Some(i) => {
            let (a, b) = (fan[i - 1], fan[i]);
            a[2] + (b[2] - a[2]) * sdiv(t - a[0], b[0] - a[0])
        }
    }
    .clamp(u.min(100.0), 100.0)
}

fn family_of(kind: &str) -> Option<&str> {
    kind.strip_prefix("scoped:").map(str::trim).filter(|f| !f.is_empty())
}

/// "prévu samedi vers 15 h" when the meter is more likely than not to reach 100.
fn hit_clause(m: &MeterG, tz: &Tz, now: i64) -> String {
    match m.forecast.hit_ts_p50 {
        Some(t) => {
            let (d, h) = fmt_fr::day_and_hour(tz, t, now);
            format!(" (prévu {d} vers {h})")
        }
        None => String::new(),
    }
}

fn expiry_clause(x: Option<i64>, tz: &Tz) -> String {
    x.map(|x| format!(" Il expire {}.", fmt_fr::absolute(tz, x))).unwrap_or_default()
}

/// "Avec lui : 133 points d'ici le reset, environ 31 par jour." A weekly reset used at 100 %
/// adds a whole allowance to what is left.
fn with_it(m: &MeterG, now: i64) -> String {
    let left = (m.target - m.u).max(0.0);
    let with = (100.0 - m.u).max(0.0) + m.target;
    if m.end - now < DAY {
        return String::new();
    }
    // the per-day figure of the plan, scaled: it already counts the days marked away or intense
    let per_day = if left > 1.0 && m.pace.max_pts_per_day > 0.0 {
        m.pace.max_pts_per_day * with / left
    } else {
        with / m.pace.days_remaining.max(1.0)
    };
    format!(" Avec lui : {} d'ici le reset de la semaine, environ {} par jour.", fmt_fr::points(with), amount(per_day))
}

struct Verdict {
    action: &'static str,
    /// A few words for a chip or an action line: "à utiliser maintenant".
    summary: String,
    advice: String,
    use_by: Option<i64>,
    gives_back: Vec<MeterValue>,
    /// 0 = act now, 1 = act before it expires (or a plan to revise), 2 = keep for a limit that
    /// is coming (or a plan that holds), 3 = nothing to do.
    rank: u8,
    planned_at: Option<i64>,
    plan: Option<GrantPlan>,
}

fn weekly(m: &MeterG, all: &[MeterG], x: Option<i64>, planned_at: Option<i64>, tz: &Tz, now: i64) -> Verdict {
    let gives_back: Vec<MeterValue> =
        all.iter().filter(|o| o.weekly && o.observed).map(|o| MeterValue { meter: o.key.to_string(), pct: r2(o.u.min(100.0)) }).collect();
    let expires_first = x.is_some_and(|x| x <= m.end);
    let v = |action, rank, summary: String, advice: String, use_by| Verdict {
        action,
        summary,
        advice,
        use_by,
        gives_back: gives_back.clone(),
        rank,
        planned_at: None,
        plan: None,
    };
    let nb = fmt_fr::NBSP;
    let at_limit = format!("à garder pour quand tu atteins 100{nb}%");
    if m.u >= 99.5 {
        if m.end - now <= TOO_LATE_S && !expires_first {
            let slot = fmt_fr::relative(m.end - now);
            return v("hold", 3, "à garder pour la semaine suivante".into(), format!("La semaine repart de zéro {slot} : garde ton reset pour la suivante."), None);
        }
        return v("now", 0, "à utiliser maintenant".into(), format!("Tu es à 100{nb}% : utilise-le maintenant, le compteur repart de zéro."), x);
    }
    if let Some(x) = x.filter(|x| *x - now <= LAST_CALL_S) {
        let rel = fmt_fr::relative(x - now);
        return if m.u >= WORTH_PTS {
            v(
                "now",
                0,
                format!("à utiliser maintenant, il expire {rel}"),
                format!("Il expire {rel} : utilise-le maintenant, il te rend {}. Sinon il est perdu.", fmt_fr::points(m.u)),
                Some(x),
            )
        } else {
            v("hold", 3, format!("expire {rel}, sans effet"), format!("Il expire {rel} et le compteur est presque vide : il ne te rendrait rien."), Some(x))
        };
    }
    // The user chose a day: say what the reset brings and loses there, and name a better day.
    if let Some(day) = planned_day(m, planned_at) {
        let at = day.start.max(now);
        let word = day_word(day, tz);
        let hours = |t: i64| (t - m.start) as f64 / 3600.0;
        if let Some(x) = x.filter(|x| *x <= at) {
            let mut out = v(
                "soon",
                1,
                format!("prévu {word}, après son expiration"),
                format!("Tu l'as prévu {word}, mais il expire {} : avance-le.", fmt_fr::absolute(tz, x)),
                Some(x),
            );
            out.planned_at = Some(day.start);
            out.plan = Some(GrantPlan { at, verdict: "expired".into(), lost_pts: 100.0, ..Default::default() });
            return out;
        }
        let today = day.when == "today";
        let g = weekly_gain_day(m.a0, m.x_h, m.u, m.c_week, hours(day.start), hours(day.end));
        // the best of the days left (the earliest among equals), before the expiry
        let mut best: Option<(f64, &DayPlan)> = None;
        for d in m.days.iter().filter(|d| d.when != "past" && x.is_none_or(|x| d.start.max(now) < x)) {
            let gd = weekly_gain_day(m.a0, m.x_h, m.u, m.c_week, hours(d.start), hours(d.end)).gain;
            if best.is_none_or(|b| gd > b.0 + 1e-9) {
                best = Some((gd, d));
            }
        }
        let better = best.filter(|b| b.0 >= g.gain + 10.0 && b.1.start != day.start);
        let useless = g.gain < 10.0 && better.is_none();
        let exp = expiry_clause(x, tz);
        let mut advice = if useless {
            format!(
                "Prévu {word} : il ne t'apporterait presque rien cette semaine, il ne reste pas assez de temps pour consommer ce qu'il rend. Garde-le pour une semaine plus chargée.{exp}"
            )
        } else {
            let mut s = if today {
                format!(
                    "Prévu aujourd'hui : utilise-le quand ton compteur atteint 100{nb}%, ce soir au plus tard. Jusqu'à {} de plus à consommer avant le reset de la semaine.",
                    fmt_fr::points(g.gain)
                )
            } else {
                format!("Prévu {word} : jusqu'à {} de plus à consommer avant le reset de la semaine.", fmt_fr::points(g.gain))
            };
            if g.then < 90.0 {
                let when = if today { "ce soir" } else { "à ce moment-là" };
                s.push_str(&format!(" Ton compteur ne sera que vers {} {when}, même en poussant : le reste est perdu.", pct(g.then)));
            }
            if g.after < 90.0 {
                s.push_str(&format!(" Après lui, il reste le temps d'utiliser environ {}.", fmt_fr::points(g.after)));
            }
            if let Some((bg, bd)) = better {
                s.push_str(&format!(" Meilleur jour : {} (jusqu'à {}).", day_word(bd, tz), fmt_fr::points(bg)));
            }
            s
        };
        if m.forecast.hit_ts_p50.is_some_and(|t| t < at) {
            advice.push_str(&format!(" À ton rythme tu atteins 100{nb}%{} avant ce jour : utilise-le à ce moment-là.", hit_clause(m, tz, now)));
        }
        let summary = if useless {
            format!("prévu {word} : presque sans effet")
        } else {
            let mut s = format!("prévu {word} : jusqu'à +{}{nb}pts", amount(g.gain));
            if let Some((_, bd)) = better {
                s.push_str(&format!(", {} serait mieux", day_word(bd, tz)));
            }
            s
        };
        let poor = useless || better.is_some();
        let mut out = v("planned", if poor { 1 } else { 2 }, summary, advice, None);
        out.planned_at = Some(day.start);
        out.plan = Some(GrantPlan {
            at,
            gain_pts: r2(g.gain),
            meter_then_pct: r2(g.then),
            usable_after_pts: r2(g.after),
            lost_pts: r2(100.0 - g.gain),
            best_at: better.map(|b| b.1.start.max(now)),
            best_gain_pts: r2(best.map(|b| b.0).unwrap_or(g.gain)),
            verdict: if poor { "poor" } else { "good" }.into(),
        });
        return out;
    }
    if let Some(x) = x.filter(|_| expires_first) {
        let later = projected(m.fan, x, m.u);
        let at_hit = if m.forecast.hit_ts_p50.is_some_and(|t| t < x) { hit_clause(m, tz, now) } else { String::new() };
        let gain = if later >= m.u + 3.0 {
            format!("il te rendrait {} maintenant, environ {} si tu attends", fmt_fr::points(m.u), amount(later))
        } else {
            format!("il te rendrait {}", fmt_fr::points(m.u))
        };
        let when = fmt_fr::absolute(tz, x);
        return v(
            "soon",
            1,
            format!("à utiliser avant {when}"),
            format!(
                "Il expire {when}, avant le reset de la semaine. Utilise-le dès que tu atteins 100{nb}%{at_hit}, au plus tard juste avant son expiration : {gain}.{}",
                with_it(m, now)
            ),
            Some(x),
        );
    }
    let exp = expiry_clause(x, tz);
    if m.forecast.p_hit >= 0.5 {
        return v(
            "hold",
            2,
            at_limit,
            format!("Garde-le pour le moment où tu atteins 100{nb}%{} : il te rendra toute la semaine.{}{exp}", hit_clause(m, tz, now), with_it(m, now)),
            None,
        );
    }
    if m.forecast.p_hit >= 0.2 {
        return v(
            "hold",
            2,
            at_limit,
            format!(
                "Garde-le : si tu atteins 100{nb}% cette semaine ({} de risque), utilise-le à ce moment-là.{exp}",
                pct((m.forecast.p_hit * 100.0).round())
            ),
            None,
        );
    }
    v("hold", 3, "à garder".into(), format!("Rien ne presse : garde-le pour une semaine où tu atteins la limite.{exp}"), None)
}

fn scoped(fam: &str, all: &[MeterG], x: Option<i64>, planned_at: Option<i64>, tz: &Tz, now: i64) -> Verdict {
    let name = fmt_fr::family_name(fam);
    let key = format!("weekly_scoped:{fam}");
    let nb = fmt_fr::NBSP;
    let Some(s) = all.iter().find(|m| m.key == key && m.observed) else {
        // The meter is not measured: the worth of the reset is unknown, only its deadline is.
        let (action, rank, summary, advice) = match x {
            Some(x) if x - now <= LAST_CALL_S => {
                let rel = fmt_fr::relative(x - now);
                (
                    "now",
                    0,
                    format!("à utiliser maintenant, il expire {rel}"),
                    format!("Il expire {rel} : utilise-le maintenant si tu as utilisé {name} cette semaine (compteur {name} non mesuré)."),
                )
            }
            Some(x) => (
                "hold",
                3,
                "compteur non mesuré".to_string(),
                format!("Compteur {name} non mesuré : Cadence ne sait pas ce qu'il rendrait. Il expire {}.", fmt_fr::absolute(tz, x)),
            ),
            None => ("hold", 3, "compteur non mesuré".to_string(), format!("Compteur {name} non mesuré : Cadence ne sait pas ce qu'il rendrait.")),
        };
        return Verdict { action, summary, advice, use_by: x.filter(|_| action == "now"), gives_back: Vec::new(), rank, planned_at: None, plan: None };
    };
    let parent = s.parent.and_then(|pk| all.iter().find(|m| m.key == pk));
    let share = s.share.filter(|v| v.is_finite() && *v > 0.0);
    let back_parent = share.map(|sh| (sh * s.u.min(100.0)).min(parent.map(|p| p.u).unwrap_or(f64::MAX)));
    let mut gives_back = vec![MeterValue { meter: s.key.to_string(), pct: r2(s.u.min(100.0)) }];
    if let (Some(p), Some(b)) = (parent, back_parent) {
        gives_back.push(MeterValue { meter: p.key.to_string(), pct: r2(b) });
    }
    let v = |action, rank, summary: String, advice: String, use_by| Verdict {
        action,
        summary,
        advice,
        use_by,
        gives_back: gives_back.clone(),
        rank,
        planned_at: None,
        plan: None,
    };
    let worth = match back_parent {
        Some(b) => format!("il remet le compteur {name} à zéro et rend {} à la semaine", fmt_fr::points(b)),
        None => format!("il remet le compteur {name} à zéro"),
    };
    let at_limit = format!("à garder pour quand {name} atteint 100{nb}%");
    let expires_first = x.is_some_and(|x| x <= s.end);
    let parent_full = parent.is_some_and(|p| p.u >= 99.5) && back_parent.is_some_and(|b| b >= WORTH_PTS);
    if s.u >= 99.5 || parent_full {
        if s.end - now <= TOO_LATE_S && !expires_first {
            return v(
                "hold",
                3,
                "à garder pour la semaine suivante".into(),
                format!("La semaine repart de zéro {} : garde ton reset {name} pour la suivante.", fmt_fr::relative(s.end - now)),
                None,
            );
        }
        let what = if s.u >= 99.5 { format!("{name} est à 100{nb}%") } else { format!("Tu es à 100{nb}%") };
        return v("now", 0, "à utiliser maintenant".into(), format!("{what} : utilise-le maintenant, {worth}."), x);
    }
    if let Some(x) = x.filter(|x| *x - now <= LAST_CALL_S) {
        let rel = fmt_fr::relative(x - now);
        return if s.u >= WORTH_PTS {
            v("now", 0, format!("à utiliser maintenant, il expire {rel}"), format!("Il expire {rel} : utilise-le maintenant, {worth}. Sinon il est perdu."), Some(x))
        } else {
            v("hold", 3, format!("expire {rel}, sans effet"), format!("Il expire {rel} et tu n'as presque pas utilisé {name} : il ne te rendrait rien."), Some(x))
        };
    }
    // The user chose a day: what it gives back then, and whether there is time left to use it.
    if let Some(day) = planned_day(s, planned_at) {
        let at = day.start.max(now);
        let word = day_word(day, tz);
        if let Some(x) = x.filter(|x| *x <= at) {
            let mut out = v(
                "soon",
                1,
                format!("prévu {word}, après son expiration"),
                format!("Tu l'as prévu {word}, mais il expire {} : avance-le.", fmt_fr::absolute(tz, x)),
                Some(x),
            );
            out.planned_at = Some(day.start);
            out.plan = Some(GrantPlan { at, verdict: "expired".into(), ..Default::default() });
            return out;
        }
        let then = projected(s.fan, at, s.u);
        let back = share.map(|sh| sh * then).unwrap_or(0.0);
        let after = parent.map(|p| (p.c_week * (1.0 - pace::at(p.a0, ((at - p.start) as f64 / 3600.0).max(p.x_h))).max(0.0)).min(100.0));
        let gain = after.map(|a| back.min(a)).unwrap_or(back);
        let mut advice = format!(
            "Prévu {word} : {name} sera vers {} à ton rythme, il rendra environ {} à la semaine.",
            pct(then),
            fmt_fr::points(back)
        );
        if let Some(a) = after.filter(|a| *a < back - 5.0) {
            advice.push_str(&format!(" Il ne restera le temps d'en utiliser qu'environ {}.", fmt_fr::points(a)));
        }
        if then < 30.0 {
            advice.push_str(&format!(" Plus {name} est haut quand tu l'utilises, plus il rend."));
        }
        let poor = gain < 5.0;
        let summary = if poor { format!("prévu {word} : presque sans effet") } else { format!("prévu {word} : environ +{}{nb}pts", amount(gain)) };
        let mut out = v("planned", if poor { 1 } else { 2 }, summary, advice, None);
        out.planned_at = Some(day.start);
        out.plan = Some(GrantPlan {
            at,
            gain_pts: r2(gain),
            meter_then_pct: r2(then),
            usable_after_pts: r2(after.unwrap_or(0.0)),
            lost_pts: r2((back - gain).max(0.0)),
            best_at: None,
            best_gain_pts: r2(gain),
            verdict: if poor { "poor" } else { "good" }.into(),
        });
        return out;
    }
    if let Some(x) = x.filter(|_| expires_first) {
        let when = fmt_fr::absolute(tz, x);
        return v(
            "soon",
            1,
            format!("à utiliser avant {when}"),
            format!("Il expire {when}, avant le reset de la semaine. Utilise-le avant, quand {name} est au plus haut : aujourd'hui {worth}."),
            Some(x),
        );
    }
    let exp = expiry_clause(x, tz);
    if s.forecast.p_hit >= 0.5 {
        return v("hold", 2, at_limit, format!("Garde-le pour le moment où {name} atteint 100{nb}%{}.{exp}", hit_clause(s, tz, now)), None);
    }
    if s.u >= 60.0 {
        return v("hold", 2, at_limit, format!("{name} est déjà à {} : garde-le pour le moment où il atteint 100{nb}%.{exp}", pct(s.u)), None);
    }
    v("hold", 3, "à garder".into(), format!("Rien ne presse : garde-le pour une semaine où {name} atteint la limite.{exp}"), None)
}

fn label_of(kind: &str) -> String {
    match family_of(kind) {
        Some(f) => format!("Reset {}", fmt_fr::family_name(f)),
        None => "Reset hebdomadaire".into(),
    }
}

pub(crate) fn advise(meters: &[MeterG], grants: &[ResetGrant], tz: &Tz, now: i64) -> ResetsOutput {
    let primary = meters.iter().find(|m| m.primary).or_else(|| meters.iter().find(|m| m.weekly));
    let mut rows: Vec<(u8, GrantOutput)> = Vec::new();
    for g in grants {
        let x = g.expires_at.filter(|x| *x > 0);
        if x.is_some_and(|x| x <= now) {
            continue;
        }
        let kind = g.kind.trim().to_ascii_lowercase();
        let mut v = match (family_of(&kind), primary) {
            (Some(f), _) => scoped(f, meters, x, g.planned_at, tz, now),
            (None, Some(p)) => weekly(p, meters, x, g.planned_at, tz, now),
            (None, None) => Verdict {
                action: "hold",
                summary: "à garder".into(),
                advice: format!("Pas encore de mesure du quota : Cadence dira quand l'utiliser.{}", expiry_clause(x, tz)),
                use_by: None,
                gives_back: Vec::new(),
                rank: 3,
                planned_at: None,
                plan: None,
            },
        };
        // planned for a later week: nothing to compute yet
        if let (None, Some(t), Some(p)) = (&v.plan, g.planned_at, primary) {
            if t >= p.end && x.is_none_or(|x| x > t) {
                v.advice.push_str(&format!(" Prévu {} : le calcul se fera quand cette semaine-là aura commencé.", fmt_fr::day_long(tz, t)));
                v.planned_at = Some(t);
            }
        }
        rows.push((
            v.rank,
            GrantOutput {
                id: g.id,
                label: label_of(&kind),
                kind,
                expires_at: x,
                gives_back: v.gives_back,
                action: v.action.into(),
                summary: v.summary,
                advice: v.advice,
                use_by: v.use_by,
                planned_at: v.planned_at,
                plan: v.plan,
            },
        ));
    }
    // the most pressing first, then the one that expires first
    rows.sort_by_key(|(rank, g)| (*rank, g.expires_at.unwrap_or(i64::MAX), g.id));
    let headline = match rows.first() {
        None => String::new(),
        Some((rank, g)) if *rank <= 2 => format!("{} {}", g.label, g.summary),
        Some(_) => {
            let n = rows.len();
            let soonest = rows.iter().filter_map(|(_, g)| g.expires_at).min();
            let exp = soonest.map(|x| format!(", le premier expire {}", fmt_fr::absolute(tz, x))).unwrap_or_default();
            format!("{n} reset{} en réserve{exp}", if n > 1 { "s" } else { "" })
        }
    };
    ResetsOutput { grants: rows.into_iter().map(|r| r.1).collect(), headline }
}

/// What the held resets change in the headline advice: with a reset in hand, reaching 100 % is
/// not a wall. Adds the action to take and softens a "danger" that the reset covers.
pub(crate) fn amend(advice: &mut Advice, resets: &ResetsOutput) {
    let applies = |g: &GrantOutput| match family_of(&g.kind) {
        Some(f) => advice.meter == format!("weekly_scoped:{f}") || g.gives_back.iter().any(|v| v.meter == advice.meter && v.pct >= WORTH_PTS),
        None => advice.meter.starts_with("weekly"),
    };
    let Some(g) = resets.grants.iter().find(|g| applies(g)) else {
        return;
    };
    let line = match (advice.code.as_str(), g.action.as_str()) {
        ("no_data", _) => return,
        // the user planned it on a day: the prognosis of that day comes first
        (_, "planned") => format!("{} {}", g.label, g.summary),
        ("limit_reached", "now") => format!("{} en réserve : {} (Réglages > Utilisation, dans Claude)", g.label, g.summary),
        ("limit_reached", _) => return,
        ("will_hit" | "may_hit", _) => format!("{} en réserve : {}", g.label, g.summary),
        (_, "now" | "soon") => format!("{} en réserve : {}", g.label, g.summary),
        _ => return,
    };
    if advice.code == "will_hit" && advice.tone == "danger" {
        // the limit is coming, but a reset covers it: a warning, not a wall
        advice.tone = "warn".into();
    }
    advice.actions.insert(0, line);
    advice.actions.truncate(3);
}
