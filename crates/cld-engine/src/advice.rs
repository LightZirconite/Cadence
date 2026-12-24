//! The single most important message right now (spec section 11).

use crate::fmt_fr::{self, amount, pct};
use crate::types::*;
use crate::tz::Tz;

pub(crate) struct MeterAdv<'a> {
    pub key: &'a str,
    pub label: &'a str,
    /// The meter has samples of its own (estimated meters only raise danger codes).
    pub observed: bool,
    pub weekly: bool,
    pub primary: bool,
    pub u: f64,
    pub target: f64,
    pub end: i64,
    pub forecast: &'a Forecast,
    pub pace: &'a Pace,
    pub days: &'a [DayPlan],
    /// The last limit reset used in this window, if any.
    pub reset: Option<&'a ResetEvent>,
    /// For a scoped meter: the most of it the parent meter leaves room for before the reset.
    pub room_cap: Option<f64>,
}

impl MeterAdv<'_> {
    /// Points this meter is expected to leave unused that can really be spent.
    fn waste(&self) -> f64 {
        let w = self.forecast.waste_pts_p50;
        self.room_cap.map_or(w, |c| w.min(c))
    }
}

fn severity(m: &MeterAdv, now: i64) -> u8 {
    let f = m.forecast;
    // A meter Cadence does not see (no reading of its own) never sets the headline: its
    // forecast is a guess from the parent meter.
    if !m.observed {
        return 0;
    }
    // Only being blocked early is a danger: a meter that reaches 100 at the very end of its
    // window ("full") is what the user is aiming for.
    match f.outcome.as_str() {
        "blocked" => 5,
        "will_block" => 4,
        "may_block" => 3,
        "full" | "unknown" => 0,
        _ if m.end - now <= 86_400 && m.waste() >= 5.0 => 2,
        _ if m.waste() >= 8.0 => 1,
        _ => 0,
    }
}

/// "Reset utilisé mardi : ton compteur est reparti de zéro. " when a limit reset was used in this
/// window, so that the drop is never left unexplained.
fn reset_note(m: &MeterAdv, tz: &Tz, now: i64) -> String {
    let Some(r) = m.reset else { return String::new() };
    let (d, h) = fmt_fr::day_and_hour(tz, r.ts, now);
    if r.to_pct < 1.0 {
        tr!("Reset utilisé {d} vers {h} : ton compteur est reparti de zéro. ", "Reset used {d} around {h}: your meter started again from zero. ")
    } else {
        tr!(
            "Reset utilisé {d} vers {h} : {} rendus. ",
            "Reset used {d} around {h}: {} given back. ",
            fmt_fr::points(r.given_back_pts)
        )
    }
}

fn mode_label(modes: &ModesOutput, mode: &str) -> String {
    modes.rows.iter().find(|r| r.mode == mode).map(|r| r.label.clone()).unwrap_or_else(|| mode.to_string())
}

/// "samedi", "samedi et dimanche", "vendredi, samedi et dimanche".
fn list_fr(names: &[String]) -> String {
    match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        n => tr!("{} et {}", "{} and {}", names[..n - 1].join(", "), names[n - 1]),
    }
}

fn day_name(d: &DayPlan, tz: &Tz, day_start_hour: u8) -> String {
    if d.when == "today" {
        trs!("aujourd'hui", "today").into()
    } else {
        fmt_fr::weekday(tz.local(tz.rollover_before(d.start, day_start_hour)).wd).into()
    }
}

