//! Notifications (contract section 8). Every alert is recorded in `event` (kind `notification`)
//! and listed in the dashboard for 24 h; the desktop notification itself is only sent when
//! `notify.desktop` is true and CLD_HELP_NO_NOTIFY is not set.

use std::process::{Command, Stdio};

use anyhow::Result;
use cld_engine::{tr, trs, EngineInput, EngineOutput, MeterSample};
use rusqlite::Connection;

use crate::config::Config;
use crate::db;
use crate::model::Dashboard;
use crate::pipeline;
use crate::util;

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: String,
    pub tone: String,
    pub title: String,
    pub body: String,
    /// Once-only key (rule + meter + window + threshold).
    pub key: String,
}

const FRESH_S: i64 = 600;

fn window_id(input: &EngineInput, out: &EngineOutput, key: &str, last: &MeterSample) -> i64 {
    if let Some(m) = out.meters.iter().find(|m| m.key == key && m.window_end > 0) {
        return m.window_end;
    }
    if let Some(r) = last.resets_at {
        return r;
    }
    if let Some(r) = input.meters.iter().find(|m| m.key == key).and_then(|m| m.resets_at) {
        return r;
    }
    // Unknown window: the last detected reset (a drop) stands for it.
    let samples = input.meters.iter().find(|m| m.key == key).map(|m| m.samples.as_slice()).unwrap_or(&[]);
    let mut wid = 0;
    let mut level: Option<f64> = None;
    for s in samples {
        match level {
            Some(l) if s.pct <= l - f64::max(2.0, 0.3 * l) => {
                wid = s.ts;
                level = Some(s.pct);
            }
            Some(l) if s.pct <= l => {}
            _ => level = Some(s.pct),
        }
    }
    wid
}

