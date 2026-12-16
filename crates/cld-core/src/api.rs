//! `cld api <method>` (contract section 7). `pts` = local cost times the latest fitted rate of the
//! primary meter: an estimate that excludes non-local usage.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::{bail, Result};
use cld_engine::{tr, trs, MeterSample};
use rusqlite::params;

use crate::aggregate::{self, Ev, Rates};
use crate::model::*;
use crate::pipeline::{self, Core, WEEK};
use crate::util;

pub fn pts_note() -> &'static str {
    trs!("Points estimés depuis les jetons locaux ; l'usage hors de cette machine n'est pas compté.", "Points estimated from local tokens; usage outside this machine is not counted.")
}

pub fn effort_label(e: &str) -> String {
    match e {
        "low" => trs!("faible", "low"),
        "medium" => trs!("moyen", "medium"),
        "high" => trs!("élevé", "high"),
        "xhigh" => trs!("très élevé", "very high"),
        "max" => "max",
        _ => trs!("inconnu", "unknown"),
    }
    .into()
}

pub fn mode_label(mode: &str) -> String {
    let (f, e) = mode.split_once(':').unwrap_or((mode, "unknown"));
    format!("{} · {}", util::capitalize(f), effort_label(e))
}

pub fn entrypoint_label(e: &str) -> String {
    match e {
        "cli" => "Terminal".into(),
        "claude-desktop" => "Claude Desktop".into(),
        "claude-vscode" => "VS Code".into(),
        "sdk-cli" | "sdk-ts" | "sdk-py" => "SDK".into(),
        "" => trs!("inconnu", "unknown").into(),
        o => o.into(),
    }
}

fn rates(core: &Core) -> Rates {
    pipeline::rates(core, None, "weekly_all")
}

#[derive(Default)]
struct Acc {
    label: String,
    pts: f64,
    cost: f64,
    input: u64,
    output: u64,
    cw: u64,
    cr: u64,
    req: u64,
    minutes: HashSet<(usize, i64)>,
    /// Among `minutes`, those led by the user.
    led: HashSet<(usize, i64)>,
}

impl Acc {
    fn add(&mut self, e: &Ev, pts: f64, led: bool) {
        let key = (e.session, e.ts.div_euclid(60));
        if led {
            self.led.insert(key);
        }
        self.pts += pts;
        self.cost += e.cost;
        self.input += e.input;
        self.output += e.output;
        self.cw += e.cw5 + e.cw1h;
        self.cr += e.cr;
        self.req += 1;
        self.minutes.insert(key);
    }
    /// (human hours, autonomous hours): distinct minutes, whatever the number of sessions.
    fn who(&self) -> (f64, f64) {
        crate::activity::hours(self.minutes.iter().map(|k| (k.1, self.led.contains(k))))
    }
    fn total(&self) -> BreakdownTotal {
        BreakdownTotal {
            pts: util::round2(self.pts),
            cost_usd: util::round2(self.cost),
            input: self.input,
            output: self.output,
            cache_write: self.cw,
            cache_read: self.cr,
            requests: self.req,
            session_hours: util::round2(self.minutes.len() as f64 / 60.0),
        }
    }
    fn row(&self, key: String, total_pts: f64, total_cost: f64) -> BreakdownRow {
        let share = if total_pts > 0.0 {
            self.pts / total_pts
        } else if total_cost > 0.0 {
            self.cost / total_cost
        } else {
            0.0
        };
        let (human, autonomous) = self.who();
        BreakdownRow {
            key,
            label: self.label.clone(),
            pts: util::round2(self.pts),
            cost_usd: util::round2(self.cost),
            input: self.input,
            output: self.output,
            cache_write: self.cw,
            cache_read: self.cr,
            requests: self.req,
            session_hours: util::round2(self.minutes.len() as f64 / 60.0),
            human_hours: util::round2(human),
            autonomous_hours: util::round2(autonomous),
            share: util::round4(share),
        }
    }
}

pub const BREAKDOWN_BY: [&str; 10] = ["model", "family", "effort", "mode", "project", "session", "entrypoint", "day", "hour", "weekday_hour"];

