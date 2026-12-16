//! Language-aware formatting (French by default): decimal comma and no-break space before `%` in
//! French, decimal point and tight `%` in English; day and month names follow the language.

use crate::tz::Tz;

pub(crate) const NBSP: char = '\u{a0}';

const DAYS: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
const DAYS_EN: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MONTHS: [&str; 12] =
    ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];
const MONTHS_EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

fn month_name(m: u8) -> &'static str {
    let i = (m as usize).clamp(1, 12) - 1;
    if crate::lang::is_en() { MONTHS_EN[i] } else { MONTHS[i] }
}

/// The "%" suffix of a number: no-break space in French, nothing in English.
pub(crate) fn pct_sign() -> &'static str {
    if crate::lang::is_en() { "%" } else { "\u{a0}%" }
}

/// Number with `dec` decimals and a decimal comma (a decimal point in English).
pub(crate) fn num(x: f64, dec: usize) -> String {
    let x = if x.is_finite() { x } else { 0.0 };
    let s = format!("{:.*}", dec, x);
    let s = if s.starts_with('-') && s[1..].chars().all(|c| c == '0' || c == '.') { s[1..].to_string() } else { s };
    if crate::lang::is_en() { s } else { s.replace('.', ",") }
}

/// Points or percentages: integer from 10 up, one decimal below (no trailing ",0").
pub(crate) fn amount(x: f64) -> String {
    let x = if x.is_finite() { x } else { 0.0 };
    if x.abs() >= 9.95 {
        num(x.round(), 0)
    } else {
        let s = num(x, 1);
        s.strip_suffix(if crate::lang::is_en() { ".0" } else { ",0" }).map(|v| v.to_string()).unwrap_or(s)
    }
}

/// Percentage for a sentence; anything above 200 is written "plus de 200 %" (the raw value stays
/// in the numeric output fields).
pub(crate) fn pct(x: f64) -> String {
    if x.is_finite() && x > 200.0 {
        format!("{}200{}", trs!("plus de ", "over "), pct_sign())
    } else {
        format!("{}{}", amount(x), pct_sign())
    }
}

/// "1 point", "1,5 point", "12 points" (the plural starts at 2).
pub(crate) fn points(x: f64) -> String {
    let plural = if crate::lang::is_en() { amount(x) != "1" } else { x.abs() >= 1.95 };
    format!("{} {}", amount(x), if plural { "points" } else { "point" })
}

pub(crate) fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

pub(crate) fn eur(x: f64) -> String {
    if crate::lang::is_en() { format!("€{}", amount(x)) } else { format!("{}{NBSP}€", amount(x)) }
}

const DAYS_SHORT: [&str; 7] = ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."];
const DAYS_SHORT_EN: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// "ven. 13".
pub(crate) fn day_label(wd: u8, mday: u8) -> String {
    let i = (wd as usize).min(6);
    format!("{} {}", if crate::lang::is_en() { DAYS_SHORT_EN[i] } else { DAYS_SHORT[i] }, mday)
}

pub(crate) fn weekday(wd: u8) -> &'static str {
    let i = (wd as usize).min(6);
    if crate::lang::is_en() { DAYS_EN[i] } else { DAYS[i] }
}

fn hour_str(h: u8, m: u8) -> String {
    if crate::lang::is_en() {
        return format!("{h}:{m:02}");
    }
    if m == 0 {
        format!("{h}{NBSP}h")
    } else {
        format!("{h}{NBSP}h{NBSP}{m:02}")
    }
}