/// Evaluate the rules. Pure apart from reading kv state; returns candidate notes not yet sent.
pub fn evaluate(conn: &Connection, cfg: &Config, now: i64, input: &EngineInput, out: &EngineOutput, d: &Dashboard) -> Vec<Note> {
    let n = &cfg.notify;
    let tz = util::tz_of(&input.tz);
    let mut notes = Vec::new();
    let primary = pipeline::primary_key(input);
    for mi in &input.meters {
        let Some(last) = mi.samples.last() else { continue };
        if now - last.ts > FRESH_S {
            continue; // never for samples older than 10 minutes
        }
        let mo = out.meters.iter().find(|m| m.key == mi.key);
        // a limit reset inside the window starts a new run of thresholds
        let wid = window_id(input, out, &mi.key, last) + mo.map(|m| m.resets.len() as i64).unwrap_or(0);
        let used = mo.map(|m| m.used_pct.max(last.pct)).unwrap_or(last.pct);
        if n.thresholds {
            // Only the highest crossed threshold is announced.
            if let Some(t) = n.threshold_values.iter().copied().filter(|t| used >= *t).fold(None, |m: Option<f64>, t| Some(m.map_or(t, |m| m.max(t)))) {
                // Near the end of the window a full meter is the goal, not an alarm.
                let calm = mo.is_some_and(|m| matches!(m.forecast.outcome.as_str(), "full" | "room"));
                let tone = if calm {
                    "info"
                } else if t >= 95.0 {
                    "danger"
                } else {
                    "warn"
                };
                let title = if t >= 100.0 && !calm {
                    tr!("{} : limite atteinte", "{}: limit reached", mi.label)
                } else {
                    tr!("{} : {} utilisés", "{}: {} used", mi.label, util::fmt_pct(t))
                };
                let reset = mo.map(|m| m.window_end).filter(|e| *e > now).or(mi.resets_at.filter(|e| *e > now));
                let body = match reset {
                    Some(e) => tr!("{} actuellement · reset {} (dans {}).", "{} right now · resets {} (in {}).", util::fmt_pct(used), util::fmt_short_time_fr(e, &tz), util::fmt_duration_fr(e - now)),
                    None => tr!("{} actuellement.", "{} right now.", util::fmt_pct(used)),
                };
                notes.push(Note { id: format!("threshold:{}:{}", mi.key, t), tone: tone.into(), title, body, key: format!("thr:{}:{}:{}", mi.key, wid, t) });
            }
        }
        if let Some(m) = mo {
            if n.p_hit && m.forecast.outcome == "will_block" && used < 100.0 {
                let when = m.forecast.hit_ts_p50.map(|t| util::fmt_moment_fr(t, &tz, now)).unwrap_or_else(|| trs!("avant le reset", "before the reset").into());
                notes.push(Note {
                    id: format!("p_hit:{}", m.key),
                    tone: "warn".into(),
                    title: tr!("{} : limite probable", "{}: limit likely", m.label),
                    body: tr!("100 % probablement atteint {when} si tu gardes ton rythme habituel.", "100% likely reached {when} if you keep your usual pace."),
                    key: format!("phit:{}:{}", m.key, wid),
                });
            }
            if n.reset_reminder && m.forecast.waste_pts_p50 >= n.waste_min_pts && m.window_end > now {
                let left = m.window_end - now;
                let mut hours: Vec<i64> = n.reset_reminder_hours.clone();
                hours.sort();
                if let Some(h) = hours.iter().find(|h| left <= **h * 3600) {
                    notes.push(Note {
                        id: format!("reset_reminder:{}:{h}", m.key),
                        tone: "opportunity".into(),
                        title: tr!("{} : reset dans {}", "{}: resets in {}", m.label, util::fmt_duration_fr(left)),
                        body: tr!(
                            "{:.0} points à utiliser avant {} : à ton rythme, {:.0} seraient perdus.",
                            "{:.0} points to use before {}: at your pace, {:.0} would be lost.",
                            (100.0 - used).max(0.0),
                            util::fmt_short_time_fr(m.window_end, &tz),
                            m.forecast.waste_pts_p50
                        ),
                        key: format!("rem:{}:{}:{h}", m.key, m.window_end),
                    });
                }
            }
        }
        // A reset happened. Only what the engine recognised counts: its timeline has already
        // set aside late readings of idle sessions, which two raw samples in a row cannot tell
        // from a reset (they once announced thirty resets in a night).
        if let Some(m) = mo.filter(|_| n.reset_done) {
            // the weekly slot: the window has just started and a reading followed
            if m.last_reset_ts > 0 && now - m.last_reset_ts <= 3600 && last.ts >= m.last_reset_ts && m.resets.is_empty() {
                notes.push(Note {
                    id: format!("reset:{}", mi.key),
                    tone: "info".into(),
                    title: tr!("{} : quota réinitialisé", "{}: quota reset", mi.label),
                    body: tr!("Nouvelle semaine. Prochain reset {}.", "New week. Next reset {}.", util::fmt_short_time_fr(m.window_end, &tz)),
                    key: format!("reset:{}:{}", mi.key, m.last_reset_ts),
                });
            }
            // a limit reset used by hand, off the slot
            if let Some(r) = m.resets.last().filter(|r| now - r.ts <= 6 * 3600) {
                let what = if r.kind == "scoped_reset" {
                    tr!("De {} à {} : {:.0} points rendus.", "From {} to {}: {:.0} points given back.", util::fmt_pct(r.from_pct), util::fmt_pct(r.to_pct), r.given_back_pts)
                } else {
                    tr!("De {} à {} : le compteur repart de zéro.", "From {} to {}: the meter starts again from zero.", util::fmt_pct(r.from_pct), util::fmt_pct(r.to_pct))
                };
                let title = if r.kind == "plan_change" {
                    tr!("{} : nouvel abonnement", "{}: new subscription", mi.label)
                } else {
                    tr!("{} : reset utilisé", "{}: reset used", mi.label)
                };
                notes.push(Note {
                    id: format!("limit_reset:{}", mi.key),
                    tone: "info".into(),
                    title,
                    body: tr!("{what} Le reset de la semaine reste {}.", "{what} The weekly reset stays {}.", util::fmt_short_time_fr(m.window_end, &tz)),
                    key: format!("limit_reset:{}:{}", mi.key, r.ts),
                });
            }
        }
    }
    // Limit resets held: say when one must be used now, or is about to expire.
    if n.reset_reminder {
        for g in &out.resets.grants {
            let soon = g.action == "soon" && g.use_by.is_some_and(|t| t - now <= 86_400);
            // the day the user planned for it has come
            let today = g.action == "planned" && g.plan.as_ref().is_some_and(|p| p.at <= now + 60);
            if g.action == "now" || soon || today {
                notes.push(Note {
                    id: format!("grant:{}", g.id),
                    tone: "opportunity".into(),
                    title: format!("{} : {}", g.label, g.summary),
                    body: g.advice.clone(),
                    key: format!("grant:{}:{}:{}", g.id, g.action, g.planned_at.unwrap_or(0)),
                });
            }
        }
    }
    // Burn alert on the primary meter.
    if n.burst {
        let samples = input.meters.iter().find(|m| m.key == primary).map(|m| m.samples.as_slice()).unwrap_or(&[]);
        let meter_10m = samples.last().filter(|l| now - l.ts <= FRESH_S).and_then(|l| {
            let base = samples.iter().rev().find(|s| s.ts <= l.ts - 540 && s.ts >= l.ts - 1200)?;
            let inc: f64 = crate::api::increments(&samples.iter().filter(|s| s.ts >= base.ts).cloned().collect::<Vec<_>>()).iter().map(|x| x.2).sum();
            Some(inc * 600.0 / (l.ts - base.ts).max(1) as f64)
        });
        let local_10m = d.live.local_pts_per_h / 6.0;
        let pts = meter_10m.unwrap_or(0.0).max(local_10m);
        let last_burst = db::kv_i64(conn, "notify.last_burst").unwrap_or(0);
        if pts > n.burst_pts && now - last_burst >= n.burst_cooldown_min * 60 {
            let who = d
                .live
                .sessions
                .first()
                .map(|s| tr!(" Session la plus gourmande : {} ({:.1} pts/h{}).", " Most demanding session: {} ({:.1} pts/h{}).", s.title, s.pts_per_h, if s.agents > 0 { format!(", {} agents", s.agents) } else { String::new() }))
                .unwrap_or_default();
            notes.push(Note {
                id: "burst".into(),
                tone: "danger".into(),
                title: tr!("Forte consommation : {:.1} points en 10 min", "High consumption: {:.1} points in 10 min", pts),
                body: tr!("Le compteur hebdo grimpe vite.{who}", "The weekly meter is climbing fast.{who}"),
                key: format!("burst:{}", now / 60),
            });
        }
    }
    notes.retain(|nt| db::kv_get(conn, &format!("notified:{}", nt.key)).is_none());
    notes
}

