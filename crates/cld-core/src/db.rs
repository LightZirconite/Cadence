//! SQLite storage: pragmas, migrations by `PRAGMA user_version`, small kv helpers.

use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};

const SCHEMA_V1: &str = r#"
CREATE TABLE IF NOT EXISTS quota_sample(
  meter TEXT NOT NULL, ts INTEGER NOT NULL, source TEXT NOT NULL, pct REAL NOT NULL,
  resets_at INTEGER, org TEXT,
  PRIMARY KEY(meter, ts, source)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS quota_sample_ts ON quota_sample(ts);

CREATE TABLE IF NOT EXISTS session(
  id TEXT PRIMARY KEY, project TEXT, project_label TEXT, entrypoint TEXT, title TEXT,
  git_branch TEXT, cc_version TEXT, first_ts INTEGER, last_ts INTEGER,
  title_src INTEGER NOT NULL DEFAULT 0, model TEXT, effort TEXT);

CREATE TABLE IF NOT EXISTS usage_event(
  id INTEGER PRIMARY KEY, dedupe TEXT NOT NULL UNIQUE, ts INTEGER NOT NULL, session TEXT, agent TEXT,
  model TEXT, family TEXT, effort TEXT, speed TEXT, service_tier TEXT,
  input INTEGER NOT NULL DEFAULT 0, output INTEGER NOT NULL DEFAULT 0,
  cache_write_5m INTEGER NOT NULL DEFAULT 0, cache_write_1h INTEGER NOT NULL DEFAULT 0,
  cache_read INTEGER NOT NULL DEFAULT 0, web_search INTEGER NOT NULL DEFAULT 0,
  web_fetch INTEGER NOT NULL DEFAULT 0, cost_usd REAL NOT NULL DEFAULT 0, file INTEGER,
  sidechain INTEGER NOT NULL DEFAULT 0, entrypoint TEXT);
CREATE INDEX IF NOT EXISTS usage_event_ts ON usage_event(ts);
CREATE INDEX IF NOT EXISTS usage_event_session ON usage_event(session, ts);

CREATE TABLE IF NOT EXISTS ingest_file(
  id INTEGER PRIMARY KEY, path TEXT UNIQUE, dev INTEGER, inode INTEGER, size INTEGER,
  offset INTEGER, mtime_ns INTEGER, root_session TEXT, last_scan INTEGER);

CREATE TABLE IF NOT EXISTS forecast_log(
  meter TEXT NOT NULL, ts INTEGER NOT NULL, window_end INTEGER, used REAL, p10 REAL, p50 REAL,
  p90 REAL, p_hit REAL, method TEXT, PRIMARY KEY(meter, ts)) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS event(id INTEGER PRIMARY KEY, ts INTEGER, kind TEXT, data TEXT, ukey TEXT);
CREATE UNIQUE INDEX IF NOT EXISTS event_ukey ON event(ukey) WHERE ukey IS NOT NULL;
CREATE INDEX IF NOT EXISTS event_kind_ts ON event(kind, ts);

CREATE TABLE IF NOT EXISTS calendar(id INTEGER PRIMARY KEY, start_ts INTEGER, end_ts INTEGER,
  regime TEXT, label TEXT);

CREATE TABLE IF NOT EXISTS kv(key TEXT PRIMARY KEY, value TEXT) WITHOUT ROWID;
"#;

/// Version 2: `usage_event.extra` (per-request metadata, JSON) and `source_snapshot` (each
/// distinct raw payload of the quota sources). Every transcript is re-read once so that the
/// existing rows get their `extra` (rows are upserted, never deleted).
const SCHEMA_V2: &str = r#"
ALTER TABLE usage_event ADD COLUMN extra TEXT;
CREATE TABLE IF NOT EXISTS source_snapshot(
  hash TEXT PRIMARY KEY, ts INTEGER NOT NULL, source TEXT NOT NULL, payload TEXT NOT NULL) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS source_snapshot_ts ON source_snapshot(source, ts);
UPDATE ingest_file SET offset = 0, size = -1, mtime_ns = 0;
"#;

/// Version 3: who was driving. `prompt_event` holds one row per turn start read in the
/// transcripts (deduplicated on the record uuid; no text), `activity_minute` and the session
/// counters are derived from `usage_event` and `prompt_event` (see `activity.rs`), and
/// `calendar.day` marks the day-level spans set by `cld api day-set` (the local date; NULL for
/// week-level spans). Every transcript is re-read once to collect the prompts, and the derived
/// rows are rebuilt from the start at the end of that pass.
const SCHEMA_V3: &str = r#"
ALTER TABLE session ADD COLUMN prompts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE session ADD COLUMN requests INTEGER NOT NULL DEFAULT 0;
ALTER TABLE session ADD COLUMN subagents INTEGER NOT NULL DEFAULT 0;
ALTER TABLE session ADD COLUMN peak_context INTEGER NOT NULL DEFAULT 0;
ALTER TABLE calendar ADD COLUMN day TEXT;
CREATE UNIQUE INDEX IF NOT EXISTS calendar_day ON calendar(day) WHERE day IS NOT NULL;
CREATE TABLE IF NOT EXISTS prompt_event(
  uuid TEXT PRIMARY KEY, ts INTEGER NOT NULL, session TEXT NOT NULL, kind TEXT NOT NULL,
  source TEXT, entrypoint TEXT, permission_mode TEXT, chars INTEGER NOT NULL DEFAULT 0,
  images INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS prompt_event_ts ON prompt_event(ts);
CREATE TABLE IF NOT EXISTS activity_minute(
  session TEXT NOT NULL, minute_ts INTEGER NOT NULL, requests INTEGER NOT NULL DEFAULT 0,
  user_prompts INTEGER NOT NULL DEFAULT 0, tool_calls INTEGER NOT NULL DEFAULT 0,
  agents INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(session, minute_ts)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS activity_minute_ts ON activity_minute(minute_ts);
CREATE INDEX IF NOT EXISTS usage_event_session_agent ON usage_event(session, agent) WHERE agent IS NOT NULL;
UPDATE ingest_file SET offset = 0, size = -1, mtime_ns = 0;
INSERT INTO kv(key, value) VALUES('activity_dirty_from', '0')
  ON CONFLICT(key) DO UPDATE SET value = '0';
"#;

/// Version 4: `reset_grant`, the limit resets the user holds ("Reset for free" in Claude's
/// usage settings). No surface of Claude exposes them: the user declares each one with its
/// expiry; `used_at` is set when the meter shows it was spent (or by hand).
const SCHEMA_V4: &str = r#"
CREATE TABLE IF NOT EXISTS reset_grant(
  id INTEGER PRIMARY KEY, kind TEXT NOT NULL, expires_at INTEGER, created_at INTEGER NOT NULL,
  used_at INTEGER, used_meter TEXT);
"#;

/// Version 5: `reset_grant.planned_day`, the local day ("YYYY-MM-DD", like `calendar.day`) on
/// which the user plans to use the reset; NULL when no day is planned.
const SCHEMA_V5: &str = r#"
ALTER TABLE reset_grant ADD COLUMN planned_day TEXT;
"#;

pub const SCHEMA_VERSION: i64 = 5;

pub fn open(path: &Path) -> Result<Connection> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).with_context(|| cld_engine::tr!("création de {}", "creating {}", d.display()))?;
    }
    let conn = Connection::open(path).with_context(|| cld_engine::tr!("ouverture de {}", "opening {}", path.display()))?;
    setup(&conn)?;
    Ok(conn)
}

