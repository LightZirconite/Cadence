//! Hourly aggregates for the engine (`hours`, `mode_hours`) and the session-hour model shared by
//! the API methods. Mode of a root session in an hour = family:effort of its own (non-sidechain)
//! requests, dominant by cost; subagent cost rolls up into it. Active minute = a minute with at
//! least one request from the session tree.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use cld_engine::{FamilyCost, HourUsage, ModeHour};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

/// Token-to-points exchange rates of the primary meter (latest fit, kept in kv).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Rates {
    pub per_family: BTreeMap<String, f64>,
    pub pooled: f64,
    /// "fit" when it comes from the engine, "default" otherwise.
    pub basis: String,
}

impl Rates {
    pub fn pts(&self, family: &str, cost: f64) -> f64 {
        cost * self.per_family.get(family).copied().unwrap_or(self.pooled)
    }
}

/// One usage event as needed by the aggregations.
#[derive(Clone, Debug)]
pub struct Ev {
    pub ts: i64,
    pub session: usize,
    pub agent: Option<String>,
    pub sidechain: bool,
    pub model: String,
    pub family: String,
    pub effort: String,
    pub entrypoint: String,
    pub input: u64,
    pub output: u64,
    pub cw5: u64,
    pub cw1h: u64,
    pub cr: u64,
    pub cost: f64,
}

#[derive(Clone, Debug, Default)]
pub struct SessInfo {
    pub id: String,
    pub project: String,
    pub project_label: String,
    pub title: String,
    pub entrypoint: String,
}

pub struct Events {
    pub rows: Vec<Ev>,
    pub sessions: Vec<SessInfo>,
}

/// Load events of `[from, to)`, ordered by session then time.
pub fn load_events(conn: &Connection, from: i64, to: i64) -> Result<Events> {
    let mut st = conn.prepare_cached(
        "SELECT e.ts, e.session, e.agent, e.sidechain, e.model, e.family, e.effort, e.entrypoint,
                e.input, e.output, e.cache_write_5m, e.cache_write_1h, e.cache_read, e.cost_usd,
                s.project, s.project_label, s.title, s.entrypoint
         FROM usage_event e LEFT JOIN session s ON s.id = e.session
         WHERE e.ts >= ?1 AND e.ts < ?2 ORDER BY e.session, e.ts",
    )?;
    let mut idx: HashMap<String, usize> = HashMap::new();
    let mut sessions: Vec<SessInfo> = Vec::new();
    let mut rows = Vec::new();
    let mut q = st.query(params![from, to])?;
    while let Some(r) = q.next()? {
        let sid: String = r.get::<_, Option<String>>(1)?.unwrap_or_default();
        let si = match idx.get(&sid) {
            Some(&i) => i,
            None => {
                let project: String = r.get::<_, Option<String>>(14)?.unwrap_or_default();
                let label = r.get::<_, Option<String>>(15)?.unwrap_or_else(|| project.clone());
                sessions.push(SessInfo {
                    id: sid.clone(),
                    project,
                    project_label: label,
                    title: r.get::<_, Option<String>>(16)?.unwrap_or_default(),
                    entrypoint: r.get::<_, Option<String>>(17)?.unwrap_or_default(),
                });
                idx.insert(sid, sessions.len() - 1);
                sessions.len() - 1
            }
        };
        let ep: Option<String> = r.get(7)?;
        rows.push(Ev {
            ts: r.get(0)?,
            session: si,
            agent: r.get(2)?,
            sidechain: r.get::<_, i64>(3)? != 0,
            model: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
            family: r.get::<_, Option<String>>(5)?.unwrap_or_else(|| "other".into()),
            effort: crate::util::norm_effort(r.get::<_, Option<String>>(6)?.as_deref()).to_string(),
            entrypoint: ep.unwrap_or_else(|| sessions[si].entrypoint.clone()),
            input: r.get::<_, i64>(8)? as u64,
            output: r.get::<_, i64>(9)? as u64,
            cw5: r.get::<_, i64>(10)? as u64,
            cw1h: r.get::<_, i64>(11)? as u64,
            cr: r.get::<_, i64>(12)? as u64,
            cost: r.get(13)?,
        });
    }
    Ok(Events { rows, sessions })
}