pub fn breakdown(core: &Core, from: i64, to: i64, by: &str, limit: Option<usize>) -> Result<Breakdown> {
    if !BREAKDOWN_BY.contains(&by) {
        bail!(tr!("--by doit être l'un de: {}", "--by must be one of: {}", BREAKDOWN_BY.join(", ")));
    }
    let ev = aggregate::load_events(&core.conn, from, to)?;
    let r = rates(core);
    let modes = if by == "mode" { aggregate::session_hours(&ev.rows) } else { BTreeMap::new() };
    // (session, minute) pairs led by the user
    let sidx: HashMap<&str, usize> = ev.sessions.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect();
    let led: HashSet<(usize, i64)> = crate::activity::load(&core.conn, from, to)?
        .iter()
        .filter(|m| m.led)
        .filter_map(|m| sidx.get(m.session.as_str()).map(|i| (*i, m.minute_ts.div_euclid(60))))
        .collect();
    let mut rows: BTreeMap<String, Acc> = BTreeMap::new();
    let mut total = Acc::default();
    for e in &ev.rows {
        let s = &ev.sessions[e.session];
        let (key, label) = match by {
            "model" => (e.model.clone(), e.model.clone()),
            "family" => (e.family.clone(), util::capitalize(&e.family)),
            "effort" => (e.effort.clone(), effort_label(&e.effort)),
            "mode" => {
                let h = e.ts.div_euclid(3600) * 3600;
                let m = modes.get(&(h, e.session)).map(|m| m.mode.clone()).unwrap_or_else(|| format!("{}:{}", e.family, e.effort));
                let l = mode_label(&m);
                (m, l)
            }
            "project" => {
                let k = if s.project.is_empty() { "(inconnu)".to_string() } else { s.project.clone() };
                let l = if s.project_label.is_empty() { k.clone() } else { s.project_label.clone() };
                (k, l)
            }
            "session" => (s.id.clone(), pipeline::display_title(s)),
            "entrypoint" => (e.entrypoint.clone(), entrypoint_label(&e.entrypoint)),
            "day" => {
                let (_, d) = util::day_start(e.ts, &core.tz, core.cfg.day_start_hour);
                let wd = util::WEEKDAYS_FR_SHORT[d.weekday().to_monday_zero_offset() as usize];
                (d.to_string(), format!("{wd} {:02}/{:02}", d.day(), d.month()))
            }
            "hour" => {
                let z = util::zoned(e.ts, &core.tz);
                (format!("{:02}", z.hour()), format!("{} h", z.hour()))
            }
            _ => {
                let z = util::zoned(e.ts, &core.tz);
                let wd = util::weekday_index(&z);
                (format!("{wd}-{:02}", z.hour()), format!("{} {} h", util::WEEKDAYS_FR_SHORT[wd], z.hour()))
            }
        };
        let pts = r.pts(&e.family, e.cost);
        let is_led = led.contains(&(e.session, e.ts.div_euclid(60)));
        total.add(e, pts, is_led);
        let a = rows.entry(key).or_insert_with(|| Acc { label, ..Default::default() });
        a.add(e, pts, is_led);
    }
    let (tp, tc) = (total.pts, total.cost);
    let mut out: Vec<BreakdownRow> = rows.into_iter().map(|(k, a)| a.row(k, tp, tc)).collect();
    if !matches!(by, "day" | "hour" | "weekday_hour") {
        out.sort_by(|a, b| b.pts.partial_cmp(&a.pts).unwrap_or(std::cmp::Ordering::Equal).then(b.cost_usd.partial_cmp(&a.cost_usd).unwrap_or(std::cmp::Ordering::Equal)).then(a.key.cmp(&b.key)));
    }
    if let Some(n) = limit {
        out.truncate(n);
    }
    Ok(Breakdown { from, to, by: by.into(), total: total.total(), rows: out, note: pts_note().into() })
}

/// Positive increments of a meter between consecutive samples: (from_ts, to_ts, points).
/// Small drops are noise (running maximum); a drop of max(2, 30 %) is a reset.
pub fn increments(samples: &[MeterSample]) -> Vec<(i64, i64, f64)> {
    let mut out = Vec::new();
    let mut it = samples.iter();
    let Some(first) = it.next() else { return out };
    let (mut prev_ts, mut level) = (first.ts, first.pct);
    for s in it {
        if s.pct <= level - f64::max(2.0, 0.3 * level) {
            out.push((prev_ts, s.ts, s.pct.max(0.0)));
            level = s.pct;
        } else if s.pct > level {
            out.push((prev_ts, s.ts, s.pct - level));
            level = s.pct;
        }
        prev_ts = s.ts;
    }
    out
}