pub fn open_memory() -> Result<Connection> {
    let conn = Connection::open_in_memory()?;
    setup(&conn)?;
    Ok(conn)
}

fn setup(conn: &Connection) -> Result<()> {
    conn.busy_timeout(std::time::Duration::from_millis(5000))?;
    // Switching a new database to WAL takes an exclusive lock without going through the busy
    // handler: two processes creating it at the same moment retry for a while.
    let mut tries = 0;
    loop {
        match conn.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;
             PRAGMA cache_size = -2048; PRAGMA temp_store = MEMORY;",
        ) {
            Ok(()) => break,
            Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::DatabaseBusy && tries < 100 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => return Err(e.into()),
        }
    }
    let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if v < SCHEMA_VERSION {
        migrate(conn)?;
    }
    Ok(())
}

/// Brings the schema to SCHEMA_VERSION in one IMMEDIATE transaction: it takes the write lock
/// first (waiting while another process migrates), then reads user_version again, so a step that
/// another process finished meanwhile is never replayed. The daemon and `cld refresh` open a new
/// database at the same moment right after an install.
fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let steps = || -> Result<()> {
        let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        for (n, sql) in [(1, SCHEMA_V1), (2, SCHEMA_V2), (3, SCHEMA_V3), (4, SCHEMA_V4), (5, SCHEMA_V5)] {
            if v < n {
                conn.execute_batch(&format!("{sql} PRAGMA user_version = {n};"))?;
            }
        }
        Ok(())
    };
    match steps() {
        Ok(()) => conn.execute_batch("COMMIT")?,
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(e);
        }
    }
    Ok(())
}

/// Keep a raw payload of a quota source once per distinct content (deduplicated on a hash of
/// source and payload). Returns true when it was new. Never called with credentials.
pub fn insert_snapshot(conn: &Connection, ts: i64, source: &str, payload: &str) -> Result<bool> {
    let hash = crate::util::short_hash(&format!("{source}\n{payload}"));
    let n = conn.execute(
        "INSERT OR IGNORE INTO source_snapshot(hash, ts, source, payload) VALUES(?1, ?2, ?3, ?4)",
        params![hash, ts, source, payload],
    )?;
    Ok(n > 0)
}