/// One hour of one root session.
#[derive(Clone, Debug, Default)]
pub struct SessHour {
    pub minutes: u64,
    pub mode: String,
    pub cost: BTreeMap<String, f64>,
}

impl SessHour {
    pub fn active_minutes(&self) -> u32 {
        self.minutes.count_ones()
    }
}

fn argmax(m: &BTreeMap<String, f64>) -> Option<String> {
    let mut best: Option<(&String, f64)> = None;
    for (k, v) in m {
        if best.map(|(_, bv)| *v > bv).unwrap_or(true) {
            best = Some((k, *v));
        }
    }
    best.map(|(k, _)| k.clone())
}

/// Session-hours keyed by (hour_ts, session index). `rows` must be ordered by session then ts.
pub fn session_hours(rows: &[Ev]) -> BTreeMap<(i64, usize), SessHour> {
    let mut out: BTreeMap<(i64, usize), SessHour> = BTreeMap::new();
    let mut own: BTreeMap<(i64, usize), BTreeMap<String, f64>> = BTreeMap::new();
    let mut tree_mode: BTreeMap<(i64, usize), BTreeMap<String, f64>> = BTreeMap::new();
    for e in rows {
        let h = e.ts.div_euclid(3600) * 3600;
        let m = (e.ts - h) / 60;
        let sh = out.entry((h, e.session)).or_default();
        sh.minutes |= 1u64 << m.clamp(0, 59);
        *sh.cost.entry(e.family.clone()).or_default() += e.cost;
        let mode = format!("{}:{}", e.family, e.effort);
        // A tiny epsilon keeps zero-cost requests countable.
        let w = e.cost + 1e-9;
        if !e.sidechain {
            *own.entry((h, e.session)).or_default().entry(mode.clone()).or_default() += w;
        }
        *tree_mode.entry((h, e.session)).or_default().entry(mode).or_default() += w;
    }
    // Carry the last own mode of a session into hours where only its subagents worked.
    let mut last: HashMap<usize, String> = HashMap::new();
    let keys: Vec<(i64, usize)> = out.keys().copied().collect();
    let mut by_session: Vec<(usize, i64)> = keys.iter().map(|(h, s)| (*s, *h)).collect();
    by_session.sort();
    for (s, h) in by_session {
        let mode = own
            .get(&(h, s))
            .and_then(argmax)
            .or_else(|| last.get(&s).cloned())
            .or_else(|| tree_mode.get(&(h, s)).and_then(argmax))
            .unwrap_or_else(|| "other:unknown".into());
        if own.contains_key(&(h, s)) {
            last.insert(s, mode.clone());
        }
        if let Some(sh) = out.get_mut(&(h, s)) {
            sh.mode = mode;
        }
    }
    out
}

pub fn mode_hours_from(sh: &BTreeMap<(i64, usize), SessHour>, from_hour: i64) -> Vec<ModeHour> {
    let mut agg: BTreeMap<(i64, String), (u32, BTreeMap<String, f64>)> = BTreeMap::new();
    for ((h, _), s) in sh {
        if *h < from_hour {
            continue;
        }
        let e = agg.entry((*h, s.mode.clone())).or_default();
        e.0 += s.active_minutes();
        for (f, c) in &s.cost {
            *e.1.entry(f.clone()).or_default() += c;
        }
    }
    agg.into_iter()
        .map(|((h, mode), (mins, cost))| ModeHour {
            hour_ts: h,
            mode,
            session_minutes: mins,
            cost: cost.into_iter().map(|(family, cost_usd)| FamilyCost { family, cost_usd }).collect(),
        })
        .collect()
}