/// The day modes still ahead, as the projection counts them: "samedi et dimanche à fond",
/// "absent lundi, mardi et mercredi", or both.
fn modes_clause(m: &MeterAdv, tz: &Tz, day_start_hour: u8) -> Option<String> {
    let of = |mode: &str| -> Vec<String> {
        m.days.iter().filter(|d| d.when != "past" && d.mode == mode).map(|d| day_name(d, tz, day_start_hour)).collect()
    };
    let (intense, away) = (of("intense"), of("away"));
    let mut parts = Vec::new();
    if intense.len() > 4 {
        parts.push(tr!("{} jours à fond", "all out for {} days", intense.len()));
    } else if !intense.is_empty() {
        parts.push(tr!("{} à fond", "all out on {}", list_fr(&intense)));
    }
    if away.len() > 4 {
        parts.push(tr!("absent {} jours", "away for {} days", away.len()));
    } else if !away.is_empty() {
        parts.push(tr!("absent {}", "away {}", list_fr(&away)));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(trs!(" et ", " and ")))
    }
}

/// Sentences about the day plan (7.2), most important first: what today's spending does to the
/// following days, then the days marked "à fond" and what they can take.
fn day_sentences(m: &MeterAdv, tz: &Tz, day_start_hour: u8) -> Vec<String> {
    let mut out = Vec::new();
    let weekday = |d: &DayPlan| day_name(d, tz, day_start_hour);
    let today = m.days.iter().find(|d| d.when == "today");
    let fut: Vec<&DayPlan> = m.days.iter().filter(|d| d.when == "future" && d.mode != "away").collect();
    if let (Some(t), Some(next)) = (today, fut.first()) {
        let over = m.pace.today_spent_pts - t.planned_pts;
        let n = fut.len() as f64;
        let was = fut.iter().map(|d| d.planned_pts).sum::<f64>() / n;
        let now = fut.iter().map(|d| d.budget_pts).sum::<f64>() / n;
        let freed: f64 = fut.iter().map(|d| d.budget_pts - d.planned_pts).sum();
        if over >= 1.0 && now <= was - 0.5 && amount(was) != amount(now) {
            out.push(tr!(
                "Tu as dépassé de {} aujourd'hui : les jours suivants passent en moyenne de {} à {}",
                "You went {} over today: the following days drop on average from {} to {}",
                fmt_fr::points(over),
                amount(was),
                fmt_fr::points(now)
            ));
        } else if over < 0.0 && freed >= 1.0 && amount(next.budget_pts) != amount(next.planned_pts) {
            let when = if next.start == t.end { trs!("demain", "tomorrow").to_string() } else { weekday(next) };
            out.push(tr!(
                "Tu as {} d'avance : {} passe à {}",
                "You are {} ahead: {} goes up to {}",
                fmt_fr::points(freed),
                when,
                amount(next.budget_pts)
            ));
        }
    }
    let intense: Vec<&DayPlan> = m.days.iter().filter(|d| d.when != "past" && d.mode == "intense").collect();
    let room: f64 = intense.iter().map(|d| if d.when == "today" { m.pace.today_budget_pts } else { d.budget_pts }).sum();
    if !intense.is_empty() && room >= 1.0 {
        let names: Vec<String> = intense.iter().map(|d| weekday(d)).collect();
        out.push(tr!(
            "{} à fond : tu peux y mettre {}",
            "{} all out: you can put {} into it",
            fmt_fr::capitalize(&list_fr(&names)),
            fmt_fr::points(room)
        ));
    }
    out
}

pub(crate) fn no_data() -> Advice {
    Advice {
        tone: "info".into(),
        code: "no_data".into(),
        meter: String::new(),
        title: trs!("Pas encore de mesure du quota", "No quota reading yet").into(),
        body: trs!(
            "Aucune mesure du quota n'a encore été reçue : ouvre Claude ou lance une session pour en obtenir une.",
            "No quota reading has been received yet: open Claude or start a session to get one."
        )
        .into(),
        actions: Vec::new(),
    }
}