fn bucket_starts(core: &Core, from: i64, to: i64, bucket: &str) -> Vec<i64> {
    let mut v = Vec::new();
    if bucket == "hour" {
        let mut t = from.div_euclid(3600) * 3600;
        while t < to && v.len() < 24 * 800 {
            v.push(t);
            t += 3600;
        }
    } else {
        let (mut t, mut d) = util::day_start(from, &core.tz, core.cfg.day_start_hour);
        while t < to && v.len() < 3000 {
            v.push(t);
            d = d.tomorrow().unwrap_or(d);
            t = util::local_to_ts(d, core.cfg.day_start_hour, &core.tz);
        }
    }
    v
}

fn bucket_of(starts: &[i64], ts: i64) -> Option<usize> {
    if starts.is_empty() || ts < starts[0] {
        return None;
    }
    Some(match starts.binary_search(&ts) {
        Ok(i) => i,
        Err(i) => i - 1,
    })
}

pub fn timeline(core: &Core, from: i64, to: i64, bucket: &str) -> Result<Timeline> {
    if bucket != "hour" && bucket != "day" {
        bail!(trs!("--bucket doit être hour ou day", "--bucket must be hour or day"));
    }
    let starts = bucket_starts(core, from, to, bucket);
    let mut pts: Vec<TimelinePoint> = starts.iter().map(|&ts| TimelinePoint { ts, ..Default::default() }).collect();
    let r = rates(core);
    let ev = aggregate::load_events(&core.conn, starts.first().copied().unwrap_or(from), to)?;
    for e in &ev.rows {
        if let Some(i) = bucket_of(&starts, e.ts) {
            let p = r.pts(&e.family, e.cost);
            let b = &mut pts[i];
            b.pts += p;
            *b.by_family.entry(e.family.clone()).or_default() += p;
            b.cost_usd += e.cost;
            b.requests += 1;
        }
    }
    // Meter climb per bucket from the primary meter's samples.
    let samples = pipeline::load_samples(&core.conn, &core.org(), from - 86_400)?;
    let mut meter = vec![0.0f64; starts.len()];
    let mut covered = vec![false; starts.len()];
    if let Some(s) = samples.get("weekly_all") {
        for (a, b, du) in increments(s) {
            if b < from || a >= to {
                continue;
            }
            if b - a <= 6 * 3600 && b > a {
                // Spread uniformly over the buckets of [a, b].
                let span = (b - a) as f64;
                for (i, &st) in starts.iter().enumerate() {
                    let en = starts.get(i + 1).copied().unwrap_or(to);
                    let ov = (en.min(b) - st.max(a)).max(0) as f64;
                    if ov > 0.0 {
                        meter[i] += du * ov / span;
                    }
                }
            } else if let Some(i) = bucket_of(&starts, b) {
                meter[i] += du;
            }
        }
        for smp in s {
            if let Some(i) = bucket_of(&starts, smp.ts) {
                if smp.ts < to {
                    covered[i] = true;
                }
            }
        }
    }
    for (i, p) in pts.iter_mut().enumerate() {
        if covered[i] || meter[i] > 0.0 {
            p.non_local_pts = util::round2((meter[i] - p.pts).max(0.0));
        }
        p.pts = util::round2(p.pts);
        p.cost_usd = util::round2(p.cost_usd);
        for v in p.by_family.values_mut() {
            *v = util::round2(*v);
        }
    }
    Ok(Timeline { bucket: bucket.into(), points: pts })
}

