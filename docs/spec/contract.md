# Core specification (`crates/cld-core`, binary `cld`)

Read `docs/SPEC.md` first, then `docs/research/02-claude-local-data.md` (transcript schema, dedupe,
ingestion strategy), `03-quota-sources.md` (file formats of the quota sources; ignore its
recommendation R2: calling the usage endpoint is forbidden by `docs/SPEC.md`) and
`07-history-mining.md` (legacy series). The engine's input and output types are in
`crates/cld-engine/src/types.rs`.

## 1. Sources

All readers are tolerant (unknown keys ignored, missing files fine) and idempotent.

| # | Source | Gives | Notes |
|---|---|---|---|
| S1 | `cld ingest-usage` (JSON on stdin, pushed by the Claude mod) | live meters with one decimal and `resets_at` | section 2 |
| S2 | `~/.config/Claude/plan-usage-history.json` | weekly all-models %, integer, about every 15 min, 30-day rolling file | import everything at first run, then watch the directory (the writer renames atomically). `u.sd` → `weekly_all`, `u.fh` → `session_5h`, `u.so` → `weekly_scoped:opus`, `u.sn` → `weekly_scoped:sonnet`, other keys → `weekly_other:<key>`. Source `desktop_history`. |
| S3 | `~/.claude.json` key `cachedUsageUtilization` | full usage body cached by the CLI, including the Fable-scoped meter; refreshed only when the user opens `/usage` | sample time = `fetchedAtMs`. Parse `utilization.limits[]` (`kind` `weekly_all` / `weekly_scoped` with `scope.model.display_name`, `percent`, `resets_at`), `weekly_scoped_shares[]`, `seven_day`, `five_hour`, `extra_usage.is_enabled`. Source `cli_cache`. Read this key and `oauthAccount` only. |
| S4 | `~/.claude/token-optimizer/rate-limits.json` | last statusline `rate_limits` snapshot (terminal sessions) | source `statusline`; optional file. |
| S5 | `~/.claude/projects/**/*.jsonl` | token usage per request, effort, model, session, limit-hit records | section 3 |
| S6 | `~/.config/Claude/claude-code-sessions/**/local_*.json` | session titles, model, effort for desktop sessions | join on `cliSessionId`; titles only, no prompt text. |
| S7 | `~/.claude-switch/logs/switch.log` | sparse legacy weekly series back to July | one-off `cld import claude-switch`: keep only the lines of the current account (compare the email with `~/.claude.json` `oauthAccount.emailAddress` in memory; never store or log an email). Source `import:switch`. Do not open any other file of that directory. |

Meter keys: `weekly_all`, `weekly_scoped:<family>` (family lower-cased: `fable`, `opus`, ...),
`session_5h`, `spend`. Labels: "Hebdo · tous modèles", "Hebdo · Fable", "Session 5 h".
A scoped meter that has never been observed is still passed to the engine when its family has
usage in the current window, with `parent = "weekly_all"` and `allowance_share` (0.5 unless a
source says otherwise): the engine then estimates it from tokens.

Account: the current organisation id comes from `~/.claude.json` `oauthAccount.organizationUuid`
(stored as a 12-hex-digit hash). Samples carry that hash; pushes without one get the current one.
The engine only receives the samples of the current organisation. Plan: tier
`default_claude_max_20x` → `ultra`, `default_claude_max_5x` → `max`, `pro` → `pro`; overridable in
the configuration. Never trust `~/.claude/.claude.json` (stale profile).

## 2. `cld ingest-usage`

Reads one JSON object on stdin, writes straight to SQLite (works without the daemon), finishes in
under 30 ms, always exits 0 (errors go to the log), prints nothing.

