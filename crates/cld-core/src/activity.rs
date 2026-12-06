//! Human activity versus autonomous work (contract section 3.1).
//!
//! `prompt_event` (one row per turn start, deduplicated on the record uuid) and `usage_event`
//! are the base tables. `activity_minute` and the counters of `session` are derived from them:
//! [`refresh`] rebuilds every minute at or after the "stale from" mark that the ingestion sets
//! in the same transaction as the rows it writes, so re-reading a file, a history copied into a
//! resumed session or an interrupted import can never count anything twice.
//!
//! A minute of a root session is *led by the user* when the session made a request in the
//! minute of a real user prompt or in the [`LED_WINDOW_S`] seconds after one; the other active
//! minutes are *autonomous* (agents working alone). Hours and days count distinct minutes, so
//! two sessions driven at the same time count once.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use anyhow::Result;
use rusqlite::{params, Connection};

use crate::db;

/// How long after a prompt the work of its session still counts as led by the user.
pub const LED_WINDOW_S: i64 = 300;

/// Rebuild the derived rows from the stale mark on. Returns the mark when something was rebuilt.
pub fn refresh(conn: &Connection) -> Result<Option<i64>> {
    let Some(mark) = db::kv_i64(conn, "activity_dirty_from") else { return Ok(None) };
    let from = mark.max(0).div_euclid(60) * 60;
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM activity_minute WHERE minute_ts >= ?1", [from])?;
    tx.execute(
        "INSERT INTO activity_minute(session, minute_ts, requests, user_prompts, tool_calls, agents)
         SELECT e.session, (e.ts / 60) * 60, COUNT(*), 0,
                COALESCE(SUM((SELECT SUM(j.value) FROM json_each(iif(json_valid(e.extra), e.extra, '{}'), '$.tools') j)), 0),
                COUNT(DISTINCT e.agent)
         FROM usage_event e WHERE e.ts >= ?1 AND e.session IS NOT NULL GROUP BY 1, 2",
        [from],
    )?;
    tx.execute(
        "INSERT INTO activity_minute(session, minute_ts, requests, user_prompts, tool_calls, agents)
         SELECT p.session, (p.ts / 60) * 60, 0, COUNT(*), 0, 0
         FROM prompt_event p WHERE p.ts >= ?1 AND p.kind = 'prompt' GROUP BY 1, 2
         ON CONFLICT(session, minute_ts) DO UPDATE SET user_prompts = excluded.user_prompts",
        [from],
    )?;
    // Session counters: sums over the session's minutes, distinct subagents from the covering
    // index, and the peak context as a running maximum over the rebuilt range.
    tx.execute(
        "UPDATE session SET
           requests = (SELECT COALESCE(SUM(a.requests), 0) FROM activity_minute a WHERE a.session = session.id),
           prompts = (SELECT COALESCE(SUM(a.user_prompts), 0) FROM activity_minute a WHERE a.session = session.id),
           subagents = (SELECT COUNT(DISTINCT e.agent) FROM usage_event e WHERE e.session = session.id AND e.agent IS NOT NULL),
           peak_context = MAX(peak_context, (SELECT COALESCE(MAX(CAST(json_extract(iif(json_valid(e.extra), e.extra, '{}'), '$.context_tokens') AS INTEGER)), 0)
                                             FROM usage_event e WHERE e.session = session.id AND e.ts >= ?1))
         WHERE id IN (SELECT DISTINCT session FROM activity_minute WHERE minute_ts >= ?1)",
        [from],
    )?;
    // the hourly aggregates carry the human minutes: recompute them from the same point
    db::mark_dirty(&tx, from)?;
    db::kv_del(&tx, "activity_dirty_from")?;
    tx.commit()?;
    Ok(Some(from))
}

/// One active minute of one root session.
#[derive(Clone, Debug, PartialEq)]
pub struct Minute {
    pub session: String,
    pub minute_ts: i64,
    /// The user led it (a prompt in this minute or in the five minutes before).
    pub led: bool,
}

