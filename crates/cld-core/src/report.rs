//! Human outputs: `cld status`, `cld report`, `cld statusline`, `cld doctor`, the session-start hook.

use cld_engine::{tr, trs, EngineInput, EngineOutput};
use jiff::tz::TimeZone;

use crate::api;
use crate::model::*;
use crate::pipeline::{self, Core};
use crate::util::{self, fmt_pct};

/// What we can say about one meter, from the engine when it knows it, else from raw samples.
#[derive(Clone, Debug, Default)]
pub struct MeterView {
    pub key: String,
    pub label: String,
    pub used: f64,
    /// False when there is no observation in the current window (value unknown).
    pub known: bool,
    pub estimated: bool,
    /// p10, p50, p90 and the risk of being blocked before the reset.
    pub forecast: Option<(f64, f64, f64, f64)>,
    /// When 100 % is reached, if that would block the user (not when it is right before the reset).
    pub hit_ts: Option<i64>,
    pub window_end: Option<i64>,
    pub last_ts: i64,
    pub stale: bool,
}

pub fn meter_views(input: &EngineInput, out: &EngineOutput, now: i64) -> Vec<MeterView> {
    let mut v = Vec::new();
    for mi in &input.meters {
        if let Some(m) = out.meters.iter().find(|m| m.key == mi.key) {
            let f = &m.forecast;
            v.push(MeterView {
                key: m.key.clone(),
                label: m.label.clone(),
                used: if m.used_pct_est > 0.0 { m.used_pct_est } else { m.used_pct },
                known: true,
                estimated: m.estimated,
                forecast: if f.method.is_empty() || f.method == "none" { None } else { Some((f.p10, f.p50, f.p90, f.p_block)) },
                hit_ts: f.hit_ts_p50.filter(|_| f.outcome != "full"),
                window_end: (m.window_end > 0).then_some(m.window_end),
                last_ts: m.last_sample_ts,
                stale: m.stale,
            });
            continue;
        }
        // Raw fallback: last sample, rolled over when its window has ended.
        let last = mi.samples.last();
        let mut end = mi.resets_at;
        if let Some(e) = end.as_mut() {
            while *e <= now && mi.window_s > 0 {
                *e += mi.window_s;
            }
        }
        let (used, known, last_ts) = match last {
            Some(s) => {
                let rolled = s.resets_at.map(|r| r <= now).unwrap_or(false) || end.map(|e| s.ts < e - mi.window_s).unwrap_or(false);
                (if rolled { 0.0 } else { s.pct }, !rolled, s.ts)
            }
            None => (0.0, false, 0),
        };
        if last.is_none() && mi.parent.is_some() {
            continue;
        }
        v.push(MeterView {
            key: mi.key.clone(),
            label: mi.label.clone(),
            used,
            known,
            estimated: false,
            forecast: None,
            hit_ts: None,
            window_end: end,
            last_ts,
            stale: now - last_ts > 3 * 3600,
        });
    }
    v
}

fn reset_txt(end: Option<i64>, tz: &TimeZone, now: i64) -> String {
    match end {
        Some(e) if e > now => tr!("reset {} (dans {})", "resets {} (in {})", util::fmt_short_time_fr(e, tz), util::fmt_duration_fr(e - now)),
        _ => trs!("reset inconnu", "reset unknown").into(),
    }
}

fn meter_line(m: &MeterView, now: i64) -> String {
    if !m.known {
        return tr!("{} : ? (pas de relevé dans cette fenêtre)", "{}: ? (no reading in this window)", m.label);
    }
    if m.estimated {
        // no reading of this meter in the window: the figure only counts the local tokens
        return tr!("{} : non mesuré (au moins {} d'après l'usage local)", "{}: not measured (at least {} from local usage)", m.label, fmt_pct(m.used));
    }
    let mut s = tr!("{} : {}", "{}: {}", m.label, fmt_pct(m.used));
    if let Some((p10, p50, p90, _)) = m.forecast {
        let hi = if p90 > 100.0 { "100+".to_string() } else { util::fmt_num(p90, 0) };
        s.push_str(&tr!(" → prévision {} ({}–{})", " → forecast {} ({}–{})", fmt_pct(p50), util::fmt_num(p10.min(100.0), 0), hi));
    } else if m.last_ts > 0 {
        s.push_str(&tr!(" (relevé il y a {})", " (read {} ago)", util::fmt_duration_fr(now - m.last_ts)));
    }
    s
}