/// "dans 6 j 23 h", "dans 5 h 12 min", "dans 12 min", "maintenant", "il y a 3 h" ("in 6 d 23 h",
/// "now", "3 h ago" in English).
pub(crate) fn relative(secs: i64) -> String {
    if secs.abs() < 60 {
        return trs!("maintenant", "now").into();
    }
    let a = secs.abs();
    let (d, h, m) = (a / 86_400, (a % 86_400) / 3600, (a % 3600) / 60);
    let dd = trs!("j", "d");
    let body = if d > 0 {
        if h > 0 {
            format!("{d}{NBSP}{dd} {h}{NBSP}h")
        } else {
            format!("{d}{NBSP}{dd}")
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
        tr!("dans {body}", "in {body}")
    } else {
        tr!("il y a {body}", "{body} ago")
    }
}

/// "jeudi 19 nov. à 21 h" (minutes shown when not on the hour).
pub(crate) fn absolute(tz: &Tz, ts: i64) -> String {
    let l = tz.local(ts);
    tr!(
        "{} {} {} à {}",
        "{0}, {2} {1} at {3}",
        weekday(l.wd),
        l.mday,
        month_name(l.month),
        hour_str(l.hour, l.minute)
    )
}

/// "samedi 12 déc.".
pub(crate) fn day_long(tz: &Tz, ts: i64) -> String {
    let l = tz.local(ts);
    tr!("{} {} {}", "{0}, {2} {1}", weekday(l.wd), l.mday, month_name(l.month))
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
        0 if !late_night => trs!("aujourd'hui", "today").to_string(),
        1 if !late_night => trs!("demain", "tomorrow").to_string(),
        d if !(0..5).contains(&d) => tr!("{} {} {}", "{0}, {2} {1}", weekday(l.wd), l.mday, month_name(l.month)),
        _ => weekday(l.wd).to_string(),
    };
    (day, hour_str(l.hour, 0))
}

/// "dimanche vers 15 h".
pub(crate) fn weekday_hour(tz: &Tz, ts: i64) -> String {
    let r = ts + 1800 - (ts + 1800).rem_euclid(3600);
    let l = tz.local(r);
    tr!("{} vers {}", "{} around {}", weekday(l.wd), hour_str(l.hour, 0))
}

pub(crate) fn family_name(f: &str) -> String {
    let mut c = f.chars();
    match c.next() {
        Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
        None => trs!("Autre", "Other").into(),
    }
}

pub(crate) fn effort_fr(e: &str) -> &'static str {
    match e {
        "low" => trs!("faible", "low"),
        "medium" => trs!("moyen", "medium"),
        "high" => trs!("élevé", "high"),
        "xhigh" => trs!("très élevé", "very high"),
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
        tr!("{} · effort {}", "{} · {} effort", family_name(family), e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::{set_for_thread, Lang};

    #[test]
    fn french_formats_are_unchanged() {
        set_for_thread(None);
        assert_eq!(pct(4.5), "4,5\u{a0}%");
        assert_eq!(points(1.5), "1,5 point");
        assert_eq!(relative(3 * 3600), "dans 3\u{a0}h");
        assert_eq!(weekday(3), "jeudi");
    }

    #[test]
    fn english_formats_follow_the_language() {
        set_for_thread(Some(Lang::En));
        assert_eq!(num(1.25, 1), "1.2");
        assert_eq!(amount(3.5), "3.5");
        assert_eq!(pct(4.5), "4.5%");
        assert_eq!(pct(250.0), "over 200%");
        assert_eq!(points(1.0), "1 point");
        assert_eq!(points(2.0), "2 points");
        assert_eq!(points(1.5), "1.5 points");
        assert_eq!(eur(20.0), "€20");
        assert_eq!(weekday(0), "Monday");
        assert_eq!(day_label(4, 13), "Fri 13");
        assert_eq!(relative(30), "now");
        assert_eq!(relative(3 * 3600 + 12 * 60), "in 3\u{a0}h 12\u{a0}min");
        assert_eq!(relative(-3 * 3600), "3\u{a0}h ago");
        assert_eq!(relative(6 * 86_400 + 23 * 3600), "in 6\u{a0}d 23\u{a0}h");
        assert_eq!(hour_str(14, 0), "14:00");
        assert_eq!(mode_label("fable", "max"), "Fable · max effort");
        assert_eq!(mode_label("fable", "xhigh"), "Fable · very high effort");
        set_for_thread(None);
    }

    #[test]
    fn english_dates() {
        set_for_thread(Some(Lang::En));
        let (tz, _) = Tz::new("UTC");
        // 2026-11-19 21:00 UTC is a Thursday
        let ts = 1_795_122_000;
        assert_eq!(absolute(&tz, ts), "Thursday, Nov 19 at 21:00");
        assert_eq!(day_long(&tz, ts), "Thursday, Nov 19");
        assert_eq!(weekday_hour(&tz, ts), "Thursday around 21:00");
        set_for_thread(None);
    }
}