pub fn sessions(core: &Core, from: i64, to: i64, sort: &str, limit: usize) -> Result<Sessions> {
    if !matches!(sort, "pts" | "cost" | "start") {
        bail!(trs!("--sort doit être pts, cost ou start", "--sort must be pts, cost or start"));
    }
    let ev = aggregate::load_events(&core.conn, from, to)?;
    let r = rates(core);
    #[derive(Default)]
    struct A {
        start: i64,
        end: i64,
        minutes: BTreeSet<i64>,
        agents: BTreeSet<String>,
        req: u64,
        pts: f64,
        cost: f64,
        out: u64,
        own: BTreeMap<String, f64>,
        tree: BTreeMap<String, f64>,
        ep: BTreeMap<String, u64>,
    }
    let mut acc: BTreeMap<usize, A> = BTreeMap::new();
    for e in &ev.rows {
        let a = acc.entry(e.session).or_insert_with(|| A { start: e.ts, end: e.ts, ..Default::default() });
        a.start = a.start.min(e.ts);
        a.end = a.end.max(e.ts);
        a.minutes.insert(e.ts.div_euclid(60));
        if let Some(g) = &e.agent {
            a.agents.insert(g.clone());
        }
        a.req += 1;
        a.pts += r.pts(&e.family, e.cost);
        a.cost += e.cost;
        a.out += e.output;
        let m = format!("{}:{}", e.family, e.effort);
        if !e.sidechain {
            *a.own.entry(m.clone()).or_default() += e.cost + 1e-9;
        }
        *a.tree.entry(m).or_default() += e.cost + 1e-9;
        *a.ep.entry(e.entrypoint.clone()).or_default() += 1;
    }
    let pick = |m: &BTreeMap<String, f64>| {
        m.iter().fold(None::<(&String, f64)>, |b, (k, v)| if b.map(|(_, bv)| *v > bv).unwrap_or(true) { Some((k, *v)) } else { b }).map(|(k, _)| k.clone()).unwrap_or_default()
    };
    let mut rows: Vec<SessionRow> = acc
        .into_iter()
        .map(|(si, a)| {
            let s = &ev.sessions[si];
            SessionRow {
                session: s.id.clone(),
                title: pipeline::display_title(s),
                project: s.project_label.clone(),
                entrypoint: if s.entrypoint.is_empty() { a.ep.iter().max_by_key(|(_, n)| **n).map(|(k, _)| k.clone()).unwrap_or_default() } else { s.entrypoint.clone() },
                mode: if a.own.is_empty() { pick(&a.tree) } else { pick(&a.own) },
                start: a.start,
                end: a.end,
                session_hours: util::round2(a.minutes.len() as f64 / 60.0),
                agents: a.agents.len() as u32,
                requests: a.req,
                pts: util::round2(a.pts),
                cost_usd: util::round2(a.cost),
                output: a.out,
            }
        })
        .collect();
    match sort {
        "cost" => rows.sort_by(|a, b| b.cost_usd.partial_cmp(&a.cost_usd).unwrap_or(std::cmp::Ordering::Equal)),
        "start" => rows.sort_by_key(|r| std::cmp::Reverse(r.start)),
        _ => rows.sort_by(|a, b| b.pts.partial_cmp(&a.pts).unwrap_or(std::cmp::Ordering::Equal).then(b.cost_usd.partial_cmp(&a.cost_usd).unwrap_or(std::cmp::Ordering::Equal))),
    }
    rows.truncate(limit);
    Ok(Sessions { rows })
}

pub fn heatmap(core: &Core, now: i64, weeks: u32) -> Result<Heatmap> {
    let weeks = weeks.clamp(1, 520);
    let ev = aggregate::load_events(&core.conn, now - weeks as i64 * WEEK, now + 1)?;
    let r = rates(core);
    let mut cells = vec![vec![0.0f64; 24]; 7];
    for e in &ev.rows {
        let z = util::zoned(e.ts, &core.tz);
        cells[util::weekday_index(&z)][z.hour() as usize] += r.pts(&e.family, e.cost);
    }
    let mut max = 0.0f64;
    for row in cells.iter_mut() {
        for c in row.iter_mut() {
            *c = util::round4(*c / weeks as f64);
            max = max.max(*c);
        }
    }
    Ok(Heatmap { weeks, cells, max })
}

