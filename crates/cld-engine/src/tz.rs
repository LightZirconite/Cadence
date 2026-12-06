//! Local-time helpers on top of `jiff` (only the UTC offset is taken from the tz database; the
//! calendar arithmetic is done here so it stays cheap inside hot loops).

use jiff::{tz::TimeZone, Timestamp};

pub struct Tz {
    tz: TimeZone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Local {
    /// 0 = Monday .. 6 = Sunday.
    pub wd: u8,
    pub hour: u8,
    pub minute: u8,
    /// Local days since 1970-01-01.
    pub day: i64,
    pub year: i64,
    pub month: u8,
    pub mday: u8,
}

impl Tz {
    /// Returns the zone and whether the name was understood (UTC otherwise).
    pub fn new(name: &str) -> (Tz, bool) {
        let name = name.trim();
        if name.is_empty() {
            return (Tz { tz: TimeZone::UTC }, false);
        }
        if name.eq_ignore_ascii_case("utc") {
            return (Tz { tz: TimeZone::UTC }, true);
        }
        match TimeZone::get(name) {
            Ok(tz) => (Tz { tz }, true),
            Err(_) => (Tz { tz: TimeZone::UTC }, false),
        }
    }

    pub fn utc() -> Tz {
        Tz { tz: TimeZone::UTC }
    }

    /// UTC offset in seconds at instant `ts`.
    pub fn offset(&self, ts: i64) -> i64 {
        match Timestamp::from_second(ts) {
            Ok(t) => self.tz.to_offset(t).seconds() as i64,
            Err(_) => 0,
        }
    }

    pub fn local(&self, ts: i64) -> Local {
        civil(ts + self.offset(ts))
    }

    /// UTC instant of a local wall-clock time given as seconds since the local epoch.
    fn to_utc(&self, local: i64) -> i64 {
        let mut g = local - self.offset(local);
        g = local - self.offset(g);
        g
    }

    /// Last local day rollover (`start_hour`:00 local) at or before `ts`.
    pub fn rollover_before(&self, ts: i64, start_hour: u8) -> i64 {
        let sh = (start_hour.min(23) as i64) * 3600;
        let lt = ts + self.offset(ts);
        let day = (lt - sh).div_euclid(86_400);
        let r = self.to_utc(day * 86_400 + sh);
        if r > ts {
            self.to_utc((day - 1) * 86_400 + sh)
        } else {
            r
        }
    }

    /// First local day rollover strictly after `ts`.
    pub fn next_rollover(&self, ts: i64, start_hour: u8) -> i64 {
        let sh = (start_hour.min(23) as i64) * 3600;
        let lt = ts + self.offset(ts);
        let day = (lt - sh).div_euclid(86_400);
        let mut r = self.to_utc((day + 1) * 86_400 + sh);
        if r <= ts {
            r = self.to_utc((day + 2) * 86_400 + sh);
        }
        r
    }
}

/// Civil fields of local seconds since the epoch (Howard Hinnant's algorithm).
pub fn civil(lt: i64) -> Local {
    let days = lt.div_euclid(86_400);
    let secs = lt.rem_euclid(86_400);
    let hour = (secs / 3600) as u8;
    let minute = ((secs % 3600) / 60) as u8;
    let wd = (days + 3).rem_euclid(7) as u8; // 1970-01-01 was a Thursday
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    Local { wd, hour, minute, day: days, year: y, month: m as u8, mday: d as u8 }
}
