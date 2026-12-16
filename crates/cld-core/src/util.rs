//! Small helpers: time, hashing, model families, atomic writes, French formatting.

use std::io::Write;
use std::path::Path;

use jiff::tz::TimeZone;
use jiff::Timestamp;

use cld_engine::lang::is_en;
use cld_engine::trs;

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Parse an ISO 8601 timestamp ("2026-11-12T20:00:00.123Z", "+00:00" offsets) to unix seconds.
pub fn parse_iso(s: &str) -> Option<i64> {
    let s = s.trim();
    if let Ok(t) = s.parse::<Timestamp>() {
        return Some(t.as_second());
    }
    // Date-time without offset: assume UTC.
    if let Ok(dt) = s.parse::<jiff::civil::DateTime>() {
        return dt.to_zoned(TimeZone::UTC).ok().map(|z| z.timestamp().as_second());
    }
    None
}

/// Parse an ISO string with millisecond precision, used for transcript timestamps.
pub fn parse_iso_ms(s: &str) -> Option<i64> {
    s.trim().parse::<Timestamp>().ok().map(|t| t.as_millisecond())
}

/// Round unix seconds to the nearest minute.
pub fn round_minute(ts: i64) -> i64 {
    (ts + 30).div_euclid(60) * 60
}

/// `resets_at` as ISO 8601 or epoch seconds (number or numeric string); epoch milliseconds are
/// detected by magnitude. Rounded to the minute.
pub fn parse_resets_at(v: &serde_json::Value) -> Option<i64> {
    let secs = match v {
        serde_json::Value::Number(n) => n.as_f64().map(|f| f as i64),
        serde_json::Value::String(s) => {
            if let Ok(f) = s.trim().parse::<f64>() {
                Some(f as i64)
            } else {
                parse_iso(s)
            }
        }
        _ => None,
    }?;
    let secs = if secs > 100_000_000_000 { secs / 1000 } else { secs };
    if secs <= 0 {
        return None;
    }
    Some(round_minute(secs))
}

/// 12-hex-digit, non-reversible short hash (FNV-1a 64 + SplitMix finaliser, truncated to 48 bits).
pub fn short_hash(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    format!("{:012x}", h >> 16)
}

/// Model family from a model id.
pub fn family_of(model: &str) -> &'static str {
    let m = model.to_ascii_lowercase();
    if m.contains("fable") || m.contains("mythos") {
        "fable"
    } else if m.contains("opus") {
        "opus"
    } else if m.contains("sonnet") {
        "sonnet"
    } else if m.contains("haiku") {
        "haiku"
    } else {
        "other"
    }
}

/// Family key for a scoped meter from a display name ("Fable", "Fable 5", "Opus").
pub fn scope_family(display: &str) -> String {
    match family_of(display) {
        "other" => {
            let s: String = display
                .trim()
                .to_ascii_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            if s.is_empty() {
                "unknown".into()
            } else {
                s
            }
        }
        f => f.to_string(),
    }
}

pub fn norm_effort(e: Option<&str>) -> &'static str {
    match e.map(|s| s.trim().to_ascii_lowercase()) {
        Some(s) => match s.as_str() {
            "low" => "low",
            "medium" => "medium",
            "high" => "high",
            "xhigh" => "xhigh",
            "max" => "max",
            _ => "unknown",
        },
        None => "unknown",
    }
}

pub fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// French label of a meter key.
pub fn meter_label(key: &str) -> String {
    match key {
        "weekly_all" => trs!("Hebdo · tous modèles", "Weekly · all models").into(),
        "session_5h" => trs!("Session 5 h", "5 h session").into(),
        "spend" => trs!("Dépenses", "Spend").into(),
        k if k.starts_with("weekly_scoped:") => {
            format!("{} · {}", trs!("Hebdo", "Weekly"), capitalize(&k["weekly_scoped:".len()..]))
        }
        k => k.to_string(),
    }
}

pub fn meter_window_s(key: &str) -> i64 {
    match key {
        "session_5h" => 18_000,
        "spend" => 30 * 86_400,
        _ => 604_800,
    }
}

/// Short French meter name for one-line outputs.
pub fn meter_short(key: &str) -> String {
    match key {
        "weekly_all" => trs!("sem", "wk").into(),
        "session_5h" => "5 h".into(),
        "spend" => trs!("dépenses", "spend").into(),
        k if k.starts_with("weekly_scoped:") => capitalize(&k["weekly_scoped:".len()..]),
        k => k.to_string(),
    }
}

/// Write `data` to `path` atomically (temp file in the same directory + rename).
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        ".{}.tmp{}",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("f"),
        std::process::id()
    ));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_data().ok();
    }
    std::fs::rename(&tmp, path)
}

pub fn tz_of(name: &str) -> TimeZone {
    TimeZone::get(name).unwrap_or_else(|_| TimeZone::system())
}