/// Whether a desktop notifier is installed, and its name (for `cld doctor`).
pub fn notifier() -> (bool, &'static str) {
    if cfg!(target_os = "macos") {
        (std::path::Path::new("/usr/bin/osascript").exists(), "osascript")
    } else {
        let found = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).any(|d| d.join("notify-send").exists() || d.join("busctl").exists()))
            .unwrap_or(false);
        (found, "notify-send/busctl")
    }
}

/// macOS: Notification Center through AppleScript. Title and body go through argv, never into
/// the script source, so nothing needs quoting.
#[cfg(target_os = "macos")]
pub fn send_desktop(title: &str, body: &str) -> bool {
    Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "display notification (item 2 of argv) with title \"Cadence\" subtitle (item 1 of argv)",
            "-e",
            "end run",
            title,
            body,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(not(target_os = "macos"))]
pub fn send_desktop(title: &str, body: &str) -> bool {
    let ok = Command::new("notify-send")
        .args(["-a", "Cadence", "-i", "cld-help", title, body])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        return true;
    }
    Command::new("busctl")
        .args([
            "--user",
            "call",
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
            "Notify",
            "susssasa{sv}i",
            "Cadence",
            "0",
            "cld-help",
            title,
            body,
            "0",
            "0",
            "-1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Record and (when enabled) send the notes. Returns how many were recorded.
pub fn dispatch(conn: &Connection, cfg: &Config, now: i64, notes: &[Note]) -> Result<usize> {
    let send = cfg.desktop_notifications_enabled();
    let mut n = 0;
    for nt in notes {
        let sent = send && send_desktop(&nt.title, &nt.body);
        let data = serde_json::json!({"id": nt.id, "tone": nt.tone, "title": nt.title, "body": nt.body, "sent": sent});
        db::insert_event(conn, now, "notification", &data, Some(&format!("n:{}", nt.key)))?;
        db::kv_set(conn, &format!("notified:{}", nt.key), &now.to_string())?;
        if nt.id == "burst" {
            db::kv_set(conn, "notify.last_burst", &now.to_string())?;
        }
        crate::log_info!("notification {} recorded (sent={sent})", nt.id);
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cld_engine::MeterInput;

    fn input(now: i64, pts: &[(i64, f64)]) -> EngineInput {
        EngineInput {
            now,
            tz: "Europe/Paris".into(),
            meters: vec![MeterInput {
                key: "weekly_all".into(),
                label: "Hebdo · tous modèles".into(),
                window_s: 604_800,
                resets_at: Some(now + 3 * 86_400),
                samples: pts.iter().map(|(t, p)| MeterSample { ts: *t, pct: *p, resets_at: None, source: "mod".into() }).collect(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn thresholds_burst_once_and_fresh_only() {
        let c = db::open_memory().unwrap();
        let cfg = Config::default();
        let now = 1_794_600_000;
        let inp = input(now, &[(now - 900, 76.0), (now - 600, 78.0), (now - 30, 91.5)]);
        let out = EngineOutput::default();
        let d = Dashboard::default();
        let notes = evaluate(&c, &cfg, now, &inp, &out, &d);
        let ids: Vec<&str> = notes.iter().map(|n| n.id.as_str()).collect();
        assert!(ids.contains(&"threshold:weekly_all:90"), "{ids:?}");
        assert!(ids.contains(&"burst"), "{ids:?}");
        // Recording disables sending for the test (CLD_HELP_NO_NOTIFY is honoured by the config).
        let mut cfg2 = cfg.clone();
        cfg2.notify.enabled = false;
        dispatch(&c, &cfg2, now, &notes).unwrap();
        assert!(evaluate(&c, &cfg, now + 60, &inp, &out, &d).iter().all(|n| n.id != "threshold:weekly_all:90" && n.id != "burst"));
        // Old samples never notify.
        let c2 = db::open_memory().unwrap();
        let old = input(now, &[(now - 4000, 50.0), (now - 3600, 99.0)]);
        assert!(evaluate(&c2, &cfg, now, &old, &out, &d).is_empty());
        let alerts = pipeline::alerts(&c, now + 60).unwrap();
        assert_eq!(alerts.len(), notes.len());
    }

    /// Resets are announced from what the engine recognised: the weekly slot once, a limit
    /// reset used by hand once it is confirmed, and never a lone lower reading.
    #[test]
    fn reset_detected() {
        let c = db::open_memory().unwrap();
        let now = 1_794_600_000;
        let run = |inp: &EngineInput| evaluate(&c, &Config::default(), now, inp, &cld_engine::compute(inp), &Dashboard::default());
        // the weekly slot was ten minutes ago
        let mut inp = input(now, &[(now - 1500, 97.0), (now - 60, 1.0)]);
        inp.meters[0].resets_at = Some(now - 600 + 7 * 86_400);
        let notes = run(&inp);
        assert!(notes.iter().any(|n| n.id == "reset:weekly_all"), "{:?}", notes.iter().map(|n| &n.id).collect::<Vec<_>>());
        // off the slot (it is in three days): one lower reading is not a reset yet...
        let inp = input(now, &[(now - 7200, 90.0), (now - 900, 97.0), (now - 60, 1.0)]);
        assert!(!run(&inp).iter().any(|n| n.id.contains("reset")), "a lone lower reading");
        // ...a second one confirms it: a limit reset was used
        let inp = input(now, &[(now - 7200, 90.0), (now - 1800, 97.0), (now - 900, 0.0), (now - 60, 1.0)]);
        let notes = run(&inp);
        let n = notes.iter().find(|n| n.id == "limit_reset:weekly_all").expect("limit reset announced");
        assert!(n.body.contains("repart de zéro"), "{}", n.body);
        assert!(!notes.iter().any(|n| n.id == "reset:weekly_all"));
    }
}