pub fn tokens(core: &Core, from: i64, to: i64) -> Result<Tokens> {
    let mut st = core.conn.prepare(
        "SELECT COALESCE(family, 'other'), SUM(input), SUM(output), SUM(cache_write_5m), SUM(cache_write_1h), SUM(cache_read), COUNT(*), SUM(cost_usd)
         FROM usage_event WHERE ts >= ?1 AND ts < ?2 GROUP BY 1 ORDER BY 1",
    )?;
    let fams = st.query_map(params![from, to], |r| {
        Ok(FamilyTokens {
            family: r.get(0)?,
            input: r.get::<_, i64>(1)? as u64,
            output: r.get::<_, i64>(2)? as u64,
            cache_write_5m: r.get::<_, i64>(3)? as u64,
            cache_write_1h: r.get::<_, i64>(4)? as u64,
            cache_read: r.get::<_, i64>(5)? as u64,
            requests: r.get::<_, i64>(6)? as u64,
            cost_usd: util::round2(r.get(7)?),
        })
    })?;
    let by_family: Vec<FamilyTokens> = fams.collect::<std::result::Result<_, _>>()?;
    let mut t = TokenTotal::default();
    for f in &by_family {
        t.input += f.input;
        t.output += f.output;
        t.cache_write_5m += f.cache_write_5m;
        t.cache_write_1h += f.cache_write_1h;
        t.cache_read += f.cache_read;
        t.requests += f.requests;
        t.cost_usd += f.cost_usd;
    }
    t.cost_usd = util::round2(t.cost_usd);
    let denom = (t.input + t.cache_write_5m + t.cache_write_1h + t.cache_read) as f64;
    Ok(Tokens {
        from,
        to,
        cache_hit_ratio: if denom > 0.0 { util::round4(t.cache_read as f64 / denom) } else { 0.0 },
        avg_output_per_request: if t.requests > 0 { util::round2(t.output as f64 / t.requests as f64) } else { 0.0 },
        total: t,
        by_family,
    })
}

pub fn forecast_log(core: &Core, now: i64, meter: &str, window_end: i64) -> Result<ForecastLog> {
    let mut st = core.conn.prepare(
        "SELECT ts, used, p10, p50, p90, p_hit, method FROM forecast_log WHERE meter = ?1 AND ABS(window_end - ?2) <= 1800 ORDER BY ts",
    )?;
    let rows = st.query_map(params![meter, window_end], |r| {
        Ok(ForecastLogRow {
            ts: r.get(0)?,
            used: r.get::<_, Option<f64>>(1)?.unwrap_or(0.0),
            p10: r.get::<_, Option<f64>>(2)?.unwrap_or(0.0),
            p50: r.get::<_, Option<f64>>(3)?.unwrap_or(0.0),
            p90: r.get::<_, Option<f64>>(4)?.unwrap_or(0.0),
            p_hit: r.get::<_, Option<f64>>(5)?.unwrap_or(0.0),
            method: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
        })
    })?;
    let points: Vec<ForecastLogRow> = rows.collect::<std::result::Result<_, _>>()?;
    let w = util::meter_window_s(meter);
    let complete = window_end <= now;
    let final_pct = if complete {
        let samples = pipeline::load_samples(&core.conn, &core.org(), window_end - w)?;
        samples.get(meter).and_then(|v| {
            v.iter().filter(|s| s.ts > window_end - w && s.ts <= window_end).map(|s| s.pct).fold(None, |m: Option<f64>, p| Some(m.map_or(p, |m| m.max(p))))
        })
    } else {
        None
    };
    Ok(ForecastLog { meter: meter.into(), window_start: window_end - w, window_end, complete, final_pct, points })
}

pub fn calendar_add(core: &Core, from: i64, to: i64, regime: &str, label: &str) -> Result<CalendarList> {
    if !matches!(regime, "busy" | "free" | "away" | "intense") {
        bail!(trs!("--regime doit être busy, free, away ou intense", "--regime must be busy, free, away or intense"));
    }
    if to <= from {
        bail!(trs!("--to doit être après --from", "--to must be after --from"));
    }
    core.conn.execute("INSERT INTO calendar(start_ts, end_ts, regime, label) VALUES(?1, ?2, ?3, ?4)", params![from, to, regime, label])?;
    Ok(CalendarList { rows: pipeline::calendar_rows(&core.conn)? })
}

/// Set the mode of one local day ("normal" removes it). Replaces whatever day mode the day had.
pub fn day_set(core: &Core, date: &str, mode: &str) -> Result<DaySet> {
    if !matches!(mode, "normal" | "intense" | "away") {
        bail!(trs!("--mode doit être normal, intense ou away", "--mode must be normal, intense or away"));
    }
    let d: jiff::civil::Date = date.trim().parse().map_err(|_| anyhow::anyhow!(trs!("--date doit être AAAA-MM-JJ", "--date must be YYYY-MM-DD")))?;
    let key = d.to_string();
    let (start, end) = pipeline::day_bounds(core, d);
    let tx = core.conn.unchecked_transaction()?;
    tx.execute("DELETE FROM calendar WHERE day = ?1", [&key])?;
    if mode != "normal" {
        tx.execute("INSERT INTO calendar(start_ts, end_ts, regime, label, day) VALUES(?1, ?2, ?3, '', ?4)", params![start, end, mode, key])?;
    }
    tx.commit()?;
    Ok(DaySet { ok: true })
}