pub fn kv_get(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get::<_, Option<String>>(0))
        .optional()
        .ok()
        .flatten()
        .flatten()
}

pub fn kv_set(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO kv(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub fn kv_del(conn: &Connection, key: &str) -> Result<()> {
    conn.execute("DELETE FROM kv WHERE key = ?1", [key])?;
    Ok(())
}

pub fn kv_i64(conn: &Connection, key: &str) -> Option<i64> {
    kv_get(conn, key).and_then(|v| v.trim().parse().ok())
}

pub fn kv_json<T: serde::de::DeserializeOwned>(conn: &Connection, key: &str) -> Option<T> {
    kv_get(conn, key).and_then(|v| serde_json::from_str(&v).ok())
}

pub fn kv_set_json<T: serde::Serialize>(conn: &Connection, key: &str, v: &T) -> Result<()> {
    kv_set(conn, key, &serde_json::to_string(v)?)
}

/// Lower the "hourly aggregates are dirty from" marker to `ts` (read and cleared by the daemon).
pub fn mark_dirty(conn: &Connection, ts: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO kv(key, value) VALUES('agg_dirty_from', ?1)
         ON CONFLICT(key) DO UPDATE SET value = CAST(MIN(CAST(value AS INTEGER), CAST(excluded.value AS INTEGER)) AS TEXT)",
        [ts.to_string()],
    )?;
    Ok(())
}

/// Lower the "activity rows are stale from" marker to `ts` (set while ingesting, in the same
/// transaction as the rows; read and cleared by `activity::refresh`).
pub fn mark_activity_dirty(conn: &Connection, ts: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO kv(key, value) VALUES('activity_dirty_from', ?1)
         ON CONFLICT(key) DO UPDATE SET value = CAST(MIN(CAST(value AS INTEGER), CAST(excluded.value AS INTEGER)) AS TEXT)",
        [ts.to_string()],
    )?;
    Ok(())
}

/// Insert a quota sample (idempotent on (meter, ts, source)). Returns true if inserted.
pub fn insert_sample(
    conn: &Connection,
    meter: &str,
    ts: i64,
    source: &str,
    pct: f64,
    resets_at: Option<i64>,
    org: Option<&str>,
) -> Result<bool> {
    if !pct.is_finite() {
        return Ok(false);
    }
    let n = conn.execute(
        "INSERT OR IGNORE INTO quota_sample(meter, ts, source, pct, resets_at, org) VALUES(?1,?2,?3,?4,?5,?6)",
        params![meter, ts, source, pct, resets_at, org],
    )?;
    Ok(n > 0)
}

/// Record an event; `ukey` makes it idempotent. Returns true if inserted.
pub fn insert_event(conn: &Connection, ts: i64, kind: &str, data: &serde_json::Value, ukey: Option<&str>) -> Result<bool> {
    let n = conn.execute(
        "INSERT OR IGNORE INTO event(ts, kind, data, ukey) VALUES(?1, ?2, ?3, ?4)",
        params![ts, kind, data.to_string(), ukey],
    )?;
    Ok(n > 0)
}