pub(crate) fn advise(meters: &[MeterAdv], modes: &ModesOutput, tz: &Tz, now: i64, day_start_hour: u8) -> Advice {
    if meters.is_empty() || meters.iter().all(|m| !m.observed && m.forecast.method == "none") {
        return no_data();
    }
    let sev: Vec<u8> = meters.iter().map(|m| severity(m, now)).collect();
    let top = sev.iter().copied().max().unwrap_or(0);
    // Ties go to the primary meter, except for the risk codes: the meter expected to hit 100
    // first is the one to talk about (often the Fable-scoped one).
    let first_hit = if top == 4 || top == 3 {
        (0..meters.len())
            .filter(|&i| sev[i] == top)
            .filter_map(|i| meters[i].forecast.hit_ts_p50.map(|t| (t, !meters[i].primary, i)))
            .min()
            .map(|x| x.2)
    } else {
        None
    };
    let idx = first_hit
        .or_else(|| (0..meters.len()).find(|&i| sev[i] == top && meters[i].primary))
        .or_else(|| (0..meters.len()).find(|&i| sev[i] == top))
        .unwrap_or(0);
    let m = &meters[idx];
    let f = m.forecast;
    let p = m.pace;
    let fin_txt = if m.weekly { trs!("en fin de semaine", "at the end of the week") } else { trs!("en fin de fenêtre", "at the end of the window") };
    // The meter stops at 100: past it the forecast is demand that would be refused, so the
    // range does not print figures like "300 %".
    let range = if f.p10 >= 100.0 {
        tr!("au moins 100{}", "at least 100{}", fmt_fr::pct_sign())
    } else if f.p90 > 100.0 {
        tr!("entre {} et plus de 100{}", "between {} and over 100{}", pct(f.p10), fmt_fr::pct_sign())
    } else {
        tr!("entre {} et {}", "between {} and {}", pct(f.p10), pct(f.p90))
    };
    // For a scoped meter, the advice proposes a mode that does not count against it.
    let rec = if m.primary {
        modes.recommended.as_ref().map(|r| mode_label(modes, r))
    } else {
        modes
            .rows
            .iter()
            .find(|r| r.verdict == "ok" && !r.rates.iter().any(|x| x.meter == m.key))
            .map(|r| r.label.clone())
            .or_else(|| modes.recommended.as_ref().map(|r| mode_label(modes, r)))
    };
    let reset_rel = fmt_fr::relative(m.end - now);
    let reset_abs = fmt_fr::absolute(tz, m.end);
    let day_lines = day_sentences(m, tz, day_start_hour);
    // the projection counts the days the user declared: say which
    let clause = modes_clause(m, tz, day_start_hour);
    let mut a = Advice { meter: m.key.to_string(), ..Default::default() };
    match top {
        5 => {
            a.tone = "danger".into();
            a.code = "limit_reached".into();
            a.title = tr!("Limite atteinte · {}", "Limit reached · {}", m.label);
            a.body = tr!("Tu es à 100{}. Reset {} ({}).", "You are at 100{}. Resets {} ({}).", fmt_fr::pct_sign(), reset_rel, reset_abs);
            let fallback = modes
                .rows
                .iter()
                .find(|r| r.verdict == "ok" && !r.rates.iter().any(|x| x.meter == m.key))
                .map(|r| r.label.clone());
            a.actions.push(match fallback {
                Some(l) => tr!("Passe sur {l} en attendant", "Switch to {l} in the meantime"),
                None => tr!("Attends le reset ({reset_rel})", "Wait for the reset ({reset_rel})"),
            });
        }
        4 | 3 => {
            a.tone = if top == 4 { "danger" } else { "warn" }.into();
            a.code = if top == 4 { "will_hit" } else { "may_hit" }.into();
            a.title = if top == 4 {
                match f.hit_ts_p50 {
                    Some(t) => {
                        let (d, h) = fmt_fr::day_and_hour(tz, t, now);
                        tr!("100{} atteint {} vers {}", "100{} reached {} around {}", fmt_fr::pct_sign(), d, h)
                    }
                    None => tr!("Tu vas dépasser 100{}", "You will go over 100{}", fmt_fr::pct_sign()),
                }
            } else {
                tr!("Risque d'être bloqué : {}", "Risk of being blocked: {}", pct((f.p_block * 100.0).round()))
            };
            let cl = clause.as_ref().map(|c| format!(", {c},")).unwrap_or_default();
            a.body = if f.p50 > 100.0 {
                tr!(
                    "À ton rythme habituel{cl} il te faudrait {} du quota d'ici le reset ({reset_abs}) : tu serais bloqué avant.",
                    "At your usual pace{cl} you would need {} of the quota by the reset ({reset_abs}): you would be blocked before then.",
                    pct(f.p50)
                )
            } else {
                tr!(
                    "À ton rythme habituel{cl} la semaine finirait vers {} ({range}), avec {} de risque d'être bloqué avant le reset ({reset_abs}).",
                    "At your usual pace{cl} the week would end around {} ({range}), with a {} risk of being blocked before the reset ({reset_abs}).",
                    pct(f.p50),
                    pct((f.p_block * 100.0).round())
                )
            };
            a.body.insert_str(0, &reset_note(m, tz, now));
            // the pace of the last 24 hours, only when it tells another story than the usual rhythm
            let differs = |r: f64| p.runway_days_usual.is_none_or(|u| (r - u).abs() > f64::max(0.5, 0.25 * u));
            if let Some(r) = p.runway_days_recent.filter(|r| *r * 86_400.0 < (m.end - now) as f64 && differs(*r)) {
                a.body.push_str(&tr!(
                    " Au rythme des dernières 24{}h, 100{} {}.",
                    " At the pace of the last 24{}h, 100{} {}.",
                    fmt_fr::NBSP,
                    fmt_fr::pct_sign(),
                    fmt_fr::relative((r * 86_400.0).round() as i64)
                ));
            }
            if let Some(t) = p.throttle.filter(|t| *t < 0.95) {
                a.actions.push(tr!("Réduis ton rythme de {}", "Slow down by {}", pct(((1.0 - t) * 100.0).round())));
            }
            match (&modes.recommended, &modes.current) {
                (Some(r), Some(c)) if m.primary && r == c => {
                    a.actions.push(tr!("Garde {} : ce mode tient jusqu'au reset", "Keep {}: this mode lasts until the reset", mode_label(modes, c)));
                }
                _ => {
                    if let Some(r) = &rec {
                        a.actions.push(tr!("Passe en {r}", "Switch to {r}"));
                    }
                }
            }
            a.actions.extend(day_lines);
            if p.days_remaining >= 1.0 {
                a.actions.push(tr!(
                    "Au plus {} par jour en moyenne jusqu'au reset",
                    "At most {} per day on average until the reset",
                    fmt_fr::points(p.max_pts_per_day)
                ));
            }
            a.actions.push(tr!("Budget pour aujourd'hui : {}", "Today's budget: {}", fmt_fr::points(p.today_budget_pts)));
        }
        2 => {
            a.tone = "opportunity".into();
            a.code = "burn_before_reset".into();
            let left = (100.0 - m.u).max(0.0);
            a.title = tr!("{} points à utiliser avant {}", "{} points to use before {}", amount(left), reset_abs);
            a.body = tr!(
                "{}À ton rythme tu en utiliserais environ {} : {} seraient perdus au reset. Vise 100{}.",
                "{}At your pace you would use about {}: {} would be lost at the reset. Aim for 100{}.",
                reset_note(m, tz, now),
                amount((f.p50 - m.u).max(0.0)),
                amount(m.waste()),
                fmt_fr::pct_sign()
            );
            let hours = ((m.end - now) as f64 / 3600.0).max(0.25);
            let needed = (m.target - m.u).max(0.0) / hours;
            let rate = modes.recommended.as_ref().and_then(|r| {
                modes.rows.iter().find(|x| &x.mode == r).and_then(|x| x.rates.iter().find(|q| q.meter == m.key)).map(|q| q.pts_per_h)
            });
            a.actions.push(match (rate.filter(|r| *r > 0.0), &rec) {
                (Some(r), Some(l)) => tr!(
                    "Il faut environ {} points par heure : {} sessions {} en parallèle jusqu'au reset",
                    "You need about {} points per hour: {} {} sessions in parallel until the reset",
                    amount(needed),
                    (needed / r).ceil().max(1.0) as u32,
                    l
                ),
                _ => tr!("Il faut environ {} points par heure jusqu'au reset", "You need about {} points per hour until the reset", amount(needed)),
            });
        }
        1 => {
            a.tone = "opportunity".into();
            a.code = "under_use".into();
            a.title = tr!("Tu vas laisser environ {} inutilisés", "You will leave about {} unused", pct(m.waste()));
            a.body = tr!(
                "{}Projection {}{} : {} ({}).",
                "{}Projection {}{}: {} ({}).",
                reset_note(m, tz, now),
                fin_txt,
                clause.as_ref().map(|c| format!(" ({c})")).unwrap_or_default(),
                pct(f.p50),
                range
            );
            if let Some(t) = p.throttle.filter(|t| *t > 1.0) {
                a.actions.push(tr!("Tu peux consommer {}× ton rythme habituel", "You can use {}× your usual pace", fmt_fr::num(t, 1)));
            }
            if let Some(r) = &rec {
                a.actions.push(tr!("Mode conseillé : {r}", "Suggested mode: {r}"));
            }
            a.actions.extend(day_lines);
            if p.days_remaining >= 1.0 && a.actions.len() < 2 {
                a.actions.push(tr!(
                    "Tu peux dépenser environ {} par jour jusqu'au reset",
                    "You can spend about {} per day until the reset",
                    fmt_fr::points(p.max_pts_per_day)
                ));
            }
            if let Some(mx) = &modes.mix {
                if a.actions.len() < 3 {
                    a.actions.push(mx.text.clone());
                }
            }
        }
        _ if f.outcome == "full" && m.observed => {
            a.tone = "ok".into();
            a.code = "full_use".into();
            if m.u >= 99.5 {
                a.title = tr!("100{} utilisés, reset {}", "100{} used, resets {}", fmt_fr::pct_sign(), reset_rel);
                a.body = tr!(
                    "Tu as utilisé tout ton quota juste avant le reset ({reset_abs}) : rien n'est perdu.",
                    "You used your whole quota right before the reset ({reset_abs}): nothing is lost."
                );
            } else {
                a.title = tr!("Tu finis pile à 100{}", "You finish right at 100{}", fmt_fr::pct_sign());
                let when = f.hit_ts_p50.map(|t| {
                    let (d, h) = fmt_fr::day_and_hour(tz, t, now);
                    tr!(" {d} vers {h}", " {d} around {h}")
                });
                a.body = tr!(
                    "{}À ton rythme tu atteins 100{}{}, juste avant le reset ({reset_abs}) : tout ton quota est utilisé, continue.",
                    "{}At your pace you reach 100{}{}, right before the reset ({reset_abs}): your whole quota gets used, keep going.",
                    reset_note(m, tz, now),
                    fmt_fr::pct_sign(),
                    when.unwrap_or_default()
                );
                let left = (100.0 - m.u).max(0.0);
                if m.end - now <= 86_400 {
                    let hours = ((m.end - now) as f64 / 3600.0).max(0.25);
                    a.actions.push(tr!(
                        "Encore {} à utiliser : environ {} par heure jusqu'au reset",
                        "{} still to use: about {} per hour until the reset",
                        fmt_fr::points(left),
                        amount(left / hours)
                    ));
                }
                a.actions.extend(day_lines);
            }
        }
        _ => {
            a.tone = "ok".into();
            a.code = "on_track".into();
            a.title = trs!("Bon rythme", "On track").into();
            a.body = tr!(
                "{}Projection{} : {} {} ({}). Reset {}.",
                "{}Projection{}: {} {} ({}). Resets {}.",
                reset_note(m, tz, now),
                clause.as_ref().map(|c| format!(" ({c})")).unwrap_or_default(),
                pct(f.p50),
                fin_txt,
                range,
                reset_rel
            );
            a.actions.extend(day_lines);
        }
    }
    a.actions.truncate(3);
    a
}