/// Day modes of the current and the next window of the primary meter.
pub fn day_list(core: &Core, now: i64) -> Result<DayList> {
    // end of the current window: the latest reset announced for the weekly meter, moved on to
    // the future; without one, a week from now
    let reset: Option<i64> = core
        .conn
        .query_row(
            "SELECT resets_at FROM quota_sample WHERE meter = 'weekly_all' AND resets_at IS NOT NULL ORDER BY ts DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .ok();
    let mut end = reset.filter(|r| *r > 0).unwrap_or(now + WEEK);
    if end <= now {
        end += ((now - end) / WEEK + 1) * WEEK;
    }
    let (from, to) = (end - WEEK, end + WEEK);
    let mut rows = Vec::new();
    for (date, mode) in pipeline::day_modes(&core.conn)? {
        let (s, e) = pipeline::day_bounds(core, date);
        if e > from && s < to {
            rows.push(DayModeRow { date: date.to_string(), mode });
        }
    }
    Ok(DayList { rows })
}

/// The declared limit resets: usable ones first, then those used or expired in the last 30 days.
pub fn reset_list(core: &Core, now: i64) -> Result<GrantList> {
    let rows = pipeline::grants(&core.conn, now)?
        .into_iter()
        .filter_map(|g| {
            let state = if g.used_at.is_some() {
                "used"
            } else if g.grant.expires_at.is_some_and(|x| x <= now) {
                "expired"
            } else {
                "available"
            };
            let gone_at = g.used_at.or(g.grant.expires_at).unwrap_or(now);
            if state != "available" && now - gone_at > 30 * 86_400 {
                return None;
            }
            Some(GrantRow {
                id: g.grant.id,
                label: pipeline::grant_label(&g.grant.kind),
                kind: g.grant.kind,
                expires_at: g.grant.expires_at,
                created_at: g.created_at,
                used_at: g.used_at,
                planned_day: g.planned_day.filter(|_| state == "available"),
                state: state.into(),
            })
        })
        .collect();
    Ok(GrantList { rows })
}

/// Expiry given as unix seconds or as a local date ("2026-12-20", end of that day; or
/// "2026-12-20 18:30").
pub fn parse_expiry(core: &Core, raw: &str) -> Result<i64> {
    let s = raw.trim();
    if let Ok(ts) = s.parse::<i64>() {
        if ts <= 0 {
            bail!(trs!("--expires doit être une date à venir", "--expires must be a future date"));
        }
        return Ok(if ts > 100_000_000_000 { ts / 1000 } else { ts });
    }
    let bad = || anyhow::anyhow!(trs!("--expires doit être des secondes Unix, AAAA-MM-JJ ou « AAAA-MM-JJ HH:MM »", "--expires must be Unix seconds, YYYY-MM-DD or \"YYYY-MM-DD HH:MM\""));
    let (date, time) = match s.split_once(|c: char| c == ' ' || c == 'T') {
        Some((d, t)) => (d, Some(t)),
        None => (s, None),
    };
    let d: jiff::civil::Date = date.parse().map_err(|_| bad())?;
    let (h, m) = match time {
        Some(t) => {
            let (h, m) = t.split_once(':').ok_or_else(bad)?;
            (h.parse::<i8>().map_err(|_| bad())?, m.get(..2).unwrap_or(m).parse::<i8>().map_err(|_| bad())?)
        }
        None => (23, 59),
    };
    if !(0..24).contains(&h) || !(0..60).contains(&m) {
        return Err(bad());
    }
    let dt = d.at(h, m, 0, 0).to_zoned(core.tz.clone()).map_err(|_| bad())?;
    Ok(dt.timestamp().as_second())
}

/// Declare `count` limit resets of one kind ("weekly", "fable", ...) with the same expiry.
pub fn reset_add(core: &Core, kind: &str, expires: Option<&str>, count: u32, now: i64) -> Result<GrantList> {
    let Some(kind) = pipeline::grant_kind(kind) else {
        bail!(trs!("--kind doit être weekly (toute la semaine) ou un modèle, par exemple fable", "--kind must be weekly (the whole week) or a model, for example fable"));
    };
    let expires_at = match expires.map(str::trim).filter(|e| !e.is_empty()) {
        Some(e) => Some(parse_expiry(core, e)?),
        None => None,
    };
    if expires_at.is_some_and(|x| x <= now) {
        bail!(trs!("--expires est déjà passé", "--expires is already in the past"));
    }
    if !(1..=20).contains(&count) {
        bail!(trs!("--count doit être entre 1 et 20", "--count must be between 1 and 20"));
    }
    for _ in 0..count {
        core.conn.execute("INSERT INTO reset_grant(kind, expires_at, created_at) VALUES(?1, ?2, ?3)", params![kind, expires_at, now])?;
    }
    reset_list(core, now)
}

pub fn reset_remove(core: &Core, id: i64, now: i64) -> Result<GrantList> {
    let n = core.conn.execute("DELETE FROM reset_grant WHERE id = ?1", [id])?;
    if n == 0 {
        bail!(tr!("reset {id} introuvable", "reset {id} not found"));
    }
    reset_list(core, now)
}

/// Plan a reset on a local day ("YYYY-MM-DD", like `day-set`), or clear its plan (`None`). The
/// plan of the week then counts it: everything up to 100 before that day, a fresh allowance
/// after it.
pub fn reset_plan(core: &Core, id: i64, date: Option<&str>, now: i64) -> Result<GrantList> {
    let day = match date.map(str::trim).filter(|d| !d.is_empty()) {
        Some(d) => {
            let d: jiff::civil::Date = d.parse().map_err(|_| anyhow::anyhow!(trs!("--date doit être AAAA-MM-JJ", "--date must be YYYY-MM-DD")))?;
            if pipeline::day_bounds(core, d).1 <= now {
                bail!(trs!("ce jour est déjà passé", "that day is already past"));
            }
            Some(d.to_string())
        }
        None => None,
    };
    let n = core.conn.execute("UPDATE reset_grant SET planned_day = ?2 WHERE id = ?1 AND used_at IS NULL", params![id, day])?;
    if n == 0 {
        bail!(tr!("reset {id} introuvable ou déjà utilisé", "reset {id} not found or already used"));
    }
    reset_list(core, now)
}

/// Mark a reset as used now (when Cadence did not see it on the meter), or usable again.
pub fn reset_use(core: &Core, id: i64, undo: bool, now: i64) -> Result<GrantList> {
    let n = if undo {
        core.conn.execute("UPDATE reset_grant SET used_at = NULL, used_meter = NULL WHERE id = ?1", [id])?
    } else {
        core.conn.execute("UPDATE reset_grant SET used_at = ?2 WHERE id = ?1 AND used_at IS NULL", params![id, now])?
    };
    if n == 0 {
        bail!(tr!("reset {id} introuvable{}", "reset {id} not found{}", if undo { "" } else { trs!(" ou déjà utilisé", " or already used") }));
    }
    reset_list(core, now)
}

pub fn calendar_remove(core: &Core, id: i64) -> Result<CalendarList> {
    let n = core.conn.execute("DELETE FROM calendar WHERE id = ?1", [id])?;
    if n == 0 {
        bail!(tr!("période {id} introuvable", "period {id} not found"));
    }
    Ok(CalendarList { rows: pipeline::calendar_rows(&core.conn)? })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(ts: i64, pct: f64) -> MeterSample {
        MeterSample { ts, pct, resets_at: None, source: "x".into() }
    }

    #[test]
    fn increments_with_noise_and_reset() {
        let v = vec![s(0, 30.0), s(10, 30.4), s(20, 30.0), s(30, 31.0), s(40, 2.0), s(50, 3.0)];
        let inc = increments(&v);
        let total: f64 = inc.iter().map(|x| x.2).sum();
        // +0.4, +0.6 (from the 30.4 running max), reset to 2, +1
        assert!((total - 4.0).abs() < 1e-9, "{inc:?}");
    }

    #[test]
    fn labels() {
        assert_eq!(mode_label("fable:max"), "Fable · max");
        assert_eq!(entrypoint_label("claude-desktop"), "Claude Desktop");
    }
}