pub fn status_lines(core: &Core, input: &EngineInput, d: &Dashboard, now: i64) -> Vec<String> {
    let views = meter_views(input, &d.engine, now);
    let mut lines = Vec::new();
    match views.first() {
        Some(p) => lines.push(format!("{} · {}", meter_line(p, now), reset_txt(p.window_end, &core.tz, now))),
        None => lines.push(trs!("Aucun compteur observé pour l'instant.", "No meter observed yet.").into()),
    }
    let others: Vec<String> = views.iter().skip(1).map(|m| meter_line(m, now)).collect();
    lines.push(if others.is_empty() {
        tr!("Aujourd'hui : {} pts estimés, {} d'usage local, {} requêtes", "Today: {} pts estimated, {} of local usage, {} requests", util::fmt_num(d.today.pts, 1), util::fmt_usd(d.today.cost_usd), d.today.requests)
    } else {
        others.join(" · ")
    });
    let a = &d.engine.advice;
    let mut third = if a.title.is_empty() {
        match d.engine.warnings.first() {
            Some(w) => tr!("Conseil : indisponible ({w})", "Advice: unavailable ({w})"),
            None => trs!("Conseil : indisponible", "Advice: unavailable").into(),
        }
    } else {
        tr!("Conseil : {}", "Advice: {}", a.title)
    };
    if let Some(m) = &d.engine.modes.recommended {
        third.push_str(&tr!(" · mode conseillé {}", " · recommended mode {}", api::mode_label(m)));
    }
    if !d.engine.resets.headline.is_empty() {
        third.push_str(&format!(" · {}", d.engine.resets.headline));
    }
    third.push_str(if d.collector.daemon_running { trs!(" · collecteur actif", " · collector running") } else { trs!(" · collecteur arrêté", " · collector stopped") });
    if !d.collector.initial_import.done {
        third.push_str(&format!(" · import {}/{}", d.collector.initial_import.files_done, d.collector.initial_import.files_total));
    }
    lines.push(third);
    lines
}

pub fn statusline(input: &EngineInput, d: &Dashboard, tz: &TimeZone, now: i64) -> String {
    let views = meter_views(input, &d.engine, now);
    let mut parts = Vec::new();
    for (i, m) in views.iter().enumerate() {
        let mut s = format!("{} {}", util::meter_short(&m.key), if m.known { fmt_pct(m.used) } else { "?".into() });
        if i == 0 {
            if let Some((_, p50, _, _)) = m.forecast {
                s.push_str(&format!(" → {}", fmt_pct(p50)));
            }
        }
        parts.push(s);
    }
    if let Some(e) = views.first().and_then(|m| m.window_end).filter(|e| *e > now) {
        parts.push(tr!("reset {}", "resets in {}", util::fmt_duration_fr(e - now)));
    }
    let _ = tz;
    if parts.is_empty() {
        trs!("Cadence : pas encore de mesure", "Cadence: no measurement yet").into()
    } else {
        parts.join(" · ")
    }
}