pub fn db_bytes(path: &Path) -> u64 {
    let wal = path.with_extension("db-wal");
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) + std::fs::metadata(wal).map(|m| m.len()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The daemon and `cld refresh` open a new database at the same moment right after an
    /// install. A process that read user_version before the other one migrated must not migrate
    /// again: replaying version 1 set user_version back to 1, and every later open then failed on
    /// "duplicate column name: extra".
    #[test]
    fn concurrent_first_opens_migrate_once() {
        for round in 0..20 {
            let dir = std::env::temp_dir().join(format!("cld-db-race-{}-{round}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let path = dir.join("cld.db");
            let start = std::sync::Arc::new(std::sync::Barrier::new(6));
            let threads: Vec<_> = (0..6)
                .map(|_| {
                    let (path, start) = (path.clone(), start.clone());
                    std::thread::spawn(move || {
                        start.wait();
                        open(&path).map(|_| ()).map_err(|e| format!("{e:#}"))
                    })
                })
                .collect();
            for t in threads {
                t.join().unwrap().unwrap_or_else(|e| panic!("round {round}: {e}"));
            }
            let c = open(&path).unwrap_or_else(|e| panic!("round {round}, reopen: {e:#}"));
            let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
            assert_eq!(v, SCHEMA_VERSION, "round {round}");
            drop(c);
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn migrate_v1_to_v2_keeps_rows_and_forces_reread() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(&format!("{SCHEMA_V1} PRAGMA user_version = 1;")).unwrap();
        c.execute("INSERT INTO usage_event(dedupe, ts) VALUES('a:b', 5)", []).unwrap();
        c.execute("INSERT INTO ingest_file(path, size, offset) VALUES('/x', 900, 900)", []).unwrap();
        setup(&c).unwrap();
        let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v, SCHEMA_VERSION);
        let (n, ex): (i64, Option<String>) =
            c.query_row("SELECT COUNT(*), MAX(extra) FROM usage_event", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((n, ex), (1, None));
        let off: i64 = c.query_row("SELECT offset FROM ingest_file", [], |r| r.get(0)).unwrap();
        assert_eq!(off, 0, "every transcript is re-read once");
        assert!(insert_snapshot(&c, 1, "cli_cache", "{}").unwrap());
        assert!(!insert_snapshot(&c, 2, "cli_cache", "{}").unwrap(), "deduplicated on content");
        assert!(insert_snapshot(&c, 2, "push:mod", "{}").unwrap());
        // version 3 on top: new tables and columns, cursors reset again, derived rows marked stale
        for t in ["prompt_event", "activity_minute"] {
            let n: i64 = c.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0)).unwrap();
            assert_eq!(n, 0, "{t}");
        }
        c.execute("INSERT INTO calendar(start_ts, end_ts, regime, label, day) VALUES(1, 2, 'away', '', '2026-11-16')", []).unwrap();
        assert!(c.execute("INSERT INTO calendar(start_ts, end_ts, regime, label, day) VALUES(1, 2, 'intense', '', '2026-11-16')", []).is_err(), "one mode per day");
        c.execute("INSERT INTO calendar(start_ts, end_ts, regime, label) VALUES(1, 2, 'free', 'a')", []).unwrap();
        c.execute("INSERT INTO calendar(start_ts, end_ts, regime, label) VALUES(1, 2, 'free', 'b')", []).unwrap();
        assert_eq!(kv_i64(&c, "activity_dirty_from"), Some(0));
        mark_activity_dirty(&c, 500).unwrap();
        assert_eq!(kv_i64(&c, "activity_dirty_from"), Some(0));
    }

    #[test]
    fn migrate_v2_to_v3_resets_cursors_once() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(&format!("{SCHEMA_V1} PRAGMA user_version = 1; {SCHEMA_V2} PRAGMA user_version = 2;")).unwrap();
        c.execute("INSERT INTO usage_event(dedupe, ts, session, extra) VALUES('a:b', 5, 's', '{}')", []).unwrap();
        c.execute("INSERT INTO session(id, first_ts, last_ts) VALUES('s', 5, 5)", []).unwrap();
        c.execute("UPDATE ingest_file SET offset = 1", []).unwrap();
        c.execute("INSERT INTO ingest_file(path, size, offset) VALUES('/x', 900, 900)", []).unwrap();
        setup(&c).unwrap();
        let off: i64 = c.query_row("SELECT offset FROM ingest_file", [], |r| r.get(0)).unwrap();
        assert_eq!(off, 0);
        let n: i64 = c.query_row("SELECT COUNT(*) FROM usage_event", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "rows are kept");
        let s: (i64, i64, i64, i64) =
            c.query_row("SELECT prompts, requests, subagents, peak_context FROM session WHERE id = 's'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
        assert_eq!(s, (0, 0, 0, 0), "counters start at zero and are filled by the next pass");
        assert_eq!(kv_i64(&c, "activity_dirty_from"), Some(0));
        // running the setup again changes nothing
        c.execute("UPDATE ingest_file SET offset = 7", []).unwrap();
        setup(&c).unwrap();
        let off: i64 = c.query_row("SELECT offset FROM ingest_file", [], |r| r.get(0)).unwrap();
        assert_eq!(off, 7);
    }

    #[test]
    fn migrate_and_kv() {
        let c = open_memory().unwrap();
        let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v, SCHEMA_VERSION);
        kv_set(&c, "a", "1").unwrap();
        kv_set(&c, "a", "2").unwrap();
        assert_eq!(kv_i64(&c, "a"), Some(2));
        mark_dirty(&c, 500).unwrap();
        mark_dirty(&c, 900).unwrap();
        mark_dirty(&c, 100).unwrap();
        assert_eq!(kv_i64(&c, "agg_dirty_from"), Some(100));
        assert!(insert_sample(&c, "weekly_all", 10, "mod", 1.0, None, None).unwrap());
        assert!(!insert_sample(&c, "weekly_all", 10, "mod", 2.0, None, None).unwrap());
        assert!(insert_event(&c, 1, "limit_hit", &serde_json::json!({}), Some("k")).unwrap());
        assert!(!insert_event(&c, 1, "limit_hit", &serde_json::json!({}), Some("k")).unwrap());
        assert!(insert_event(&c, 1, "error", &serde_json::json!({}), None).unwrap());
        assert!(insert_event(&c, 1, "error", &serde_json::json!({}), None).unwrap());
    }
}
