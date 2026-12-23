//! End-to-end tests on hand-written fixtures in a temporary tree: incremental reading (appended
//! bytes, truncated / replaced file, partial last line), cross-file dedupe, sources, pipeline and
//! API methods. No real user data.

use std::io::Write;
use std::path::{Path, PathBuf};

use cld_core::aggregate::AggCache;
use cld_core::config::Config;
use cld_core::paths::Paths;
use cld_core::pipeline::{self, Core, IngestPlan};
use cld_core::{api, db, sources, transcripts};

fn tmp(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn asst(id: &str, out: u64, ts: &str, session: &str) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"{ts}","sessionId":"{session}","cwd":"/home/u/Miam","entrypoint":"claude-desktop","version":"2.1.321","gitBranch":"main","isSidechain":false,"requestId":"req_{id}","perTurnEffort":"max","message":{{"id":"msg_{id}","model":"claude-fable-5-2","usage":{{"input_tokens":10,"output_tokens":{out},"cache_creation":{{"ephemeral_5m_input_tokens":0,"ephemeral_1h_input_tokens":1000}},"cache_read_input_tokens":100000}}}}}}"#
    ) + "\n"
}

fn setup(name: &str) -> (Core, PathBuf) {
    let root = tmp(name);
    let claude = root.join("claude");
    let desktop = root.join("desktop");
    std::fs::create_dir_all(claude.join("projects/-home-u-Miam/s1/subagents")).unwrap();
    std::fs::create_dir_all(desktop.join("claude-code-sessions/acc-1/org-uuid-1")).unwrap();
    std::fs::write(desktop.join("claude-code-sessions/acc-1/org-uuid-1/local_x.json"), "{}").unwrap();
    let paths = Paths::at(&root);
    std::fs::create_dir_all(&paths.config_dir).unwrap();
    let cfg = format!(
        "claude_dir = \"{}\"\nclaude_desktop_dir = \"{}\"\nclaude_json = \"{}\"\ntz = \"Europe/Paris\"\nplan = \"ultra\"\n[notify]\nenabled = false\n",
        claude.display(),
        desktop.display(),
        root.join("claude.json").display()
    );
    std::fs::write(paths.config_file(), cfg).unwrap();
    std::fs::write(
        root.join("claude.json"),
        r#"{"numStartups": 3, "oauthAccount": {"organizationUuid": "org-uuid-1", "accountUuid": "acc-1", "emailAddress": "someone@example.invalid", "organizationRateLimitTier": "default_claude_max_20x", "hasExtraUsageEnabled": false},
            "cachedUsageUtilization": {"fetchedAtMs": 1794240755351, "accountUuid": "acc-1", "utilization": {"seven_day": {"utilization": 33, "resets_at": "2026-11-12T20:00:00.235777+00:00"},
              "limits": [{"kind": "weekly_all", "percent": 33, "resets_at": "2026-11-12T20:00:00.235777+00:00"},
                         {"kind": "weekly_scoped", "percent": 4, "resets_at": "2026-11-12T20:00:00+00:00", "scope": {"model": {"display_name": "Fable"}}}],
              "weekly_scoped_shares": [{"limit_index": 1, "allowance_percent_of_weekly": 40}]}}}"#,
    )
    .unwrap();
    let core = Core::open(&paths).unwrap();
    (core, claude.join("projects"))
}