pub fn report(core: &Core, input: &EngineInput, d: &Dashboard, now: i64, md: bool) -> String {
    let tz = &core.tz;
    let b = |s: &str| if md { format!("**{s}**") } else { s.to_string() };
    let mut out: Vec<String> = Vec::new();
    let gen = util::zoned(d.generated_at, tz);
    out.push(tr!("{} · forfait {} · {:02}:{:02}", "{} · plan {} · {:02}:{:02}", b("Cadence"), d.account.plan_label, gen.hour(), gen.minute()));
    let views = meter_views(input, &d.engine, now);
    if md && !views.is_empty() {
        out.push(trs!("| Compteur | Actuel | Fin de fenêtre (p10–p90) | Reset |", "| Meter | Current | End of window (p10–p90) | Reset |").into());
        out.push("|---|---|---|---|".into());
    }
    for m in &views {
        let fc = match m.forecast {
            Some((p10, p50, p90, risk)) => tr!(
                "{} ({}–{}), risque d'être bloqué {}",
                "{} ({}–{}), risk of being blocked {}",
                fmt_pct(p50),
                util::fmt_num(p10.min(100.0), 0),
                if p90 > 100.0 { "100+".to_string() } else { util::fmt_num(p90, 0) },
                fmt_pct((risk * 100.0).round())
            ),
            None => "—".into(),
        };
        let reset = match m.window_end {
            Some(e) if e > now => format!("{} ({})", util::fmt_short_time_fr(e, tz), util::fmt_duration_fr(e - now)),
            _ => "?".into(),
        };
        // a meter without a reading of its own in the window: no figure to steer by
        let (cur, fc) = if !m.known {
            (trs!("? (pas de relevé)", "? (no reading)").to_string(), fc)
        } else if m.estimated {
            (tr!("non mesuré (au moins {} d'après l'usage local)", "not measured (at least {} from local usage)", fmt_pct(m.used)), "—".to_string())
        } else {
            (format!("{}{}", fmt_pct(m.used), if m.stale { trs!(" (ancien)", " (old)") } else { "" }), fc)
        };
        if md {
            out.push(format!("| {} | {} | {} | {} |", m.label, cur, fc, reset));
        } else {
            out.push(tr!("{} : {} · fin {} · reset {}", "{}: {} · end {} · reset {}", m.label, cur, fc, reset));
        }
    }
    // Only a meter Cadence actually reads, and only when reaching 100 % is more likely than not.
    if let Some(m) = views.iter().find(|m| m.hit_ts.is_some() && !m.estimated) {
        out.push(tr!(
            "{} probablement atteint {} si tu gardes ton rythme habituel ({}).",
            "{} likely reached {} if you keep your usual pace ({}).",
            fmt_pct(100.0),
            util::fmt_moment_fr(m.hit_ts.unwrap_or(0), tz, now),
            m.label
        ));
    }
    let a = &d.engine.advice;
    if !a.title.is_empty() {
        out.push(format!("{} {}", b(trs!("Conseil :", "Advice:")), a.title));
        if !a.body.is_empty() {
            out.push(a.body.clone());
        }
        for act in a.actions.iter().take(3) {
            out.push(format!("- {act}"));
        }
    } else if let Some(w) = d.engine.warnings.first() {
        out.push(tr!("{} prévision indisponible ({w})", "{} forecast unavailable ({w})", b(trs!("Conseil :", "Advice:"))));
    }
    // limit resets: those used this week, then those still held
    for m in &d.engine.meters {
        for r in &m.resets {
            out.push(tr!(
                "{} {} · {} : de {} à {}",
                "{} {} · {}: from {} to {}",
                b(trs!("Reset utilisé :", "Reset used:")),
                util::fmt_short_time_fr(r.ts, tz),
                m.label,
                fmt_pct(r.from_pct),
                fmt_pct(r.to_pct)
            ));
        }
    }
    let mut held: Vec<(String, String, usize)> = Vec::new();
    for g in &d.engine.resets.grants {
        match held.iter_mut().find(|h| h.0 == g.label && h.1 == g.advice) {
            Some(h) => h.2 += 1,
            None => held.push((g.label.clone(), g.advice.clone(), 1)),
        }
    }
    for (label, advice, n) in held {
        let count = if n > 1 { format!(" ×{n}") } else { String::new() };
        out.push(format!("{} {label}{count} · {advice}", b(trs!("En réserve :", "In reserve:"))));
    }
    if let Some(p) = d.engine.meters.first() {
        if p.pace.target_pct > 0.0 {
            out.push(tr!(
                "{} {} pts dépensés aujourd'hui sur {} prévus, encore {} possibles ; écart au rythme idéal {}{} pts",
                "{} {} pts spent today out of {} planned, {} still available; gap to ideal pace {}{} pts",
                b(trs!("Rythme :", "Pace:")),
                util::fmt_num(p.pace.today_spent_pts, 1),
                util::fmt_num(p.pace.today_planned_pts, 1),
                util::fmt_num(p.pace.today_budget_pts, 1),
                if p.pace.delta_pts >= 0.0 { "+" } else { "" },
                util::fmt_num(p.pace.delta_pts, 1)
            ));
        }
        // the days the user marked, from today on
        let marked: Vec<String> = p
            .days
            .iter()
            .filter(|d| d.when != "past" && d.mode != "normal")
            .map(|d| format!("{} {}", d.label, if d.mode == "intense" { trs!("à fond", "all out") } else { trs!("absent", "away") }))
            .collect();
        if !marked.is_empty() {
            out.push(format!("{} {}", b(trs!("Jours :", "Days:")), marked.join(", ")));
        }
    }
    if let Some(rec) = &d.engine.modes.recommended {
        let alts: Vec<String> = d
            .engine
            .modes
            .rows
            .iter()
            .filter(|r| r.verdict == "ok")
            .take(3)
            .map(|r| format!("{} ({})", api::mode_label(&r.mode), util::fmt_h(r.hours_affordable)))
            .collect();
        out.push(format!("{} {}{}", b(trs!("Mode conseillé :", "Recommended mode:")), api::mode_label(rec), if alts.is_empty() { String::new() } else { tr!(" — possibles : {}", " — possible: {}", alts.join(", ")) }));
    }
    let live = &d.live;
    if !live.sessions.is_empty() {
        out.push(tr!("{} {} pts/h en local, {} pts/h hors de cette machine", "{} {} pts/h locally, {} pts/h off this machine", b(trs!("En ce moment :", "Right now:")), util::fmt_num(live.local_pts_per_h, 1), util::fmt_num(live.non_local_pts_per_h, 1)));
        for s in live.sessions.iter().take(3) {
            let agents = match s.agents { 0 => String::new(), 1 => ", 1 agent".to_string(), n => format!(", {n} agents") };
            out.push(format!("- {} ({}) · {} · {} pts/h{agents}", s.title, s.project, api::mode_label(&s.mode), util::fmt_num(s.pts_per_h, 1)));
        }
    } else {
        out.push(tr!("{} aucune session active ; aujourd'hui {} pts estimés ({})", "{} no active session; today {} pts estimated ({})", b(trs!("En ce moment :", "Right now:")), util::fmt_num(d.today.pts, 1), util::fmt_usd(d.today.cost_usd)));
    }
    if d.today.human_hours > 0.0 || d.today.autonomous_hours > 0.0 {
        out.push(tr!(
            "{} {} menées par toi, {} en autonomie",
            "{} {} driven by you, {} autonomous",
            b(trs!("Aujourd'hui :", "Today:")),
            util::fmt_h(d.today.human_hours),
            util::fmt_h(d.today.autonomous_hours)
        ));
    }
    for p in d.collector.problems.iter().take(2) {
        out.push(format!("{} {} — {}", b(trs!("À noter :", "Note:")), p.title, p.detail));
    }
    out.truncate(24);
    out.join("\n")
}