```json
{
  "v": 1,
  "source": "mod",
  "ts": 1794515000,
  "session_id": "…",
  "entrypoint": "claude-desktop",
  "model": "claude-fable-5-2",
  "rate_limits": [ { "kind": "seven_day", "percent_used": 32.4, "resets_at": "2026-11-19T20:00:00Z" } ],
  "windows": [ { "label": "Weekly · Fable", "percent_used": 61, "resets_at": "2026-11-19T20:00:00.813Z" } ],
  "extra_usage_enabled": false,
  "idle": true,
  "windows_probe": "ok",
  "windows_error": "…"
}
```

`rate_limits[].kind`: `seven_day` → `weekly_all`, `five_hour` → `session_5h`, `spend_limit` →
`spend`. `windows[]` is optional (labelled windows from the host): "Weekly · all models" →
`weekly_all`, "Weekly · <Model>" → `weekly_scoped:<model>`. `resets_at` accepts ISO 8601 or epoch
seconds and is rounded to the minute. `ts` defaults to now. A sample identical to the previous one
of the same meter and source within 60 s is dropped.

`entrypoint`: only the surfaces of `scope_entrypoints` (Claude Desktop by default) are stored, as
the terminal CLI may be signed in to another account. A session started from another session's
shell (`CLAUDE_CODE_CHILD_SESSION` set) runs on the CLI's sign-in but inherits its parent's
`CLAUDE_CODE_ENTRYPOINT`: the mod sends `cli` for it.

`idle` (optional): true when no response of the pushing session has just arrived (a timer tick,
the session start). `rate_limits` then come from the session's cache and may be hours old: they
are stored under the source `<source>_idle` (`mod_idle`), which the engine lets confirm the meter
but never move it. The labelled `windows` are read live from the host and keep the plain source.
`windows_probe` (`ok` | `empty` | `error` | `waiting`) and `windows_error` (a short reason) say
why the labelled windows are or are not there; the last one is kept in `kv`
(`src.push.<source>.windows`) and reported by `cld doctor` for every scoped meter that went quiet.

## 3. Transcript ingestion

- Discover `~/.claude/projects/*/<session>.jsonl`, `<session>/subagents/agent-*.jsonl` and
  `<session>/subagents/workflows/wf_*/agent-*.jsonl`. The root session of a subagent file is the
  `<session>` directory it sits in.
- Incremental: per file keep device, inode, size, byte offset and mtime; only parse appended
  bytes; a file that shrank or changed inode is re-read from the start (dedupe makes it safe).
  Only complete lines (ending with a newline) are consumed. Lines can be several megabytes.
- Fast path: skip lines that do not contain `"usage"`, a limit marker, a title marker or a turn
  marker (`"permissionMode"`, `<command-name>`; `memchr`), then parse.
- Usage event = assistant record with `message.usage`. Dedupe globally on
  `message.id + ":" + requestId`; when a duplicate arrives keep the larger `output_tokens`
  (update the row). Skip `<synthetic>` models and zero-usage records.
- Fields: timestamp, `sessionId`, `cwd`, `gitBranch`, `version`, `entrypoint`, `isSidechain`,
  `agentId`, `message.model`, effort = `perTurnEffort` else `effort`, `usage.speed`,
  `usage.service_tier`, token classes (`input_tokens`, `output_tokens`,
  `cache_creation.ephemeral_5m_input_tokens`, `ephemeral_1h_input_tokens`, falling back to
  `cache_creation_input_tokens` as 5m, `cache_read_input_tokens`), `server_tool_use` counts.
- `extra`: a compact JSON object of per-request metadata, keys omitted when absent:
  `thinking_tokens` (`usage.output_tokens_details.thinking_tokens`), `stop_reason`, `tools`
  (name → number of `tool_use` blocks of the message; only the names are read, the content of
  text, thinking and tool inputs is skipped by the deserialiser), `requested_model`
  (`requestedModel`), `advisor_model` (`advisorModel`), `context_tokens` (input + cache read +
  cache write), `iterations` (length of `usage.iterations`), `inference_geo`,
  `permission_mode` (`permissionMode`, when the record has it). Tool counts are summed over the
  records of one message (one content block per record, counted once per record `uuid`); when a
  row already has an `extra`, the new one is merged into it (scalars from the newer read, tool
  counts by maximum), so a full re-read never double counts. A message whose blocks were split
  between two incremental passes may undercount a tool called in both parts.