/// Active minutes (at least one request) of `[from, to)`, ordered by session then time.
pub fn load(conn: &Connection, from: i64, to: i64) -> Result<Vec<Minute>> {
    let from = from.div_euclid(60) * 60;
    let mut st = conn.prepare_cached(
        "SELECT session, minute_ts, requests, user_prompts FROM activity_minute
         WHERE minute_ts >= ?1 AND minute_ts < ?2 ORDER BY session, minute_ts",
    )?;
    let mut q = st.query(params![from - LED_WINDOW_S, to])?;
    let mut out = Vec::new();
    let mut cur: Option<String> = None;
    let mut last_prompt: Option<i64> = None;
    while let Some(r) = q.next()? {
        let session: String = r.get(0)?;
        let (minute_ts, requests, prompts): (i64, i64, i64) = (r.get(1)?, r.get(2)?, r.get(3)?);
        if cur.as_deref() != Some(session.as_str()) {
            cur = Some(session.clone());
            last_prompt = None;
        }
        if prompts > 0 {
            last_prompt = Some(minute_ts);
        }
        if requests > 0 && minute_ts >= from {
            let led = last_prompt.is_some_and(|p| minute_ts - p <= LED_WINDOW_S);
            out.push(Minute { session, minute_ts, led });
        }
    }
    Ok(out)
}

/// (human hours, autonomous hours) of a set of active minutes: distinct minutes led by the
/// user, and distinct minutes in which nothing was.
pub fn hours(minutes: impl IntoIterator<Item = (i64, bool)>) -> (f64, f64) {
    let mut led: BTreeSet<i64> = BTreeSet::new();
    let mut all: BTreeSet<i64> = BTreeSet::new();
    for (m, l) in minutes {
        all.insert(m);
        if l {
            led.insert(m);
        }
    }
    (led.len() as f64 / 60.0, (all.len() - led.len()) as f64 / 60.0)
}