pub fn system_tz_name() -> String {
    if let Ok(tz) = std::env::var("TZ") {
        let t = tz.trim_start_matches(':');
        if !t.is_empty() && TimeZone::get(t).is_ok() {
            return t.to_string();
        }
    }
    TimeZone::system().iana_name().map(|s| s.to_string()).unwrap_or_else(|| "Europe/Paris".into())
}

pub fn zoned(ts: i64, tz: &TimeZone) -> jiff::Zoned {
    Timestamp::from_second(ts).unwrap_or(Timestamp::UNIX_EPOCH).to_zoned(tz.clone())
}

/// Start (unix s) of the user's day containing `ts`, with the day rolling over at `day_start_hour`.
pub fn day_start(ts: i64, tz: &TimeZone, day_start_hour: u8) -> (i64, jiff::civil::Date) {
    let z = zoned(ts, tz);
    let mut date = z.date();
    if (z.hour() as u8) < day_start_hour {
        date = date.yesterday().unwrap_or(date);
    }
    (local_to_ts(date, day_start_hour, tz), date)
}

pub fn local_to_ts(date: jiff::civil::Date, hour: u8, tz: &TimeZone) -> i64 {
    date.at(hour as i8, 0, 0, 0)
        .to_zoned(tz.clone())
        .map(|z| z.timestamp().as_second())
        .unwrap_or(0)
}

/// Monday = 0 .. Sunday = 6.
pub fn weekday_index(z: &jiff::Zoned) -> usize {
    z.weekday().to_monday_zero_offset() as usize
}

pub const WEEKDAYS_FR: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
pub const WEEKDAYS_FR_SHORT: [&str; 7] = ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."];

pub const WEEKDAYS_EN: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
pub const WEEKDAYS_EN_SHORT: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS_EN_SHORT: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// "9 pm", "12 am".
fn hour_12(h: i8) -> String {
    let h = h as i32;
    format!("{} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "am" } else { "pm" })
}

/// "6 j 23 h", "3 h 05", "12 min" ("6 d 23 h", "3 h 5 min" in English).
pub fn fmt_duration_fr(secs: i64) -> String {
    let s = secs.max(0);
    let d = s / 86_400;
    let h = (s % 86_400) / 3600;
    let m = (s % 3600) / 60;
    if d > 0 {
        if is_en() { format!("{d} d {h} h") } else { format!("{d} j {h} h") }
    } else if h > 0 {
        if is_en() { format!("{h} h {m} min") } else { format!("{h} h {m:02}") }
    } else {
        format!("{m} min")
    }
}

/// "jeudi vers 21 h" style moment ("Thursday around 9 pm" in English).
pub fn fmt_moment_fr(ts: i64, tz: &TimeZone, now: i64) -> String {
    let z = zoned(ts, tz);
    let today = zoned(now, tz).date();
    if is_en() {
        let day = if z.date() == today {
            "today".to_string()
        } else if Some(z.date()) == today.tomorrow().ok() {
            "tomorrow".to_string()
        } else if (z.date() - today).get_days() >= 5 {
            format!("{} {} {}", WEEKDAYS_EN[weekday_index(&z)], MONTHS_EN_SHORT[(z.month() as usize).clamp(1, 12) - 1], z.day())
        } else {
            WEEKDAYS_EN[weekday_index(&z)].to_string()
        };
        return format!("{day} around {}", hour_12(z.hour()));
    }
    let day = if z.date() == today {
        "aujourd'hui".to_string()
    } else if Some(z.date()) == today.tomorrow().ok() {
        "demain".to_string()
    } else if (z.date() - today).get_days() >= 5 {
        // a bare weekday that far ahead reads as this week: give the date
        format!("{} {} {}", WEEKDAYS_FR[weekday_index(&z)], z.day(), MONTHS_FR_SHORT[(z.month() as usize).clamp(1, 12) - 1])
    } else {
        WEEKDAYS_FR[weekday_index(&z)].to_string()
    };
    format!("{day} vers {} h", z.hour())
}

const MONTHS_FR_SHORT: [&str; 12] =
    ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];

/// "jeu. 21:00" ("Thu 21:00" in English).
pub fn fmt_short_time_fr(ts: i64, tz: &TimeZone) -> String {
    let z = zoned(ts, tz);
    if is_en() {
        return format!("{} {:02}:{:02}", WEEKDAYS_EN_SHORT[weekday_index(&z)], z.hour(), z.minute());
    }
    format!("{} {:02}:{:02}", WEEKDAYS_FR_SHORT[weekday_index(&z)], z.hour(), z.minute())
}

/// Hours with one decimal: "1,5 h" (no-break space) in French, "1.5h" in English.
pub fn fmt_h(x: f64) -> String {
    if is_en() {
        format!("{}h", fmt_num(x, 1))
    } else {
        format!("{}{NBSP}h", fmt_num(x, 1))
    }
}

/// Dollars with two decimals: "2,40 $" (no-break space) in French, "$2.40" in English.
pub fn fmt_usd(x: f64) -> String {
    if is_en() {
        format!("${}", fmt_num(x, 2))
    } else {
        format!("{}{NBSP}$", fmt_num(x, 2))
    }
}