pub fn hours_sql(conn: &Connection, from: i64, to: i64) -> Result<Vec<HourUsage>> {
    let mut st = conn.prepare_cached(
        "SELECT (ts / 3600) * 3600 AS h, COALESCE(family, 'other'), SUM(cost_usd), SUM(input), SUM(output),
                SUM(cache_write_5m + cache_write_1h), SUM(cache_read), COUNT(*), COUNT(DISTINCT ts / 60)
         FROM usage_event WHERE ts >= ?1 AND ts < ?2 GROUP BY h, 2 ORDER BY h, 2",
    )?;
    let rows = st.query_map(params![from, to], |r| {
        Ok(HourUsage {
            hour_ts: r.get(0)?,
            family: r.get(1)?,
            cost_usd: r.get(2)?,
            input: r.get::<_, i64>(3)? as u64,
            output: r.get::<_, i64>(4)? as u64,
            cache_write: r.get::<_, i64>(5)? as u64,
            cache_read: r.get::<_, i64>(6)? as u64,
            requests: r.get::<_, i64>(7)? as u32,
            active_minutes: r.get::<_, i64>(8)?.min(60) as u16,
            human_minutes: 0,
        })
    })?;
    let mut hours = rows.collect::<std::result::Result<Vec<_>, _>>()?;
    // minutes led by the user, any family: the same value on every family row of the hour
    let human = crate::activity::human_minutes_by_hour(&crate::activity::load(conn, from, to)?);
    for h in hours.iter_mut() {
        h.human_minutes = human.get(&h.hour_ts).copied().unwrap_or(0).min(60);
    }
    Ok(hours)
}

/// In-memory cache of the engine aggregates, refreshed from a "dirty from" hour.
#[derive(Default)]
pub struct AggCache {
    pub from: i64,
    pub valid: bool,
    pub hours: Vec<HourUsage>,
    pub mode_hours: Vec<ModeHour>,
}

impl AggCache {
    /// Bring the cache to `[from, now]`. `dirty_from` = earliest timestamp touched since the last call
    /// (None = nothing new). Only hours from max(dirty hour, last cached hour) are recomputed.
    pub fn refresh(&mut self, conn: &Connection, from: i64, now: i64, dirty_from: Option<i64>) -> Result<()> {
        let from_h = from.div_euclid(3600) * 3600;
        let end = now + 1;
        if !self.valid || from_h < self.from {
            self.full(conn, from_h, end)?;
            return Ok(());
        }
        // Drop hours that fell out of the history range.
        self.hours.retain(|h| h.hour_ts >= from_h);
        self.mode_hours.retain(|h| h.hour_ts >= from_h);
        self.from = from_h;
        // Always recompute the current and previous hour (cheap) plus anything dirty.
        let mut start = (now.div_euclid(3600) - 1) * 3600;
        if let Some(d) = dirty_from {
            start = start.min(d.div_euclid(3600) * 3600);
        }
        let start = start.max(from_h);
        self.hours.retain(|h| h.hour_ts < start);
        self.hours.extend(hours_sql(conn, start, end)?);
        // Load a few hours before `start` so that the carried mode is known.
        let ev = load_events(conn, start - 6 * 3600, end)?;
        let sh = session_hours(&ev.rows);
        self.mode_hours.retain(|h| h.hour_ts < start);
        self.mode_hours.extend(mode_hours_from(&sh, start));
        self.mode_hours.sort_by(|a, b| (a.hour_ts, &a.mode).cmp(&(b.hour_ts, &b.mode)));
        Ok(())
    }