pub fn doctor_text(doc: &Doctor) -> String {
    let mut out = Vec::new();
    for c in &doc.checks {
        out.push(tr!("[{}] {} : {}", "[{}] {}: {}", if c.ok { "ok" } else { "!!" }, c.title, c.detail));
        if let Some(f) = c.fix.as_ref().filter(|_| !c.ok) {
            out.push(format!("      → {f}"));
        }
    }
    out.join("\n")
}

/// The session-start hook context: one or two short lines from `dashboard.json`.
pub fn hook_context(d: &Dashboard, now: i64) -> Option<String> {
    if now - d.generated_at > 30 * 60 || d.generated_at > now + 300 {
        return None;
    }
    let tz = util::tz_of(&d.tz);
    let e = &d.engine;
    let mut parts = Vec::new();
    for m in e.meters.iter().take(2) {
        if m.estimated {
            // a meter Cadence does not read: its figures are a guess, do not hand them to Claude
            parts.push(tr!("{} non mesuré", "{} not measured", m.label));
            continue;
        }
        let used = if m.used_pct_est > 0.0 { m.used_pct_est } else { m.used_pct };
        let mut s = format!("{} {}", m.label, fmt_pct(used));
        if !m.forecast.method.is_empty() && m.forecast.method != "none" {
            // the meter stops at 100: a projected demand above it would only read as an error
            s.push_str(&tr!(
                " (fin de fenêtre prévue {}, risque d'être bloqué avant {})",
                " (forecast at end of window {}, risk of being blocked before then {})",
                fmt_pct(m.forecast.p50.min(100.0)),
                fmt_pct((m.forecast.p_block * 100.0).round())
            ));
        }
        parts.push(s);
    }
    if parts.is_empty() {
        return None;
    }
    let mut line1 = tr!("Quota Claude (Cadence) : {}", "Claude quota (Cadence): {}", parts.join(" ; "));
    if let Some(p) = e.meters.first().filter(|p| p.window_end > now) {
        line1.push_str(&tr!(" ; reset {}", "; resets {}", util::fmt_short_time_fr(p.window_end, &tz)));
    }
    line1.push('.');
    let mut line2 = Vec::new();
    if let Some(r) = &e.modes.recommended {
        line2.push(tr!("Mode conseillé : {}", "Recommended mode: {}", api::mode_label(r)));
    }
    // Caution when a fleet of agents would endanger a meter.
    let rec_hours = e.modes.recommended.as_ref().and_then(|r| e.modes.rows.iter().find(|x| &x.mode == r)).map(|x| x.hours_affordable);
    let danger = e.advice.tone == "danger" || e.meters.iter().any(|m| !m.estimated && matches!(m.forecast.outcome.as_str(), "blocked" | "will_block"));
    // On the last day, points that are not used are lost: say so instead of asking for restraint.
    let to_burn = e
        .meters
        .first()
        .filter(|m| !danger && !m.estimated && m.forecast.outcome == "room" && m.window_end > now && m.window_end - now <= 86_400)
        .map(|m| 100.0 - m.used_pct_est.max(m.used_pct))
        .filter(|left| *left >= 5.0);
    let tight = rec_hours.map(|h| h < 3.0).unwrap_or(false) || e.modes.recommended.is_none() && !e.modes.rows.is_empty();
    if let Some(left) = to_burn {
        line2.push(tr!(
            "Il reste {} points à utiliser avant le reset, sinon ils sont perdus : inutile d'économiser",
            "{} points are left to use before the reset, or they are lost: no need to hold back",
            util::fmt_num(left, 0)
        ));
    } else if danger || tight {
        line2.push(trs!("Prudence : lancer une flotte de sous-agents risque d'épuiser le quota avant le reset ; préfère peu d'agents et un effort modéré", "Caution: launching a fleet of subagents may exhaust the quota before the reset; prefer few agents and a moderate effort").into());
    }
    let mut s = line1;
    if !line2.is_empty() {
        s.push('\n');
        s.push_str(&(line2.join(". ") + "."));
    }
    Some(s)
}