/// No-break space used before units in French text.
pub const NBSP: char = '\u{a0}';

/// Number with `dec` decimals in the French format of the app (decimal comma, no "-0"); a decimal
/// point in English.
pub fn fmt_num(x: f64, dec: usize) -> String {
    let x = finite(x);
    let s = format!("{:.*}", dec, x);
    let s = if s.starts_with('-') && s[1..].chars().all(|c| c == '0' || c == '.') { s[1..].to_string() } else { s };
    if is_en() {
        s
    } else {
        s.replace('.', ",")
    }
}

/// Percentage in the French format of the app: "45,6 %" (no-break space), integers shown bare;
/// "45.6%" in English.
pub fn fmt_pct(x: f64) -> String {
    let dec = if (x - x.round()).abs() < 0.05 { 0 } else { 1 };
    if is_en() {
        format!("{}%", fmt_num(x, dec))
    } else {
        format!("{}{NBSP}%", fmt_num(x, dec))
    }
}

pub fn finite(x: f64) -> f64 {
    if x.is_finite() {
        x
    } else {
        0.0
    }
}

pub fn round2(x: f64) -> f64 {
    finite((x * 100.0).round() / 100.0)
}

pub fn round4(x: f64) -> f64 {
    finite((x * 10_000.0).round() / 10_000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_and_resets() {
        assert_eq!(parse_iso("2026-11-12T20:00:00Z"), Some(1_794_513_600));
        assert_eq!(parse_iso("2026-11-12T20:00:00.235777+00:00"), Some(1_794_513_600));
        assert_eq!(parse_resets_at(&serde_json::json!("2026-11-19T20:00:00.813Z")), Some(1_795_118_400));
        assert_eq!(parse_resets_at(&serde_json::json!(1_795_118_399)), Some(1_795_118_400));
        assert_eq!(parse_resets_at(&serde_json::json!("1795118401")), Some(1_795_118_400));
        assert_eq!(parse_resets_at(&serde_json::json!(1_795_118_400_123i64)), Some(1_795_118_400));
        assert_eq!(parse_resets_at(&serde_json::json!(null)), None);
    }

    #[test]
    fn families() {
        assert_eq!(family_of("claude-fable-5-2"), "fable");
        assert_eq!(family_of("claude-mythos-1"), "fable");
        assert_eq!(family_of("claude-opus-5-5"), "opus");
        assert_eq!(family_of("claude-sonnet-4-6"), "sonnet");
        assert_eq!(family_of("claude-haiku-4-5-20251001"), "haiku");
        assert_eq!(family_of("gpt"), "other");
        assert_eq!(scope_family("Fable 5"), "fable");
        assert_eq!(scope_family("Cowork"), "cowork");
        assert_eq!(meter_label("weekly_scoped:fable"), "Hebdo · Fable");
    }

    #[test]
    fn hash_is_stable_and_short() {
        let a = short_hash("1b2c-uuid");
        assert_eq!(a.len(), 12);
        assert_eq!(a, short_hash("1b2c-uuid"));
        assert_ne!(a, short_hash("1b2c-uuie"));
    }

    #[test]
    fn day_rollover() {
        let tz = tz_of("Europe/Paris");
        // 2026-11-12 02:30 Paris (01:30Z) belongs to 2026-11-11 with a 4 h rollover.
        let ts = parse_iso("2026-11-12T01:30:00Z").unwrap();
        let (start, date) = day_start(ts, &tz, 4);
        assert_eq!(date.to_string(), "2026-11-11");
        assert_eq!(start, parse_iso("2026-11-11T03:00:00Z").unwrap());
    }
}

#[cfg(test)]
mod fmt_tests {
    #[test]
    fn french_decimals() {
        assert_eq!(super::fmt_pct(45.63), "45,6\u{a0}%");
        assert_eq!(super::fmt_pct(34.0), "34\u{a0}%");
        assert_eq!(super::fmt_num(-0.01, 1), "0,0");
        assert_eq!(super::fmt_num(1234.5678, 2), "1234,57");
    }

    #[test]
    fn english_formats() {
        cld_engine::lang::set_for_thread(Some(cld_engine::lang::Lang::En));
        assert_eq!(super::fmt_pct(45.63), "45.6%");
        assert_eq!(super::fmt_num(1234.5678, 2), "1234.57");
        assert_eq!(super::fmt_duration_fr(6 * 86_400 + 23 * 3600), "6 d 23 h");
        assert_eq!(super::fmt_duration_fr(3 * 3600 + 300), "3 h 5 min");
        assert_eq!(super::fmt_usd(2.4), "$2.40");
        assert_eq!(super::fmt_h(1.5), "1.5h");
        assert_eq!(super::meter_label("weekly_scoped:fable"), "Weekly · Fable");
        cld_engine::lang::set_for_thread(None);
    }
}