    fn full(&mut self, conn: &Connection, from_h: i64, end: i64) -> Result<()> {
        self.hours = hours_sql(conn, from_h, end)?;
        let ev = load_events(conn, from_h - 6 * 3600, end)?;
        let sh = session_hours(&ev.rows);
        self.mode_hours = mode_hours_from(&sh, from_h);
        self.from = from_h;
        self.valid = true;
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn ev(ts: i64, session: usize, sidechain: bool, family: &str, effort: &str, cost: f64) -> Ev {
        Ev {
            ts,
            session,
            agent: if sidechain { Some("a".into()) } else { None },
            sidechain,
            model: format!("claude-{family}"),
            family: family.into(),
            effort: effort.into(),
            entrypoint: "cli".into(),
            input: 1,
            output: 10,
            cw5: 0,
            cw1h: 0,
            cr: 100,
            cost,
        }
    }

    #[test]
    fn modes_roll_up_subagents_and_count_minutes() {
        let h = 1_794_513_600; // hour aligned
        let rows = vec![
            // session 0: own fable:max cheap, opus:high more expensive -> opus:high dominates
            ev(h + 10, 0, false, "fable", "max", 1.0),
            ev(h + 70, 0, false, "opus", "high", 2.0),
            // subagent of session 0, sonnet, same minute as the first request
            ev(h + 20, 0, true, "sonnet", "medium", 5.0),
            // next hour only subagent work: carried mode
            ev(h + 3600 + 5, 0, true, "sonnet", "medium", 1.0),
            // session 1: only subagent: tree-dominant mode
            ev(h + 100, 1, true, "haiku", "low", 0.5),
        ];
        let mut rows = rows;
        rows.sort_by_key(|e| (e.session, e.ts));
        let sh = session_hours(&rows);
        let s0 = &sh[&(h, 0)];
        assert_eq!(s0.mode, "opus:high");
        assert_eq!(s0.active_minutes(), 2);
        assert!((s0.cost["sonnet"] - 5.0).abs() < 1e-9);
        assert_eq!(sh[&(h + 3600, 0)].mode, "opus:high");
        assert_eq!(sh[&(h, 1)].mode, "haiku:low");
        let mh = mode_hours_from(&sh, 0);
        let first = mh.iter().find(|m| m.hour_ts == h && m.mode == "opus:high").unwrap();
        assert_eq!(first.session_minutes, 2);
        let total: f64 = first.cost.iter().map(|c| c.cost_usd).sum();
        assert!((total - 8.0).abs() < 1e-9);
    }

    #[test]
    fn hours_and_cache() {
        let c = crate::db::open_memory().unwrap();
        let h = 1_794_513_600;
        for (i, (ts, fam, cost)) in [(h + 5, "fable", 1.0), (h + 6, "fable", 2.0), (h + 125, "opus", 4.0), (h + 3700, "fable", 8.0)].iter().enumerate() {
            c.execute(
                "INSERT INTO usage_event(dedupe, ts, session, family, effort, input, output, cost_usd) VALUES(?1, ?2, 's', ?3, 'high', 1, 2, ?4)",
                params![format!("d{i}"), ts, fam, cost],
            )
            .unwrap();
        }
        let hs = hours_sql(&c, h, h + 7200).unwrap();
        assert_eq!(hs.len(), 3);
        assert_eq!((hs[0].family.as_str(), hs[0].requests, hs[0].active_minutes), ("fable", 2, 1));
        assert!(hs.iter().all(|x| x.human_minutes == 0), "no prompt recorded");
        // a prompt in the first minute: the fable and opus rows of that hour both carry it
        c.execute("INSERT INTO prompt_event(uuid, ts, session, kind) VALUES('u', ?1, 's', 'prompt')", [h + 2]).unwrap();
        crate::db::mark_activity_dirty(&c, h).unwrap();
        crate::activity::refresh(&c).unwrap();
        let hs = hours_sql(&c, h, h + 7200).unwrap();
        assert_eq!(hs.iter().map(|x| x.human_minutes).collect::<Vec<_>>(), vec![2, 2, 0], "minutes 0 and 2 of the first hour");
        assert!((hs[0].cost_usd - 3.0).abs() < 1e-9);
        let mut cache = AggCache::default();
        cache.refresh(&c, h, h + 7000, None).unwrap();
        assert_eq!(cache.hours.len(), 3);
        c.execute("INSERT INTO usage_event(dedupe, ts, session, family, effort, cost_usd) VALUES('n', ?1, 's', 'fable', 'high', 1.0)", [h + 30]).unwrap();
        cache.refresh(&c, h, h + 7000, Some(h + 30)).unwrap();
        let f = cache.hours.iter().find(|x| x.hour_ts == h && x.family == "fable").unwrap();
        assert_eq!(f.requests, 3);
        assert_eq!(cache.mode_hours.iter().filter(|m| m.hour_ts == h).count(), 1);
    }
}