pub fn status_from(core: &Core, cyc: &pipeline::CycleResult, now: i64) -> String {
    status_lines(core, &cyc.input, &cyc.dashboard, now).join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use cld_engine::{MeterInput, MeterOutput, MeterSample};

    #[test]
    fn raw_fallback_and_statusline() {
        let now = 1_794_600_000;
        let input = EngineInput {
            meters: vec![MeterInput {
                key: "weekly_all".into(),
                label: "Hebdo · tous modèles".into(),
                window_s: 604_800,
                resets_at: Some(1_795_118_400),
                samples: vec![MeterSample { ts: now - 120, pct: 34.0, resets_at: None, source: "desktop_history".into() }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let d = Dashboard::default();
        let v = meter_views(&input, &d.engine, now);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].used, 34.0);
        let tz = util::tz_of("Europe/Paris");
        let s = statusline(&input, &d, &tz, now);
        assert!(s.starts_with("sem 34\u{a0}% · reset 6 j"), "{s}");
    }

    #[test]
    fn hook_lines() {
        let now = 1_794_600_000;
        let mut d = Dashboard { generated_at: now - 60, tz: "Europe/Paris".into(), ..Default::default() };
        assert!(hook_context(&d, now).is_none());
        let mut m = MeterOutput { key: "weekly_all".into(), label: "Hebdo · tous modèles".into(), used_pct: 34.0, window_end: 1_795_118_400, ..Default::default() };
        m.forecast.method = "analog".into();
        m.forecast.p50 = 91.0;
        m.forecast.p_hit = 0.6;
        m.forecast.p_block = 0.6;
        m.forecast.outcome = "will_block".into();
        d.engine.meters.push(m);
        d.engine.modes.recommended = Some("fable:high".into());
        let s = hook_context(&d, now).unwrap();
        assert!(s.contains("34\u{a0}%") && s.contains("91\u{a0}%") && s.contains("Fable · élevé") && s.contains("Prudence"), "{s}");
        assert!(s.lines().count() <= 2);
        // the last day with points left: use them, no call for restraint
        let m = &mut d.engine.meters[0];
        m.window_end = now + 9 * 3600;
        m.forecast.p50 = 101.0;
        m.forecast.p_block = 0.1;
        m.forecast.outcome = "room".into();
        let s = hook_context(&d, now).unwrap();
        assert!(s.contains("66 points à utiliser") && !s.contains("Prudence") && !s.contains("101"), "{s}");
        d.generated_at = now - 3600;
        assert!(hook_context(&d, now).is_none());
    }
}