fn count(core: &Core, sql: &str) -> i64 {
    core.conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn incremental_reading_and_dedupe() {
    let (core, projects) = setup("incr");
    let main = projects.join("-home-u-Miam/s1.jsonl");
    // Two streamed records of one message, a second message, and a partial last line.
    let mut f = std::fs::File::create(&main).unwrap();
    f.write_all(asst("a", 5, "2026-11-12T20:00:00Z", "s1").as_bytes()).unwrap();
    f.write_all(asst("a", 50, "2026-11-12T20:00:01Z", "s1").as_bytes()).unwrap();
    f.write_all(br#"{"type":"user","timestamp":"2026-11-12T20:00:02Z","message":{"content":"private text"}}"#).unwrap();
    f.write_all(b"\n").unwrap();
    let partial = asst("b", 7, "2026-11-12T20:01:00Z", "s1");
    f.write_all(&partial.as_bytes()[..40]).unwrap();
    drop(f);
    let cfg = core.cfg.clone();
    let files = transcripts::discover(&projects);
    assert_eq!(files.len(), 1);
    let st = transcripts::ingest_files(&core.conn, &cfg, None, &files, &mut |_, _, _| {}).unwrap();
    assert_eq!(st.events_parsed, 2);
    assert_eq!(count(&core, "SELECT COUNT(*) FROM usage_event"), 1);
    assert_eq!(count(&core, "SELECT output FROM usage_event"), 50);
    let off1 = count(&core, "SELECT offset FROM ingest_file");
    assert!(off1 > 0 && (off1 as u64) < std::fs::metadata(&main).unwrap().len());

    // Complete the partial line and append a duplicate with a larger output.
    let mut f = std::fs::OpenOptions::new().append(true).open(&main).unwrap();
    f.write_all(&partial.as_bytes()[40..]).unwrap();
    f.write_all(asst("a", 60, "2026-11-12T20:00:03Z", "s1").as_bytes()).unwrap();
    drop(f);
    let st = transcripts::ingest_files(&core.conn, &cfg, None, &files, &mut |_, _, _| {}).unwrap();
    assert_eq!(st.events_parsed, 2, "only appended bytes are parsed");
    assert_eq!(count(&core, "SELECT COUNT(*) FROM usage_event"), 2);
    assert_eq!(count(&core, "SELECT output FROM usage_event WHERE dedupe = 'msg_a:req_a'"), 60);

    // Unchanged file: nothing read.
    let st = transcripts::ingest_files(&core.conn, &cfg, None, &files, &mut |_, _, _| {}).unwrap();
    assert_eq!((st.files_read, st.lines), (0, 0));

    // A resumed session copies history into another file (cross-file duplicate, smaller output).
    let sub = projects.join("-home-u-Miam/s1/subagents/agent-x1.jsonl");
    std::fs::write(&sub, asst("a", 20, "2026-11-12T20:00:00Z", "s1").replace("\"isSidechain\":false", "\"isSidechain\":true") + &asst("c", 9, "2026-11-12T20:05:00Z", "s1")).unwrap();
    let files = transcripts::discover(&projects);
    assert_eq!(files.len(), 2);
    transcripts::ingest_files(&core.conn, &cfg, None, &files, &mut |_, _, _| {}).unwrap();
    assert_eq!(count(&core, "SELECT COUNT(*) FROM usage_event"), 3);
    assert_eq!(count(&core, "SELECT output FROM usage_event WHERE dedupe = 'msg_a:req_a'"), 60, "larger output wins");

    // Truncated / rewritten file: re-read from the start, idempotent.
    std::fs::write(&main, asst("a", 70, "2026-11-12T20:00:00Z", "s1")).unwrap();
    let st = transcripts::ingest_files(&core.conn, &cfg, None, &files, &mut |_, _, _| {}).unwrap();
    assert_eq!(st.files_reset, 1);
    assert_eq!(count(&core, "SELECT COUNT(*) FROM usage_event"), 3, "no row deleted, no duplicate");
    assert_eq!(count(&core, "SELECT output FROM usage_event WHERE dedupe = 'msg_a:req_a'"), 70);

    // Vanished file: rows stay.
    std::fs::remove_file(&sub).unwrap();
    transcripts::ingest_all(&core.conn, &cfg, None, &mut |_, _, _| {}).unwrap();
    assert_eq!(count(&core, "SELECT COUNT(*) FROM usage_event"), 3);

    // Session metadata, no private text stored anywhere.
    let (label, ep): (String, String) = core.conn.query_row("SELECT project_label, entrypoint FROM session WHERE id = 's1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((label.as_str(), ep.as_str()), ("Miam", "claude-desktop"));
    let dump: String = core.conn.query_row("SELECT group_concat(COALESCE(title,'') || COALESCE(project,''), '|') FROM session", [], |r| r.get(0)).unwrap();
    assert!(!dump.contains("private"));
}

#[test]
fn sources_pipeline_and_api() {
    let (core, projects) = setup("pipe");
    let now = cld_core::util::now();
    let iso = |t: i64| jiff::Timestamp::from_second(t).unwrap().to_string();
    let mut lines = String::new();
    for i in 0..20 {
        lines += &asst(&format!("m{i}"), 1000 + i, &iso(now - 2400 + i as i64 * 120), "s1");
    }
    lines += r#"{"type":"custom-title","sessionId":"s1","customTitle":"Refonte du parseur"}"#;
    lines += "\n";
    // two prompts typed by the user: just before the first request, and ten minutes ago
    for (i, t) in [now - 2405, now - 610].into_iter().enumerate() {
        lines += &format!(
            r#"{{"type":"user","uuid":"prompt-{i}","timestamp":"{}","sessionId":"s1","entrypoint":"claude-desktop","isSidechain":false,"permissionMode":"default","promptSource":"sdk","origin":{{"kind":"human"}},"message":{{"role":"user","content":"never stored"}}}}"#,
            iso(t)
        );
        lines += "\n";
    }
    std::fs::write(projects.join("-home-u-Miam/s1.jsonl"), lines).unwrap();
    let root = core.paths.data_dir.parent().unwrap().to_path_buf();
    let hist = format!(
        r#"{{"version":2,"samples":[{{"t":{},"org":"org-uuid-1","u":{{"sd":40,"fh":3}}}},{{"t":{},"org":"org-uuid-1","u":{{"sd":44}}}},{{"t":{},"org":"other-org","u":{{"sd":90}}}}]}}"#,
        (now - 1800) * 1000,
        (now - 300) * 1000,
        (now - 200) * 1000
    );
    std::fs::write(root.join("desktop/plan-usage-history.json"), hist).unwrap();
    let rep = pipeline::ingest(&core, &IngestPlan::full(), &mut |_, _| {});
    assert!(rep.errors.is_empty(), "{:?}", rep.errors);
    assert_eq!(rep.transcripts.events_parsed, 20);
    assert_eq!(rep.transcripts.prompts, 2);
    assert_eq!(count(&core, "SELECT prompts FROM session WHERE id = 's1'"), 2);
    assert_eq!(count(&core, "SELECT requests FROM session WHERE id = 's1'"), 20);
    assert_eq!(count(&core, "SELECT SUM(requests) FROM activity_minute"), 20);
    assert_eq!(count(&core, "SELECT SUM(user_prompts) FROM activity_minute"), 2);
    assert_eq!(rep.desktop_history, 4);
    assert_eq!(rep.cli_cache, 0, "~/.claude.json (terminal account) is not read");
    assert!(pipeline::initial_import_done(&core.conn));
    let org = core.org().unwrap();
    assert_eq!(org.len(), 12);
    // Re-import is idempotent.
    assert_eq!(sources::import_desktop_history(&core.conn, &root.join("desktop/plan-usage-history.json"), Some(&org), true).unwrap(), 0);

    // A push from the mod.
    let push: sources::Push = serde_json::from_str(&format!(
        r#"{{"v":1,"source":"mod","ts":{now},"rate_limits":[{{"kind":"seven_day","percent_used":45.2,"resets_at":{}}}],"windows":[{{"label":"Weekly · Fable","percent_used":80,"resets_at":"{}"}}]}}"#,
        now + 86_400,
        iso(now + 86_400)
    ))
    .unwrap();
    assert_eq!(sources::ingest_push(&core.conn, &push, now, &[]).unwrap(), 2);

    let mut agg = AggCache::default();
    agg.refresh(&core.conn, core.history_from(now), now, None).unwrap();
    let cyc = pipeline::compute(&core, now, &agg, false).unwrap();
    let input = &cyc.input;
    assert_eq!(input.meters[0].key, "weekly_all");
    let all = &input.meters[0];
    assert!(all.samples.iter().all(|s| s.pct < 90.0), "other organisation excluded");
    assert_eq!(all.resets_at.map(|r| r % 60), Some(0));
    let fable = input.meters.iter().find(|m| m.key == "weekly_scoped:fable").unwrap();
    assert_eq!(fable.parent.as_deref(), Some("weekly_all"));
    assert_eq!(fable.allowance_share, Some(0.5), "default share: the terminal usage cache is no longer read");
    assert!(input.meters.iter().any(|m| m.key == "session_5h"), "recent 5 h sample kept");
    assert_eq!(input.current_plan, "ultra");
    assert!(!input.hours.is_empty() && !input.mode_hours.is_empty());
    assert_eq!(input.mode_hours[0].mode, "fable:max");
    // minutes led by the user reach the engine input, hour by hour
    let human: u32 = input.hours.iter().map(|h| h.human_minutes as u32).sum();
    assert!((4..=12).contains(&human), "human minutes {human}");
    assert!(input.hours.iter().all(|h| h.human_minutes <= 60));
    let d = &cyc.dashboard;
    assert_eq!(d.account.plan_label, "Ultra");
    assert_eq!(d.account.org, org);
    assert_eq!(d.collector.events_total, 20);
    assert!(d.collector.quota_sources.iter().any(|q| q.source == "mod"));
    assert!(d.live.sessions.iter().any(|s| s.title == "Refonte du parseur"), "{:?}", d.live.sessions);
    assert!(d.live.local_pts_per_h > 0.0);
    let s = serde_json::to_string(d).unwrap();
    assert!(!s.contains("someone@example"), "e-mail never leaves memory");
    assert!(!s.contains("never stored"));
    assert!(d.today.human_hours + d.today.autonomous_hours <= d.today.session_hours + 0.011, "{:?}", d.today);

    // API methods.
    let b = api::breakdown(&core, now - 86_400, now + 1, "mode", None).unwrap();
    assert_eq!(b.rows.len(), 1);
    assert_eq!(b.total.requests, 20);
    assert!(!b.note.is_empty());
    assert!((b.rows[0].share - 1.0).abs() < 1e-9);
    // 20 active minutes: those within five minutes of a prompt are the user's, the rest autonomous
    let r0 = &b.rows[0];
    assert!(r0.human_hours > 0.05 && r0.autonomous_hours > 0.05, "{r0:?}");
    assert!((r0.human_hours + r0.autonomous_hours - r0.session_hours).abs() < 0.011, "{r0:?}");
    let by_day = api::breakdown(&core, now - 86_400, now + 1, "day", None).unwrap();
    let hh: f64 = by_day.rows.iter().map(|r| r.human_hours).sum();
    assert!((hh - r0.human_hours).abs() < 0.021, "{hh} vs {}", r0.human_hours);
    for by in api::BREAKDOWN_BY {
        api::breakdown(&core, now - 86_400, now + 1, by, Some(3)).unwrap();
    }
    assert!(api::breakdown(&core, 0, 1, "nope", None).is_err());
    let t = api::timeline(&core, now - 7200, now + 1, "hour").unwrap();
    assert!(t.points.len() >= 2);
    let total: u64 = t.points.iter().map(|p| p.requests).sum();
    assert_eq!(total, 20);
    let tday = api::timeline(&core, now - 3 * 86_400, now + 1, "day").unwrap();
    assert!(tday.points.len() >= 3);
    let ss = api::sessions(&core, now - 86_400, now + 1, "pts", 10).unwrap();
    assert_eq!(ss.rows.len(), 1);
    assert_eq!(ss.rows[0].mode, "fable:max");
    let h = api::heatmap(&core, now, 2).unwrap();
    assert_eq!((h.cells.len(), h.cells[0].len()), (7, 24));
    let tk = api::tokens(&core, now - 86_400, now + 1).unwrap();
    assert_eq!(tk.total.requests, 20);
    assert!(tk.cache_hit_ratio > 0.9);
    let cal = api::calendar_add(&core, now, now + 86_400, "free", "Vacances").unwrap();
    assert_eq!(cal.rows.len(), 1);
    assert!(api::calendar_remove(&core, cal.rows[0].id).unwrap().rows.is_empty());
    let cal = api::calendar_add(&core, now, now + 3 * 3600, "intense", "Sprint").unwrap();
    assert_eq!(cal.rows[0].regime, "intense");
    api::calendar_remove(&core, cal.rows[0].id).unwrap();
    assert!(api::calendar_add(&core, now, now + 3600, "holiday", "").is_err());
    // Day modes: one per local day, replaced by the next `day-set`, listed apart from the periods.
    // (the user's day starts at `day_start_hour`: at 01:00 "today" is still yesterday's date)
    let tomorrow = cld_core::util::day_start(now, &core.tz, core.cfg.day_start_hour).1.tomorrow().unwrap().to_string();
    assert!(api::day_set(&core, &tomorrow, "intense").unwrap().ok);
    assert!(api::day_set(&core, &tomorrow, "away").unwrap().ok);
    let dl = api::day_list(&core, now).unwrap();
    assert_eq!(dl.rows, vec![cld_core::model::DayModeRow { date: tomorrow.clone(), mode: "away".into() }]);
    assert!(pipeline::calendar_rows(&core.conn).unwrap().is_empty(), "day modes are not periods");
    let spans = pipeline::calendar_spans(&core).unwrap();
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].regime, "away");
    assert!((82_800..=90_000).contains(&(spans[0].end_ts - spans[0].start_ts)), "one local day");
    assert!(spans[0].start_ts > now && spans[0].start_ts <= now + 86_400);
    // the engine sees it: the day of the plan that falls on it is marked away
    let cyc2 = pipeline::compute(&core, now, &agg, false).unwrap();
    let days = &cyc2.output.meters[0].days;
    assert_eq!(days.iter().filter(|d| d.mode == "away").count(), 1, "{:?}", days.iter().map(|d| (&d.label, &d.mode)).collect::<Vec<_>>());
    assert!(days.iter().all(|d| d.planned_pts >= 0.0));
    // a day far ahead is stored but is not part of the current or the next window
    assert!(api::day_set(&core, "2031-01-15", "intense").unwrap().ok);
    assert_eq!(api::day_list(&core, now).unwrap().rows.len(), 1);
    assert!(api::day_set(&core, &tomorrow, "normal").unwrap().ok);
    assert!(api::day_list(&core, now).unwrap().rows.is_empty());
    assert!(api::day_set(&core, "2026-13-40", "away").is_err());
    assert!(api::day_set(&core, &tomorrow, "busy").is_err());
    let fl = api::forecast_log(&core, now, "weekly_all", now - 10).unwrap();
    assert!(fl.final_pct.is_some());
    // Status / report / statusline render.
    let st = cld_core::report::status_lines(&core, &cyc.input, d, now);
    assert_eq!(st.len(), 3);
    assert!(st[0].contains("45,2\u{a0}%"), "{st:?}");
    let rep = cld_core::report::report(&core, &cyc.input, d, now, true);
    assert!(rep.lines().count() <= 25);
    let sl = cld_core::report::statusline(&cyc.input, d, &core.tz, now);
    assert!(sl.starts_with("sem 45,2\u{a0}%") && sl.contains("Fable 80\u{a0}%"), "{sl}");
    // Doctor.
    let doc = cld_core::cli::doctor(&core.paths).unwrap();
    assert!(doc.checks.iter().any(|c| c.id == "database" && c.ok));
    // Config edit.
    let c = cld_core::config::set_key(&core.paths, "notify.burst_pts", "6").unwrap();
    assert_eq!(c.notify.burst_pts, 6.0);
    assert!(cld_core::config::set_key(&core.paths, "nope", "1").is_err());
    assert!(cld_core::config::set_key(&core.paths, "notify.nope", "1").is_err());
    let c = cld_core::config::set_key(&core.paths, "prices.fable.output", "50").unwrap();
    assert_eq!(c.prices["fable"].output, 50.0);
    assert_eq!(c.prices["fable"].input, 8.0, "other prices of the family keep their defaults");
    let _ = Config::default();
    let _ = db::kv_get(&core.conn, "x");
}

/// The plan the user switches to is logged once, with its time; the first one seen is no change.
#[test]
fn a_new_plan_is_logged_once() {
    let (mut core, _) = setup("plan_change");
    let n = |c: &Core| count(c, "SELECT COUNT(*) FROM event WHERE kind = 'plan_change'");
    core.cfg.plan = "max".into();
    pipeline::note_plan(&core, 1000).unwrap();
    assert_eq!(n(&core), 0);
    core.cfg.plan = "ultra".into();
    pipeline::note_plan(&core, 2000).unwrap();
    pipeline::note_plan(&core, 3000).unwrap();
    assert_eq!(n(&core), 1);
}

#[test]
fn switch_log_and_desktop_sessions() {
    let root = tmp("s6_s7");
    let cj = root.join("claude.json");
    std::fs::write(
        &cj,
        r#"{"oauthAccount": {"organizationUuid": "org-uuid-1", "emailAddress": "Someone@Example.invalid", "organizationRateLimitTier": "default_claude_max_20x"}}"#,
    )
    .unwrap();
    let acct = sources::read_account(&cj);
    let conn = db::open_memory().unwrap();
    sources::store_account(&conn, &acct).unwrap();

    // S7: only the current account's polls are kept; other lines and accounts are ignored.
    let sw = root.join("switch");
    std::fs::create_dir_all(sw.join("logs")).unwrap();
    std::fs::write(
        sw.join("logs/switch.log"),
        concat!(
            "2026-07-04T10:00:00Z [INFO] usage: ok {\"email\":\"someone@example.invalid\",\"five_hour\":12,\"seven_day\":30}\n",
            "2026-07-04T10:15:00Z [INFO] usage: ok {\"email\":\"other@example.invalid\",\"five_hour\":50,\"seven_day\":90}\n",
            "2026-07-04T10:30:00Z [WARN] usage: rate-limited (429)\n",
            "2026-07-04T10:45:00Z [INFO] usage: ok {\"email\":\"someone@example.invalid\",\"seven_day\":31}\n",
            "garbage line\n",
        ),
    )
    .unwrap();
    std::fs::write(sw.join("tokens.json"), "{\"never\": \"read\"}").unwrap();
    assert_eq!(sources::import_switch_log(&conn, &sw, &acct).unwrap(), (2, 3));
    // Idempotent.
    assert_eq!(sources::import_switch_log(&conn, &sw, &acct).unwrap(), (2, 0));
    let (n, max): (i64, f64) = conn
        .query_row("SELECT count(*), max(pct) FROM quota_sample WHERE source = 'import:switch' AND meter = 'weekly_all'", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((n, max), (2, 31.0));

    // S6: titles, model and effort joined on cliSessionId; waiting-input copies skipped.
    let desk = root.join("desktop");
    let d = desk.join("claude-code-sessions/acc/org");
    std::fs::create_dir_all(d.join("waiting-input")).unwrap();
    std::fs::write(
        d.join("local_1.json"),
        r#"{"cliSessionId": "sess-1", "title": "  Refonte du parseur ", "model": "claude-opus-5-5", "effort": "xhigh", "cwd": "/home/u/Miam/", "branch": "main", "unknown": [1, 2]}"#,
    )
    .unwrap();
    std::fs::write(d.join("waiting-input/local_1.json"), r#"{"cliSessionId": "sess-1", "title": "copy"}"#).unwrap();
    std::fs::write(d.join("local_2.json"), r#"{"title": "no id"}"#).unwrap();
    assert_eq!(sources::import_desktop_sessions(&conn, &desk, true).unwrap(), 1);
    let (title, label, ep, effort): (String, String, String, String) = conn
        .query_row("SELECT title, project_label, entrypoint, effort FROM session WHERE id = 'sess-1'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap();
    assert_eq!((title.as_str(), label.as_str(), ep.as_str(), effort.as_str()), ("Refonte du parseur", "Miam", "claude-desktop", "xhigh"));
    // Unchanged files are not re-read without force.
    assert_eq!(sources::import_desktop_sessions(&conn, &desk, false).unwrap(), 0);
}

#[test]
fn only_desktop_entrypoint_is_counted() {
    let (core, projects) = setup("scope");
    let now = cld_core::util::now();
    let iso = |t: i64| jiff::Timestamp::from_second(t).unwrap().to_string();
    let mut lines = asst("d1", 5, &iso(now - 600), "sd");
    std::fs::write(projects.join("-home-u-Miam/sd.jsonl"), &lines).unwrap();
    lines = asst("c1", 5, &iso(now - 500), "sc").replace("claude-desktop", "cli");
    lines += r#"{"type":"custom-title","sessionId":"sc","customTitle":"CLI only"}"#;
    lines += "\n";
    std::fs::write(projects.join("-home-u-Miam/sc.jsonl"), lines).unwrap();
    let rep = pipeline::ingest(&core, &IngestPlan::full(), &mut |_, _| {});
    assert!(rep.errors.is_empty(), "{:?}", rep.errors);
    assert_eq!(count(&core, "SELECT count(*) FROM usage_event WHERE entrypoint = 'claude-desktop'"), 1);
    assert_eq!(count(&core, "SELECT count(*) FROM usage_event WHERE entrypoint <> 'claude-desktop'"), 0);
    assert_eq!(count(&core, "SELECT count(*) FROM session WHERE id = 'sc'"), 0, "no CLI session, not even from its title");
    // the organisation is the Desktop one
    assert_eq!(core.org().unwrap(), cld_core::util::short_hash("org-uuid-1"));
    // pushes: only the Desktop surface is stored
    let scope = core.cfg.scope_entrypoints.clone();
    let mk = |ep: &str| -> sources::Push {
        serde_json::from_str(&format!(
            r#"{{"v":1,"source":"mod","ts":{now},"entrypoint":"{ep}","rate_limits":[{{"kind":"seven_day","percent_used":45.2}}]}}"#
        ))
        .unwrap()
    };
    assert_eq!(sources::ingest_push(&core.conn, &mk("cli"), now, &scope).unwrap(), 0);
    assert_eq!(sources::ingest_push(&core.conn, &mk("claude-desktop"), now, &scope).unwrap(), 1);
}