- Family: model id containing `fable` or `mythos` → `fable`; `opus`; `sonnet`; `haiku`; else `other`.
- Cost: `cost_usd` from the price table of the configuration (USD per million tokens, defaults:
  fable 8 / 40 / 10 / 16 / 0.20, opus 4 / 20 / 5 / 8 / 0.20, sonnet 2 / 10 / 2.5 / 4 / 0.10,
  haiku 0.10 / 0.50 / 0.125 / 0.20 / 0.01 for input / output / cache write 5 min / cache write 1 h /
  cache read; `other` uses sonnet). `cld recost` recomputes after a price change.
- Limit-hit records (`quotaLimits`, `apiErrorParams.rate_limit_info`): store an `event` of kind
  `limit_hit` and a sample of 100 for the matching meter at that time (source `transcript`) with
  its `resetsAt` (epoch seconds).
- First run on this machine: about 1.8 GB and 55 000 unique requests; it must finish in well under
  a minute and show progress in `cld doctor` / the dashboard `collector` block.
- Watch the projects tree with `notify` (debounced 2 s) and rescan everything every 10 minutes.

Mode of a root session in an hour = family and effort of its own (non-sidechain) requests,
dominant by cost; subagent cost rolls up into the root session's mode. Active minute = a minute
with at least one request from the session tree.

### 3.1 Human activity and autonomous work

Who started a turn is read from the `user` records of the main session files (never from
subagent files, never from sidechain records). The marker of a turn start is the key
`permissionMode` on a `user` record (it comes with `promptSource`): Claude Code writes it on the
record that submits a turn and on nothing else of type `user` (tool results, command output,
injected reminders and compaction summaries do not have it; `permission-mode` records do, and
are filtered on their type). One row of `prompt_event` per turn start, deduplicated on the
record `uuid` (a resumed session copies its history into a new file with the same uuids):

| `kind` | Rule, first match |
|---|---|
| the origin kind (`task-notification`, `peer`, `auto-continuation`, `plugin`…) | `origin.kind` present and not `human` |
| `task-notification` | the text starts with `<task-notification>` (versions without `origin`) |
| `system` | `isMeta`, or `promptSource = "system"`, or the text starts with `<observed_from_primary_session>` or `<ci-monitor-event>` |
| `sdk` | `entrypoint` starts with `sdk-` (headless SDK runs) |
| `prompt` | everything else: a prompt typed (or pasted, queued, accepted from a suggestion) by the user |

