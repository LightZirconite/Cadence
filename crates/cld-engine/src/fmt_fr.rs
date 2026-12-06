//! French formatting: decimal comma, no-break space before `%`, French dates.

use crate::tz::Tz;

pub(crate) const NBSP: char = '\u{a0}';

const DAYS: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
const MONTHS: [&str; 12] =
    ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];

/// Number with `dec` decimals and a decimal comma.
pub(crate) fn num(x: f64, dec: usize) -> String {
    let x = if x.is_finite() { x } else { 0.0 };
    let s = format!("{:.*}", dec, x);
    let s = if s.starts_with('-') && s[1..].chars().all(|c| c == '0' || c == '.') { s[1..].to_string() } else { s };
    s.replace('.', ",")
}

/// Points or percentages: integer from 10 up, one decimal below (no trailing ",0").
pub(crate) fn amount(x: f64) -> String {
    let x = if x.is_finite() { x } else { 0.0 };
    if x.abs() >= 9.95 {
        num(x.round(), 0)
    } else {
        let s = num(x, 1);
        s.strip_suffix(",0").map(|v| v.to_string()).unwrap_or(s)
    }
}

/// Percentage for a sentence; anything above 200 is written "plus de 200 %" (the raw value stays
/// in the numeric output fields).
pub(crate) fn pct(x: f64) -> String {
    if x.is_finite() && x > 200.0 {
        format!("plus de 200{NBSP}%")
    } else {
        format!("{}{NBSP}%", amount(x))
    }
}

/// "1 point", "1,5 point", "12 points" (the plural starts at 2).
pub(crate) fn points(x: f64) -> String {
    format!("{} {}", amount(x), if x.abs() < 1.95 { "point" } else { "points" })
}

pub(crate) fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

pub(crate) fn eur(x: f64) -> String {
    format!("{}{NBSP}€", amount(x))
}

const MONTHS_SHORT: [&str; 12] =
    ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];

const DAYS_SHORT: [&str; 7] = ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."];

/// "ven. 13".
pub(crate) fn day_label(wd: u8, mday: u8) -> String {
    format!("{} {}", DAYS_SHORT[(wd as usize).min(6)], mday)
}

pub(crate) fn weekday(wd: u8) -> &'static str {
    DAYS[(wd as usize).min(6)]
}

fn hour_str(h: u8, m: u8) -> String {
    if m == 0 {
        format!("{h}{NBSP}h")
    } else {
        format!("{h}{NBSP}h{NBSP}{m:02}")
    }
}

/// "dans 6 j 23 h", "dans 5 h 12 min", "dans 12 min", "maintenant", "il y a 3 h".
pub(crate) fn relative(secs: i64) -> String {
    if secs.abs() < 60 {
        return "maintenant".into();
    }
    let a = secs.abs();
    let (d, h, m) = (a / 86_400, (a % 86_400) / 3600, (a % 3600) / 60);
    let body = if d > 0 {
        if h > 0 {
            format!("{d}{NBSP}j {h}{NBSP}h")
        } else {
            format!("{d}{NBSP}j")
        }
    } else if h > 0 {
        if m > 0 {
            format!("{h}{NBSP}h {m}{NBSP}min")
        } else {
            format!("{h}{NBSP}h")
        }
    } else {
        format!("{m}{NBSP}min")
    };
    if secs > 0 {
        format!("dans {body}")
    } else {
        format!("il y a {body}")
    }
}

/// "jeudi 19 nov. à 21 h" (minutes shown when not on the hour).
pub(crate) fn absolute(tz: &Tz, ts: i64) -> String {
    let l = tz.local(ts);
    format!(
        "{} {} {} à {}",
        weekday(l.wd),
        l.mday,
        MONTHS[(l.month as usize).clamp(1, 12) - 1],
        hour_str(l.hour, l.minute)
    )
}

/// "samedi 12 déc.".
pub(crate) fn day_long(tz: &Tz, ts: i64) -> String {
    let l = tz.local(ts);
    format!("{} {} {}", weekday(l.wd), l.mday, MONTHS[(l.month as usize).clamp(1, 12) - 1])
}

/// ("aujourd'hui" | "demain" | weekday, "21 h") for "{jour} vers {heure}", rounded to the hour.
pub(crate) fn day_and_hour(tz: &Tz, ts: i64, now: i64) -> (String, String) {
    let r = ts + 1800 - (ts + 1800).rem_euclid(3600);
    let l = tz.local(r);
    let n = tz.local(now);
    // Between midnight and 5 h the user is usually still in the previous evening: "demain" and
    // "aujourd'hui" would be read one day off, so name the weekday instead.
    let late_night = n.hour < 5;
    // Beyond the coming days a bare weekday is ambiguous ("jeudi" said on a Thursday could be
    // today or next week): give the date too.
    let day = match l.day - n.day {
        0 if !late_night => "aujourd'hui".to_string(),
        1 if !late_night => "demain".to_string(),
        d if !(0..5).contains(&d) => format!("{} {} {}", weekday(l.wd), l.mday, MONTHS_SHORT[(l.month as usize).clamp(1, 12) - 1]),
        _ => weekday(l.wd).to_string(),
    };
    (day, hour_str(l.hour, 0))
}

/// "dimanche vers 15 h".
pub(crate) fn weekday_hour(tz: &Tz, ts: i64) -> String {
    let r = ts + 1800 - (ts + 1800).rem_euclid(3600);
    let l = tz.local(r);
    format!("{} vers {}", weekday(l.wd), hour_str(l.hour, 0))
}

pub(crate) fn family_name(f: &str) -> String {
    let mut c = f.chars();
    match c.next() {
        Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
        None => "Autre".into(),
    }
}

pub(crate) fn effort_fr(e: &str) -> &'static str {
    match e {
        "low" => "faible",
        "medium" => "moyen",
        "high" => "élevé",
        "xhigh" => "très élevé",
        "max" => "max",
        _ => "",
    }
}

/// "Fable · effort max"; unknown effort shows the family alone.
pub(crate) fn mode_label(family: &str, effort: &str) -> String {
    let e = effort_fr(effort);
    if e.is_empty() {
        family_name(family)
    } else {
        format!("{} · effort {}", family_name(family), e)
    }
}