/// Distinct minutes led by the user per clock hour.
pub fn human_minutes_by_hour(rows: &[Minute]) -> BTreeMap<i64, u16> {
    let mut seen: HashSet<i64> = HashSet::new();
    let mut out: BTreeMap<i64, u16> = BTreeMap::new();
    for m in rows.iter().filter(|m| m.led) {
        if seen.insert(m.minute_ts) {
            *out.entry(m.minute_ts.div_euclid(3600) * 3600).or_default() += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(c: &Connection, dedupe: &str, ts: i64, session: &str, agent: Option<&str>, extra: &str) {
        c.execute(
            "INSERT INTO usage_event(dedupe, ts, session, agent, extra) VALUES(?1, ?2, ?3, ?4, ?5)",
            params![dedupe, ts, session, agent, extra],
        )
        .unwrap();
    }

    fn prompt(c: &Connection, uuid: &str, ts: i64, session: &str, kind: &str) {
        c.execute("INSERT INTO prompt_event(uuid, ts, session, kind) VALUES(?1, ?2, ?3, ?4)", params![uuid, ts, session, kind]).unwrap();
    }

    #[test]
    fn derived_rows_follow_the_base_tables() {
        let c = db::open_memory().unwrap();
        // a new database starts with everything marked stale
        assert_eq!(refresh(&c).unwrap(), Some(0));
        db::kv_del(&c, "agg_dirty_from").unwrap();
        let h = 1_794_513_600; // hour aligned
        c.execute("INSERT INTO session(id, first_ts, last_ts) VALUES('s', ?1, ?1)", [h]).unwrap();
        c.execute("INSERT INTO session(id, first_ts, last_ts) VALUES('t', ?1, ?1)", [h]).unwrap();
        prompt(&c, "p1", h + 5, "s", "prompt");
        prompt(&c, "p2", h + 20, "s", "prompt");
        prompt(&c, "n1", h + 30, "s", "task-notification");
        prompt(&c, "c1", h + 40, "s", "command");
        ev(&c, "a", h + 10, "s", None, r#"{"tools":{"Bash":2,"Read":1},"context_tokens":900}"#);
        ev(&c, "b", h + 50, "s", Some("ag1"), r#"{"context_tokens":5000}"#);
        ev(&c, "c", h + 55, "s", Some("ag2"), "{}");
        ev(&c, "d", h + 400, "s", Some("ag1"), r#"{"tools":{"Grep":1}}"#);
        ev(&c, "e", h + 1000, "s", Some("ag1"), "{}");
        ev(&c, "f", h + 1000, "t", None, "{}");
        db::mark_activity_dirty(&c, h + 10).unwrap();
        assert_eq!(refresh(&c).unwrap(), Some(h));
        assert_eq!(refresh(&c).unwrap(), None, "nothing stale any more");
        let row = |s: &str, m: i64| -> (i64, i64, i64, i64) {
            c.query_row(
                "SELECT requests, user_prompts, tool_calls, agents FROM activity_minute WHERE session = ?1 AND minute_ts = ?2",
                params![s, m],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap()
        };
        assert_eq!(row("s", h), (3, 2, 3, 2), "only real prompts count; two subagents in the minute");
        assert_eq!(row("s", h + 360), (1, 0, 1, 1));
        let s: (i64, i64, i64, i64) =
            c.query_row("SELECT prompts, requests, subagents, peak_context FROM session WHERE id = 's'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
        assert_eq!(s, (2, 5, 2, 5000));
        assert_eq!(db::kv_i64(&c, "agg_dirty_from"), Some(h), "the hourly aggregates are recomputed too");
        // the same events seen again (a re-read): nothing is counted twice
        db::mark_activity_dirty(&c, 0).unwrap();
        refresh(&c).unwrap();
        assert_eq!(row("s", h), (3, 2, 3, 2));
        let n: i64 = c.query_row("SELECT COUNT(*) FROM activity_minute", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 4);
        // a later prompt only rebuilds from its minute, and the peak context never goes down
        prompt(&c, "p3", h + 1005, "t", "prompt");
        db::mark_activity_dirty(&c, h + 1005).unwrap();
        refresh(&c).unwrap();
        assert_eq!(row("t", h + 960), (1, 1, 0, 0));
        assert_eq!(row("s", h), (3, 2, 3, 2));
        let peak: i64 = c.query_row("SELECT peak_context FROM session WHERE id = 's'", [], |r| r.get(0)).unwrap();
        assert_eq!(peak, 5000);

        // who led what: the minute of the prompt and the five after it
        let m = load(&c, h, h + 3600).unwrap();
        let led: Vec<(String, i64, bool)> = m.iter().map(|x| (x.session.clone(), x.minute_ts - h, x.led)).collect();
        assert_eq!(
            led,
            vec![("s".to_string(), 0, true), ("s".to_string(), 360, false), ("s".to_string(), 960, false), ("t".to_string(), 960, true)]
        );
        // minute 960 is led in one session: it is a human minute, not an autonomous one
        let (hh, ah) = hours(m.iter().map(|x| (x.minute_ts, x.led)));
        assert!((hh - 2.0 / 60.0).abs() < 1e-12 && (ah - 1.0 / 60.0).abs() < 1e-12, "{hh} {ah}");
        assert_eq!(human_minutes_by_hour(&m).get(&h), Some(&2));
        // a prompt just before the range still leads the first minutes of the range
        let m = load(&c, h + 60, h + 3600).unwrap();
        assert!(m.is_empty() || !m[0].led || m[0].minute_ts - h <= 300);
        ev(&c, "g", h + 290, "s", None, "{}");
        db::mark_activity_dirty(&c, h + 290).unwrap();
        refresh(&c).unwrap();
        let m = load(&c, h + 240, h + 3600).unwrap();
        assert_eq!((m[0].minute_ts - h, m[0].led), (240, true), "prompt at minute 0, request at minute 4");
    }
}