A `user` record without `permissionMode` whose text starts with `<command-name>` (not meta,
origin absent or `human`) is a local slash command: `kind = "command"`, `source` = the command
name (not its arguments). Stored per row: `ts`, `session` (the record's own `sessionId`), `kind`,
`source` (`promptSource`: `typed`, `sdk`, `queued`, `suggestion_accepted`, `system`; or the
command name), `entrypoint`, `permission_mode`, `chars` (length of the text) and `images` (number
of image blocks). The text itself never leaves the parser: the deserialiser only counts its
characters and reads the name of a leading `<tag>`.

Reliability, measured on this machine (1198 files, 2026-06-04 to 2026-11-13): 3262 turn starts,
of which 1957 prompts, 482 slash commands, 480 task notifications, 222 system turns (218 of
them `<observed_from_primary_session>` turns of headless sessions), 74 other headless SDK
prompts, 44 peer messages, 3 auto-continuations. About 71 % of the prompts are marked `origin.kind = "human"` by Claude Code
itself; the others come from versions that did not write `origin` yet (June and July) and are
recognised by `promptSource` (`typed`, or `sdk` on an interactive entrypoint). Known limits: a
prompt typed in a tool that drives Claude through an `sdk-*` entrypoint counts as autonomous;
approving a permission or answering a question is a tool result, not a prompt, so a user who
only approves is not seen; a turn injected through an interactive entrypoint by a tool that
writes neither `origin` nor a known tag would count as a prompt (none found in the data).

`activity_minute` holds, per root session and minute: `requests` (API requests of the session
tree), `user_prompts` (rows of kind `prompt`), `tool_calls` (sum of the `tools` counts of the
requests) and `agents` (distinct subagents with a request in the minute). It is derived, like
the counters of `session` (`prompts`, `requests`, `subagents`, `peak_context` = largest
`context_tokens` of a request): the ingestion lowers the mark `activity_dirty_from` (kv) to the
earliest request or prompt it saw, in the transaction that stores them, and at the end of each
pass `activity::refresh` deletes and rebuilds every minute from that mark on from `usage_event`
and `prompt_event`, updates the counters of the sessions concerned and clears the mark, in one
transaction. Re-reading a file, a copied history or an interrupted import therefore never
counts anything twice, and a crash leaves the mark for the next pass.

Led by the user: an active minute of a root session (at least one request) in the minute of a
prompt of that session or within the 300 seconds after one. The other active minutes are
autonomous. Per hour, day or breakdown row the figures count distinct minutes: a minute led in
any session is human, a minute with requests led by none is autonomous.
`HourUsage.human_minutes` is the number of led minutes of the hour (the same on every family
row of the hour). Counting only the minutes that contain a prompt would call almost everything
autonomous: on 2026-11-12 that is 36 minutes out of 380 active ones, and 12 % of the active
minutes over the whole history; with the five minutes after each prompt it is 123 minutes that
day and 39 % overall. The plain count stays available in `activity_minute.user_prompts`.

## 4. Database

SQLite, WAL, `synchronous = NORMAL`, `busy_timeout = 5000`, `foreign_keys = ON`, migrations by
`PRAGMA user_version`. Tables (add indexes as needed):

```sql
quota_sample(meter TEXT, ts INTEGER, source TEXT, pct REAL, resets_at INTEGER, org TEXT,
             PRIMARY KEY(meter, ts, source)) WITHOUT ROWID;
session(id TEXT PRIMARY KEY, project TEXT, project_label TEXT, entrypoint TEXT, title TEXT,
        git_branch TEXT, cc_version TEXT, first_ts INTEGER, last_ts INTEGER,
        prompts INTEGER, requests INTEGER, subagents INTEGER, peak_context INTEGER);   -- counters: 3.1 (schema v3)
prompt_event(uuid TEXT PRIMARY KEY, ts INTEGER, session TEXT, kind TEXT, source TEXT,
             entrypoint TEXT, permission_mode TEXT, chars INTEGER, images INTEGER) WITHOUT ROWID;   -- 3.1 (schema v3)
activity_minute(session TEXT, minute_ts INTEGER, requests INTEGER, user_prompts INTEGER,
                tool_calls INTEGER, agents INTEGER, PRIMARY KEY(session, minute_ts)) WITHOUT ROWID;   -- derived, 3.1 (schema v3)
usage_event(id INTEGER PRIMARY KEY, dedupe TEXT UNIQUE, ts INTEGER, session TEXT, agent TEXT,
            model TEXT, family TEXT, effort TEXT, speed TEXT, service_tier TEXT,
            input INTEGER, output INTEGER, cache_write_5m INTEGER, cache_write_1h INTEGER,
            cache_read INTEGER, web_search INTEGER, web_fetch INTEGER, cost_usd REAL, file INTEGER,
            sidechain INTEGER, entrypoint TEXT, extra TEXT);   -- extra: section 3 (schema v2)
ingest_file(id INTEGER PRIMARY KEY, path TEXT UNIQUE, dev INTEGER, inode INTEGER, size INTEGER,
            offset INTEGER, mtime_ns INTEGER, root_session TEXT, last_scan INTEGER);
forecast_log(meter TEXT, ts INTEGER, window_end INTEGER, used REAL, p10 REAL, p50 REAL, p90 REAL,
             p_hit REAL, method TEXT, PRIMARY KEY(meter, ts)) WITHOUT ROWID;   -- one row / 15 min
source_snapshot(hash TEXT PRIMARY KEY, ts INTEGER, source TEXT, payload TEXT) WITHOUT ROWID;
             -- each distinct raw quota payload, first time seen (schema v2)
event(id INTEGER PRIMARY KEY, ts INTEGER, kind TEXT, data TEXT);   -- reset, limit_hit, notification, error
calendar(id INTEGER PRIMARY KEY, start_ts INTEGER, end_ts INTEGER, regime TEXT, label TEXT,
         day TEXT);   -- day: local date "YYYY-MM-DD" of a day mode (unique), NULL for a period (schema v3)
kv(key TEXT PRIMARY KEY, value TEXT) WITHOUT ROWID;   -- tuned hyper-parameters, cursors, last rates
```

Schema v2 adds `usage_event.extra` and `source_snapshot`, and resets every `ingest_file` cursor
once so that the next scan re-reads every transcript and fills `extra` for the existing rows
(rows are upserted, never deleted). On this machine (1187 files, 2.0 GB, 59 000 requests) the
initial import took 3 to 4.5 s with `extra` against 5 to 8.6 s without (noise of a loaded
machine: no measurable slowdown); the database grew from 21.2 MB to 30.6 MB (`extra`: 143 bytes
per row on average).

Schema v3 adds `prompt_event`, `activity_minute`, the four counters of `session`, `calendar.day`
and the partial index `usage_event(session, agent)` behind the subagent counts, resets every
`ingest_file` cursor once more (the prompts of the existing transcripts are read on the next
scan) and marks the derived rows stale from the beginning. Measured on this machine (1198 files,
2.06 GB, 59 991 requests, load average about 10): a first import into an empty database took
7.8 s, the upgrade of a v2 database with its full re-read 4.6 s, a pass with nothing new 0.04 s;
both ways give the same 16 256 rows of `activity_minute` (0.9 MB plus 0.9 MB of index), the same
3262 rows of `prompt_event` (0.45 MB) and the same session counters; the database is 34.8 MB.

`source_snapshot` keeps, deduplicated on a hash of source and payload, the raw body of the
quota sources so that a future version can re-parse what is not understood today: the
`cachedUsageUtilization.utilization` object of the CLI cache (source `cli_cache`, including the
usage breakdown by surface; never the account id nor anything from a credentials file) and the
quota part of each mod push (source `push:<source>`: `rate_limits`, labelled `windows`,
`extra_usage_enabled`; no session id).

Hourly aggregates for the engine (`hours`, `mode_hours`) are computed in SQL per cycle and cached
in memory by the daemon; only the last few hours need recomputing.

## 5. Daemon cycle (`cld daemon`)

Single process, a few threads, no async runtime. Every 60 s (and immediately after an ingest or a
watched-file change, debounced):

1. Ingest new transcript bytes and source files.
2. Build `EngineInput` (26 windows of history, current organisation), call `cld_engine::compute`
   inside `catch_unwind`, wrap it into the dashboard (section 6).
3. Write `dashboard.json` atomically (temp file + rename) in the state directory.
4. Append `forecast_log` (every 15 min), run `tune()` when a window completes or once a day.
   A limit reset the engine saw on a meter (`engine.meters[].resets`) is recorded once as an
   `event` of kind `limit_reset` and spends the matching declared grant (`reset_grant.used_at`):
   the weekly one for a fall back to zero of the all-models meter, the family's one for a scoped
   reset; a `plan_change` spends none. The plan is remembered (`account.plan_seen`) and a different
   one is logged as an `event` of kind `plan_change`; the cycle then computes again so that the dashboard no longer proposes it.
5. Evaluate notifications (section 8).

`cld api …` and `cld report` work without the daemon: they open the database, run the same
pipeline once and print. When idle the daemon sleeps; it must not wake more than once a minute.
systemd notifies readiness with `Type=simple`; SIGTERM stops it cleanly.

## 6. Dashboard JSON (`cld api dashboard`, also `dashboard.json`)

```json
{
  "schema": 1,
  "generated_at": 1794515000,
  "app_version": "0.1.0",
  "tz": "Europe/Paris",
  "account": { "plan_id": "ultra", "plan_label": "Ultra", "price_eur": 200.0,
               "extra_usage_enabled": false, "org": "a1b2c3d4e5f6" },
  "collector": { "daemon_running": true, "last_cycle_ts": 0, "last_quota_ts": 0,
                 "quota_sources": [ { "source": "mod", "last_ts": 0, "meters": ["weekly_all"] } ],
                 "events_total": 0, "sessions_total": 0, "first_event_ts": 0, "last_event_ts": 0,
                 "db_bytes": 0, "initial_import": { "done": true, "files_done": 0, "files_total": 0 },
                 "problems": [ { "id": "no_live_source", "title": "…", "detail": "…" } ] },
  "engine": { "…": "EngineOutput, verbatim" },
  "today": { "date": "2026-11-12", "pts": 0.0, "cost_usd": 0.0, "session_hours": 0.0,
             "requests": 0, "output_tokens": 0, "human_hours": 0.0, "autonomous_hours": 0.0,
             "top_projects": [ { "project": "Miam", "pts": 0.0, "cost_usd": 0.0, "share": 0.0 } ] },
  "live": { "window_minutes": 10, "local_pts_per_h": 0.0, "meter_pts_per_h": 0.0,
            "non_local_pts_per_h": 0.0,
            "sessions": [ { "session": "…", "title": "…", "project": "Miam", "entrypoint": "claude-desktop",
                            "mode": "fable:max", "agents": 4, "pts_per_h": 0.0, "cost_usd_10m": 0.0,
                            "requests_10m": 0, "last_ts": 0 } ] },
  "alerts": [ { "id": "…", "ts": 0, "tone": "danger", "title": "…", "body": "…" } ]
}
```

`live.sessions[].pts_per_h` uses the latest fitted rates (kept in `kv`). `today` follows the
user's day rollover (`day_start_hour`). `today.human_hours` and `today.autonomous_hours` split the
day's distinct active minutes between those led by the user and the others (3.1); their sum is
at most `session_hours`, which adds up the sessions that run in parallel.

## 7. Other API methods and CLI

Text output (`cld status`, `cld report`, `cld statusline`, the session-start hook) uses the
French number format of the app through one helper (`util::fmt_num` / `util::fmt_pct`): decimal
comma and a no-break space before `%`, e.g. "45,6 %". The engine's own day-by-day plan
(`meters[].days`, `pace.max_pts_per_day`, `pace.days_remaining`, `pace.runway_days_*`) is part of
`engine` in the dashboard, see `docs/spec/engine.md` section 7.

Every `cld api <method>` prints one JSON document on stdout and exits 0; errors are
`{"error": {"code": "…", "message": "…"}}` with exit code 1. Time arguments are unix seconds.

| Method | Arguments | Returns |
|---|---|---|
| `dashboard` | | section 6 |
| `breakdown` | `--from --to --by model\|family\|effort\|mode\|project\|session\|entrypoint\|day\|hour\|weekday_hour [--limit N]` | `{from, to, by, total: {…}, rows: [{key, label, pts, cost_usd, input, output, cache_write, cache_read, requests, session_hours, human_hours, autonomous_hours, share}]}`; `human_hours` and `autonomous_hours` count the distinct minutes of the row's own requests that were led by the user, or by nobody (3.1) |
| `timeline` | `--from --to --bucket hour\|day` | `{bucket, points: [{ts, pts, non_local_pts, by_family: {fable: 0.0, …}, cost_usd, requests}]}` |
| `sessions` | `--from --to [--sort pts\|cost\|start] [--limit N]` | `{rows: [{session, title, project, entrypoint, mode, start, end, session_hours, agents, requests, pts, cost_usd, output}]}` |
| `heatmap` | `--weeks N` | `{weeks, cells: [[7 x 24 mean pts per local weekday and hour]], max}` |
| `tokens` | `--from --to` | totals per token class and family, cache hit ratio, average output per request |
| `forecast-log` | `--meter KEY --window-end TS` | the logged forecasts of a window with the final value, to chart how the forecast evolved |
| `doctor` | | `{checks: [{id, ok, title, detail, fix}]}`: sources seen, freshness, daemon, database, mod installed |
| `config-get` / `config-set KEY VALUE` | | the configuration as JSON |
| `calendar-list` / `calendar-add --from --to --regime busy\|free\|away\|intense [--label]` / `calendar-remove ID` | | the periods (spans of any length); day modes are not listed here |
| `day-set` | `--date YYYY-MM-DD --mode normal\|intense\|away` | `{"ok": true}`. Sets the mode of the local day that starts on that date at `day_start_hour`, replacing the one it had (`normal` removes it), then asks the daemon for a cycle; without a daemon the next `dashboard` call computes with it |
| `day-list` | | `{rows: [{date, mode}]}`: the days of the current and the next window of the weekly meter that are `intense` or `away`, ascending |
| `reset-list` | | `{rows: [{id, kind, label, expires_at, created_at, used_at, state}]}`: the limit resets the user declared ("Reset for free" in Claude's usage settings; no surface of Claude exposes them). `kind` = `weekly` \| `scoped:<family>`, `state` = `available` \| `used` \| `expired`; the usable ones first, then those used or expired in the last 30 days |
| `reset-add` | `--kind weekly\|<family> [--expires TS\|YYYY-MM-DD\|"YYYY-MM-DD HH:MM"] [--count N]` | declares N resets of one kind; a date alone means the end of that local day. Answers like `reset-list` |
| `reset-plan ID` | `--date YYYY-MM-DD` \| `--clear` (`--date none` clears too) | plans the reset on the local day that starts on that date at `day_start_hour` (stored as `reset_grant.planned_day`, given to the engine as `ResetGrant.planned_at`), like a day mode: the plan of the week, the budgets and the advice then count it. A day already over is refused. Answer like `reset-list` (`planned_day` on each usable row) |
| `reset-remove ID` / `reset-use ID [--undo]` | | removes a declared reset / marks it used now (or usable again). The daemon marks one used by itself when the meter shows it (section 5). Answer like `reset-list` |

`pts` in these methods = local cost times the latest fitted rate of the primary meter (so it is an
estimate and excludes non-local usage; say so in the label fields).

Day modes are rows of `calendar` with `day` set, one per local date. The engine receives them as
calendar spans whose bounds are recomputed from the date at each cycle (a change of time zone or
of `day_start_hour` moves them) next to the periods; the day plan (`engine.meters[].days[].mode`,
`planned_pts`, `budget_pts`), the pace (`today_planned_pts`), the forecast and the advice follow
(`docs/spec/engine.md`, 6.10 and 7.2).

Other commands: `cld status` (three human lines), `cld report [--format md|text]` (what `/quota`
shows: meters, forecast, advice, today's spending against the plan, the days marked "à fond" or
"absent", recommended mode, top live sessions, the hours of the day led by the user and the
autonomous ones; under 25 lines),
`cld statusline` (one line, e.g. `sem 34 % → 91 % · Fable 61 % · reset 6 j 23 h`),
`cld hook session-start` (section 9), `cld refresh`, `cld import <source>`, `cld recost`,
`cld backtest` (accuracy table on real data), `cld debug engine-input` (dump for the engine's
examples), `cld export --format csv|json --out DIR`, `cld open-app` (starts the GUI detached).

Configuration (`config.toml`, every key optional): `tz`, `safety_margin_pts`, `day_start_hour`,
`busy_hours`, `plan`, `[plans.*]` (label, price_eur, capacity; defaults pro 20 / 1, max 100 / 5,
ultra 200 / 10), `[prices.*]`, `usd_to_eur`, `default_pts_per_usd` (0.1), `intense_factor` (2.0: weight
of a day marked "à fond"), `away_factor` (0.05: weight of a day marked "absent"), `inform_claude` (true),
`[notify]` thresholds and switches, `claude_dir`, `claude_desktop_dir`.

## 8. Notifications

Sent with `notify-send` (application name "Cadence", icon `cld-help`), falling back to
`busctl --user call org.freedesktop.Notifications …`; each one is recorded in `event` and listed
in `alerts` for 24 h. Rules, each with its own switch and at most once per window unless stated:

- a meter crosses 80, 90, 95, 100;
- the forecast of a meter says `will_block` (engine spec 6.4: more than one chance in two of
  reaching 100 % more than 2 hours before the reset) ("100 % probablement atteint {jour} vers
  {heure}"); the crossings above are plain information (tone `info`) when it says `full` or `room`;
- burn alert: more than `notify.burst_pts` (default 4) points of the primary meter in 10 minutes,
  naming the top live session; cooldown 30 minutes;
- reset in 24 h, 6 h and 2 h while `waste_pts_p50 >= 5` ("{100 - used} points à utiliser avant … :
  à ton rythme, {waste} seraient perdus"); with
  the same switch, a held limit reset whose `action` is `now`, or `soon` with less than 24 h left,
  or `planned` on the day that has come;
- a reset happened: the weekly slot (the engine's `last_reset_ts` is less than an hour old and a
  reading followed), or a limit reset used by hand (the last entry of `engine.meters[].resets`,
  less than 6 hours old). Both come from the engine's timeline, never from two raw samples: a
  late reading of an idle session is not a reset. A limit reset inside a window starts a new run
  of threshold notifications.

Never notify during the initial import, and never for samples older than 10 minutes.

## 9. `cld hook session-start`

Classic Claude Code hook: reads the hook JSON on stdin, prints
`{"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": "…"}}` with one or
two short lines taken from `dashboard.json`: both meters, the projection, the recommended mode and
a caution when a fleet of agents would endanger a meter. On the last day, with at least 5 points
left and no risk of a block, it says instead that these points are lost at the reset. Prints nothing when `inform_claude` is
false, when the dashboard is older than 30 minutes, or on any error. Under 20 ms.

## 10. Tests and acceptance

- Unit tests for every parser with small fixtures written by hand (no real user data in the
  repository), the dedupe rule (larger output wins), incremental reading (appended bytes,
  truncated file, partial last line), the hour and mode aggregation, the meter mapping, the
  classification of turn starts (and that no text is kept), the derived activity rows (a full
  re-read and a copied history change nothing), the migrations from schema 1 and 2.
- `tests/fixtures.rs`: every `fixtures/*.json` of the project deserialises into the dashboard
  type and serialises back with the same set of keys.
- A real-data run in a scratch data directory: import the machine's transcripts and history file
  read-only, print row counts, timing, `cld status`, `cld report`, `cld backtest`; compare the
  deduplicated token totals with section "Weekly aggregates" of research report 02 (within 1 %).
- `cld daemon` in the scratch directory for two cycles: `dashboard.json` valid, RSS under 25 MB
  once the import is done, no CPU use while idle.
