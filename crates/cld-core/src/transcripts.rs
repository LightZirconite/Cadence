//! S5: incremental ingestion of `~/.claude/projects/**/*.jsonl` (contract section 3).
//!
//! Only projected fields are stored: counts, timings, model, effort, session and project path.
//! No prompt, answer or tool payload ever leaves the parser: of a user prompt only its time, its
//! length, its number of images and where it came from are kept (`prompt_event`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::Result;
use memchr::memmem;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::config::{cost_usd, Config};
use crate::util;

#[derive(Clone, Debug, Default, Serialize)]
pub struct IngestStats {
    pub files_total: u64,
    pub files_read: u64,
    pub files_reset: u64,
    pub bytes_read: u64,
    pub lines: u64,
    pub usage_lines: u64,
    pub events_parsed: u64,
    pub rows_changed: u64,
    pub bad_lines: u64,
    pub limit_hits: u64,
    pub titles: u64,
    /// New rows of `prompt_event` (turn starts and slash commands).
    pub prompts: u64,
    pub min_ts: Option<i64>,
}

impl IngestStats {
    fn touch(&mut self, ts: i64) {
        self.min_ts = Some(self.min_ts.map_or(ts, |m| m.min(ts)));
    }
    pub fn merge(&mut self, o: &IngestStats) {
        self.files_total += o.files_total;
        self.files_read += o.files_read;
        self.files_reset += o.files_reset;
        self.bytes_read += o.bytes_read;
        self.lines += o.lines;
        self.usage_lines += o.usage_lines;
        self.events_parsed += o.events_parsed;
        self.rows_changed += o.rows_changed;
        self.bad_lines += o.bad_lines;
        self.limit_hits += o.limit_hits;
        self.titles += o.titles;
        self.prompts += o.prompts;
        if let Some(t) = o.min_ts {
            self.touch(t);
        }
    }
}

/// A transcript file and the root session it belongs to.
#[derive(Clone, Debug, PartialEq)]
pub struct TFile {
    pub path: PathBuf,
    pub root: String,
    pub subagent: bool,
}

/// Classify a path below `projects` following the three layouts of the contract.
pub fn classify(projects: &Path, path: &Path) -> Option<TFile> {
    let rel = path.strip_prefix(projects).ok()?;
    let parts: Vec<&str> = rel.iter().filter_map(|c| c.to_str()).collect();
    let is_agent = |n: &str| n.starts_with("agent-") && n.ends_with(".jsonl");
    match parts.as_slice() {
        [_proj, file] if file.ends_with(".jsonl") && *file != "journal.jsonl" => Some(TFile {
            path: path.to_path_buf(),
            root: file.trim_end_matches(".jsonl").to_string(),
            subagent: false,
        }),
        [_proj, sess, "subagents", file] if is_agent(file) => {
            Some(TFile { path: path.to_path_buf(), root: sess.to_string(), subagent: true })
        }
        [_proj, sess, "subagents", "workflows", wf, file] if wf.starts_with("wf_") && is_agent(file) => {
            Some(TFile { path: path.to_path_buf(), root: sess.to_string(), subagent: true })
        }
        _ => None,
    }
}

fn read_dir_sorted(p: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = match std::fs::read_dir(p) {
        Ok(rd) => rd.filter_map(|e| e.ok().map(|e| e.path())).collect(),
        Err(_) => Vec::new(),
    };
    v.sort();
    v
}

/// Discover every transcript file (main, subagent, workflow agent).
pub fn discover(projects: &Path) -> Vec<TFile> {
    let mut out = Vec::new();
    for proj in read_dir_sorted(projects) {
        if !proj.is_dir() {
            continue;
        }
        for entry in read_dir_sorted(&proj) {
            if entry.is_file() {
                if let Some(t) = classify(projects, &entry) {
                    out.push(t);
                }
            } else if entry.is_dir() {
                let sub = entry.join("subagents");
                if !sub.is_dir() {
                    continue;
                }
                for f in read_dir_sorted(&sub) {
                    if f.is_file() {
                        if let Some(t) = classify(projects, &f) {
                            out.push(t);
                        }
                    }
                }
                for wf in read_dir_sorted(&sub.join("workflows")) {
                    if wf.is_dir() {
                        for f in read_dir_sorted(&wf) {
                            if let Some(t) = classify(projects, &f) {
                                out.push(t);
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Record projection
// ---------------------------------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(default)]
struct Rec {
    #[serde(rename = "type")]
    ty: Option<String>,
    timestamp: Option<String>,
    uuid: Option<String>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    cwd: Option<String>,
    #[serde(rename = "gitBranch")]
    git_branch: Option<String>,
    version: Option<String>,
    entrypoint: Option<String>,
    #[serde(rename = "isSidechain")]
    is_sidechain: Option<bool>,
    #[serde(rename = "agentId")]
    agent_id: Option<String>,
    #[serde(rename = "requestId")]
    request_id: Option<String>,
    effort: Option<String>,
    #[serde(rename = "perTurnEffort")]
    per_turn_effort: Option<String>,
    message: Option<Msg>,
    #[serde(rename = "quotaLimits")]
    quota_limits: Option<LimitInfo>,
    #[serde(rename = "apiErrorParams")]
    api_error_params: Option<ApiErrorParams>,
    #[serde(rename = "aiTitle")]
    ai_title: Option<String>,
    #[serde(rename = "customTitle")]
    custom_title: Option<String>,
    #[serde(rename = "requestedModel")]
    requested_model: Option<String>,
    #[serde(rename = "advisorModel")]
    advisor_model: Option<String>,
    #[serde(rename = "permissionMode")]
    permission_mode: Option<String>,
    /// How a turn was submitted: "typed", "sdk", "queued", "suggestion_accepted", "system".
    #[serde(rename = "promptSource")]
    prompt_source: Option<String>,
    /// `{kind: "human" | "task-notification" | "peer" | ...}` on turn starts of recent versions.
    origin: Option<serde_json::Value>,
    #[serde(rename = "isMeta")]
    is_meta: Option<serde_json::Value>,
    #[serde(rename = "isCompactSummary")]
    is_compact_summary: Option<serde_json::Value>,
    /// Present on tool results; its (possibly huge) value is skipped.
    #[serde(rename = "toolUseResult")]
    tool_use_result: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Msg {
    id: Option<String>,
    model: Option<String>,
    usage: Option<Usage>,
    stop_reason: Option<String>,
    /// Only counts and names are kept (see [`Content`]); the text, thinking, tool inputs and
    /// tool outputs are skipped by the deserialiser without being stored.
    content: Content,
}

/// What is kept of a message content: no text at all.
#[derive(Default, Debug, PartialEq)]
struct Content {
    /// Names of the `tool_use` blocks.
    tools: Vec<String>,
    /// Characters of text (a string content, or the text blocks of an array).
    chars: u64,
    images: u32,
    tool_results: u32,
    /// Name of the tag the first text starts with (`<task-notification>`, `<command-name>`…):
    /// a machine marker, never prose.
    tag: Option<String>,
    /// For `<command-name>/model</command-name>`: the command name (not its arguments).
    command: Option<String>,
}

/// Length and leading tag of a text; the text itself is dropped.
#[derive(Default)]
struct TextStat {
    chars: u64,
    tag: Option<String>,
    command: Option<String>,
}

fn text_stat(s: &str) -> TextStat {
    let mut out = TextStat { chars: s.chars().count() as u64, ..Default::default() };
    let Some(rest) = s.trim_start().strip_prefix('<') else { return out };
    let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(48).collect();
    let after = &rest[name.len()..];
    if name.is_empty() || !(after.starts_with('>') || after.starts_with(' ')) {
        return out;
    }
    if name == "command-name" {
        let cmd: String = after[1..].chars().take_while(|c| *c != '<').take(64).collect();
        let cmd = cmd.trim();
        if !cmd.is_empty() && after.starts_with('>') {
            out.command = Some(cmd.to_string());
        }
    }
    out.tag = Some(name);
    out
}

/// Visitor that accepts any JSON value and only looks at strings.
struct TextVisitor;

impl<'de> serde::de::Visitor<'de> for TextVisitor {
    type Value = TextStat;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a text")
    }
    fn visit_str<E: serde::de::Error>(self, s: &str) -> std::result::Result<TextStat, E> {
        Ok(text_stat(s))
    }
    fn visit_bool<E: serde::de::Error>(self, _: bool) -> std::result::Result<TextStat, E> {
        Ok(TextStat::default())
    }
    fn visit_i64<E: serde::de::Error>(self, _: i64) -> std::result::Result<TextStat, E> {
        Ok(TextStat::default())
    }
    fn visit_u64<E: serde::de::Error>(self, _: u64) -> std::result::Result<TextStat, E> {
        Ok(TextStat::default())
    }
    fn visit_f64<E: serde::de::Error>(self, _: f64) -> std::result::Result<TextStat, E> {
        Ok(TextStat::default())
    }
    fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<TextStat, E> {
        Ok(TextStat::default())
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut a: A) -> std::result::Result<TextStat, A::Error> {
        while a.next_element::<serde::de::IgnoredAny>()?.is_some() {}
        Ok(TextStat::default())
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut a: A) -> std::result::Result<TextStat, A::Error> {
        while a.next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?.is_some() {}
        Ok(TextStat::default())
    }
}

impl<'de> Deserialize<'de> for TextStat {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        d.deserialize_any(TextVisitor)
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Block {
    #[serde(rename = "type")]
    ty: Option<String>,
    name: Option<String>,
    text: Option<TextStat>,
}

impl<'de> Deserialize<'de> for Content {
    /// A string, an array of blocks, or anything else (counted as empty).
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = Content;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("message content")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut a: A) -> std::result::Result<Content, A::Error> {
                let mut out = Content::default();
                let mut first_text = true;
                while let Some(b) = a.next_element::<Block>()? {
                    match b.ty.as_deref() {
                        Some("tool_use") => {
                            if let Some(n) = b.name.filter(|n| !n.is_empty()) {
                                out.tools.push(n.chars().take(80).collect());
                            }
                        }
                        Some("text") => {
                            if let Some(t) = b.text {
                                out.chars += t.chars;
                                if first_text {
                                    out.tag = t.tag;
                                    out.command = t.command;
                                    first_text = false;
                                }
                            }
                        }
                        Some("image") => out.images += 1,
                        Some("tool_result") => out.tool_results += 1,
                        _ => {}
                    }
                }
                Ok(out)
            }
            fn visit_str<E: serde::de::Error>(self, s: &str) -> std::result::Result<Content, E> {
                let t = text_stat(s);
                Ok(Content { chars: t.chars, tag: t.tag, command: t.command, ..Default::default() })
            }
            fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<Content, E> {
                Ok(Content::default())
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> std::result::Result<Content, E> {
                Ok(Content::default())
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> std::result::Result<Content, E> {
                Ok(Content::default())
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> std::result::Result<Content, E> {
                Ok(Content::default())
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> std::result::Result<Content, E> {
                Ok(Content::default())
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut a: A) -> std::result::Result<Content, A::Error> {
                while a.next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?.is_some() {}
                Ok(Content::default())
            }
        }
        d.deserialize_any(V)
    }
}

/// Per-request metadata stored as compact JSON in `usage_event.extra` (contract section 3).
/// Counts and names only: no prompt, answer or tool input.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Extra {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<String>,
    /// Tool name -> number of calls in this message.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub tools: BTreeMap<String, u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advisor_model: Option<String>,
    /// input + cache read + cache write tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iterations: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inference_geo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
}

impl Extra {
    /// Combine with what is already known for the same request: scalars from `o` when present;
    /// tool counts per name take the larger value, so a full re-read never double counts (a
    /// message whose blocks were split across two incremental passes may undercount a tool
    /// called in both parts).
    pub fn merge_max(&mut self, o: &Extra) {
        macro_rules! take {
            ($f:ident) => {
                if o.$f.is_some() {
                    self.$f = o.$f.clone();
                }
            };
        }
        take!(thinking_tokens);
        take!(stop_reason);
        take!(requested_model);
        take!(advisor_model);
        take!(iterations);
        take!(inference_geo);
        take!(permission_mode);
        self.context_tokens = self.context_tokens.max(o.context_tokens);
        for (k, v) in &o.tools {
            let e = self.tools.entry(k.clone()).or_insert(0);
            *e = (*e).max(*v);
        }
    }

    pub fn to_json(&self) -> Option<String> {
        if *self == Extra::default() {
            None
        } else {
            serde_json::to_string(self).ok()
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Usage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation: Option<CacheCreation>,
    service_tier: Option<String>,
    speed: Option<String>,
    server_tool_use: Option<ServerToolUse>,
    output_tokens_details: Option<OutputDetails>,
    iterations: Option<serde_json::Value>,
    inference_geo: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct OutputDetails {
    thinking_tokens: Option<u64>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CacheCreation {
    ephemeral_5m_input_tokens: Option<u64>,
    ephemeral_1h_input_tokens: Option<u64>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ServerToolUse {
    web_search_requests: Option<u64>,
    web_fetch_requests: Option<u64>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct LimitInfo {
    status: Option<String>,
    #[serde(rename = "resetsAt")]
    resets_at: Option<serde_json::Value>,
    #[serde(rename = "rateLimitType")]
    rate_limit_type: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ApiErrorParams {
    rate_limit_info: Option<LimitInfo>,
}

/// One deduplicated API request.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageEv {
    pub dedupe: String,
    pub ts: i64,
    pub session: String,
    pub agent: Option<String>,
    pub sidechain: bool,
    pub model: String,
    pub family: String,
    pub effort: Option<String>,
    pub speed: Option<String>,
    pub service_tier: Option<String>,
    pub entrypoint: Option<String>,
    pub input: u64,
    pub output: u64,
    pub cw5: u64,
    pub cw1h: u64,
    pub cr: u64,
    pub web_search: u64,
    pub web_fetch: u64,
    pub extra: Extra,
}

/// One turn start read in a main session file: a prompt typed by the user, a local slash
/// command, or a turn started by something else (task notification, peer, headless SDK run).
#[derive(Clone, Debug, PartialEq)]
pub struct PromptEv {
    pub uuid: String,
    pub ts: i64,
    pub session: String,
    /// "prompt" | "command" | "task-notification" | "peer" | "auto-continuation" | "sdk" |
    /// "system" | another origin kind.
    pub kind: String,
    /// `promptSource` of the record; for a command, its name ("/model").
    pub source: Option<String>,
    pub entrypoint: Option<String>,
    pub permission_mode: Option<String>,
    pub chars: u64,
    pub images: u32,
}

#[derive(Clone, Debug, Default)]
struct SessAgg {
    project: Option<String>,
    entrypoint: Option<String>,
    git_branch: Option<String>,
    version: Option<String>,
    first_ts: i64,
    last_ts: i64,
    info_ts: i64,
    info_from_main: bool,
}

#[derive(Clone, Debug)]
struct LimitHit {
    ukey: String,
    ts: i64,
    meter: Option<String>,
    kind: String,
    resets_at: Option<i64>,
    status: String,
    session: String,
}

/// Everything parsed out of one chunk of one file.
#[derive(Default)]
pub struct Parsed {
    events: Vec<UsageEv>,
    index: HashMap<String, usize>,
    sessions: HashMap<String, SessAgg>,
    titles: Vec<(String, String, i64)>,
    limits: Vec<LimitHit>,
    prompts: Vec<PromptEv>,
    /// Record uuids already counted per request (tool counts are summed over the records of
    /// one message, each record carrying one content block).
    seen: HashSet<String>,
    /// Entrypoints kept (empty = all). Records of other entrypoints are skipped.
    scope: Vec<String>,
}

pub fn limit_meter(kind: &str) -> Option<String> {
    match kind {
        "seven_day" => Some("weekly_all".into()),
        "five_hour" => Some("session_5h".into()),
        "seven_day_opus" => Some("weekly_scoped:opus".into()),
        "seven_day_sonnet" => Some("weekly_scoped:sonnet".into()),
        "spend_limit" => Some("spend".into()),
        _ => None,
    }
}

struct Finders {
    usage: memmem::Finder<'static>,
    quota: memmem::Finder<'static>,
    rli: memmem::Finder<'static>,
    ai: memmem::Finder<'static>,
    custom: memmem::Finder<'static>,
    /// Turn starts carry `permissionMode` (so do `permission-mode` records, filtered on type).
    turn: memmem::Finder<'static>,
    command: memmem::Finder<'static>,
}

impl Finders {
    fn new() -> Self {
        Finders {
            usage: memmem::Finder::new(b"\"usage\""),
            quota: memmem::Finder::new(b"\"quotaLimits\""),
            rli: memmem::Finder::new(b"\"rate_limit_info\""),
            ai: memmem::Finder::new(b"\"ai-title\""),
            custom: memmem::Finder::new(b"\"custom-title\""),
            turn: memmem::Finder::new(b"\"permissionMode\""),
            command: memmem::Finder::new(b"<command-name>"),
        }
    }
}

impl Parsed {
    /// Parse one complete line. Returns false when the line was selected but malformed.
    fn line(&mut self, f: &Finders, line: &[u8], tf: &TFile, st: &mut IngestStats) -> bool {
        let has_usage = f.usage.find(line).is_some();
        let small = line.len() < 256 * 1024;
        let has_limit = small && (f.quota.find(line).is_some() || f.rli.find(line).is_some());
        let has_title = !has_usage && small && (f.ai.find(line).is_some() || f.custom.find(line).is_some());
        let has_turn = f.turn.find(line).is_some() || f.command.find(line).is_some();
        if !(has_usage || has_limit || has_title || has_turn) {
            return true;
        }
        if has_usage {
            st.usage_lines += 1;
        }
        let mut rec: Rec = match serde_json::from_slice(line) {
            Ok(r) => r,
            Err(_) => return false,
        };
        let ty = rec.ty.take().unwrap_or_default();
        let ty = ty.as_str();
        if !self.scope.is_empty() {
            if let Some(ep) = rec.entrypoint.as_deref() {
                if !self.scope.iter().any(|s| s == ep) {
                    return true;
                }
            }
        }
        let ts_ms = rec.timestamp.as_deref().and_then(util::parse_iso_ms);
        let session = if tf.subagent {
            tf.root.clone()
        } else {
            rec.session_id.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| tf.root.clone())
        };
        match ty {
            "ai-title" | "custom-title" => {
                let (title, src) = if ty == "custom-title" { (rec.custom_title, 3) } else { (rec.ai_title, 1) };
                if let Some(t) = title.map(|t| t.trim().chars().take(200).collect::<String>()).filter(|t| !t.is_empty()) {
                    let sid = rec.session_id.unwrap_or(session);
                    self.titles.push((sid, t, src));
                }
                return true;
            }
            "user" => {
                self.user_record(rec, tf, session, ts_ms);
                return true;
            }
            "assistant" => {}
            _ => return true,
        }
        let Some(ts_ms) = ts_ms else { return true };
        let ts = ts_ms.div_euclid(1000);
        let sidechain = rec.is_sidechain.unwrap_or(tf.subagent);
        let agent = if sidechain || tf.subagent {
            rec.agent_id.clone().or_else(|| {
                tf.path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.trim_start_matches("agent-").to_string())
            })
        } else {
            None
        };

        // Limit-hit records (synthetic rejections).
        let limit = rec.quota_limits.clone().or_else(|| rec.api_error_params.as_ref().and_then(|a| a.rate_limit_info.clone()));
        if let Some(li) = limit {
            let status = li.status.clone().unwrap_or_else(|| "rejected".into());
            if status == "rejected" {
                let kind = li.rate_limit_type.clone().unwrap_or_else(|| "unknown".into());
                let key_src = rec.uuid.clone().unwrap_or_else(|| format!("{}:{}:{}", session, ts_ms, kind));
                self.limits.push(LimitHit {
                    ukey: format!("lh:{}", util::short_hash(&key_src)),
                    ts,
                    meter: limit_meter(&kind),
                    kind,
                    resets_at: li.resets_at.as_ref().and_then(util::parse_resets_at),
                    status,
                    session: session.clone(),
                });
            }
        }

        let Some(msg) = rec.message else { return true };
        let Some(u) = msg.usage else { return true };
        let model = msg.model.unwrap_or_default();
        if model.is_empty() || model == "<synthetic>" {
            return true;
        }
        let (cw5, cw1h) = match &u.cache_creation {
            Some(cc) if cc.ephemeral_5m_input_tokens.is_some() || cc.ephemeral_1h_input_tokens.is_some() => {
                (cc.ephemeral_5m_input_tokens.unwrap_or(0), cc.ephemeral_1h_input_tokens.unwrap_or(0))
            }
            _ => (u.cache_creation_input_tokens.unwrap_or(0), 0),
        };
        let input = u.input_tokens.unwrap_or(0);
        let output = u.output_tokens.unwrap_or(0);
        let cr = u.cache_read_input_tokens.unwrap_or(0);
        if input + output + cw5 + cw1h + cr == 0 {
            return true;
        }
        let Some(mid) = msg.id.filter(|s| !s.is_empty()) else { return true };
        let dedupe = format!("{}:{}", mid, rec.request_id.as_deref().unwrap_or(""));
        let effort = rec.per_turn_effort.or(rec.effort).map(|e| util::norm_effort(Some(&e)).to_string());
        let stu = u.server_tool_use.unwrap_or_default();
        let mut tools: BTreeMap<String, u32> = BTreeMap::new();
        for n in msg.content.tools {
            *tools.entry(n).or_insert(0) += 1;
        }
        let extra = Extra {
            thinking_tokens: u.output_tokens_details.and_then(|d| d.thinking_tokens),
            stop_reason: msg.stop_reason.filter(|s| !s.is_empty()),
            tools,
            requested_model: rec.requested_model.filter(|s| !s.is_empty()),
            advisor_model: rec.advisor_model.filter(|s| !s.is_empty()),
            context_tokens: Some(input + cr + cw5 + cw1h),
            iterations: match &u.iterations {
                Some(serde_json::Value::Array(a)) => Some(a.len() as u64),
                Some(v) => v.as_u64(),
                None => None,
            },
            inference_geo: u.inference_geo.filter(|s| !s.is_empty()),
            permission_mode: rec.permission_mode.filter(|s| !s.is_empty()),
        };
        let rec_key = rec.uuid.clone().unwrap_or_default();
        let ev = UsageEv {
            dedupe,
            ts,
            session: session.clone(),
            agent,
            sidechain,
            family: util::family_of(&model).to_string(),
            model,
            effort,
            speed: u.speed,
            service_tier: u.service_tier,
            entrypoint: rec.entrypoint.clone(),
            input,
            output,
            cw5,
            cw1h,
            cr,
            web_search: stu.web_search_requests.unwrap_or(0),
            web_fetch: stu.web_fetch_requests.unwrap_or(0),
            extra,
        };
        st.events_parsed += 1;
        // Session info: prefer the root session's own (non-sidechain) records, latest wins.
        let s = self.sessions.entry(session).or_insert_with(|| SessAgg { first_ts: ts, last_ts: ts, ..Default::default() });
        s.first_ts = s.first_ts.min(ts);
        s.last_ts = s.last_ts.max(ts);
        let from_main = !sidechain;
        if (from_main && !s.info_from_main) || (from_main == s.info_from_main && ts >= s.info_ts) {
            s.info_ts = ts;
            s.info_from_main = from_main;
            if rec.cwd.is_some() {
                s.project = rec.cwd;
            }
            if rec.entrypoint.is_some() {
                s.entrypoint = rec.entrypoint;
            }
            if rec.git_branch.is_some() {
                s.git_branch = rec.git_branch;
            }
            if rec.version.is_some() {
                s.version = rec.version;
            }
        }
        match self.index.get(&ev.dedupe) {
            Some(&i) => {
                if ev.output > self.events[i].output {
                    self.events[i].output = ev.output;
                }
                let fresh = rec_key.is_empty() || self.seen.insert(rec_key);
                let e = &mut self.events[i].extra;
                let tools = std::mem::take(&mut e.tools);
                e.merge_max(&ev.extra);
                e.tools = tools;
                if fresh {
                    for (k, v) in &ev.extra.tools {
                        *e.tools.entry(k.clone()).or_insert(0) += v;
                    }
                }
            }
            None => {
                if !rec_key.is_empty() {
                    self.seen.insert(rec_key);
                }
                self.index.insert(ev.dedupe.clone(), self.events.len());
                self.events.push(ev);
            }
        }
        true
    }

    /// A `user` record: keep it when it starts a turn (it carries `permissionMode`) or is a local
    /// slash command. Tool results, injected records and subagent traffic are not turn starts.
    fn user_record(&mut self, rec: Rec, tf: &TFile, session: String, ts_ms: Option<i64>) {
        if tf.subagent || rec.is_sidechain == Some(true) || rec.tool_use_result.is_some() {
            return;
        }
        let (Some(ts_ms), Some(uuid), Some(msg)) = (ts_ms, rec.uuid.filter(|u| !u.is_empty()), rec.message) else { return };
        let c = msg.content;
        if c.tool_results > 0 {
            return;
        }
        let truthy = |v: &Option<serde_json::Value>| v.as_ref().and_then(|v| v.as_bool()).unwrap_or(false);
        let meta = truthy(&rec.is_meta) || truthy(&rec.is_compact_summary);
        let token = |s: &str| -> String {
            s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '/' || *c == ':').take(40).collect::<String>().to_ascii_lowercase()
        };
        let origin = rec.origin.as_ref().and_then(|o| o.get("kind")).and_then(|k| k.as_str()).map(token).filter(|k| !k.is_empty());
        let by_human = matches!(origin.as_deref(), None | Some("human"));
        let headless = rec.entrypoint.as_deref().is_some_and(|e| e.starts_with("sdk-"));
        let (kind, source) = if rec.permission_mode.is_some() {
            let src = rec.prompt_source.as_deref().map(token).filter(|s| !s.is_empty());
            let kind = match (&origin, c.tag.as_deref()) {
                (Some(o), _) if !by_human => o.clone(),
                (_, Some("task-notification")) => "task-notification".to_string(),
                _ if meta || src.as_deref() == Some("system") => "system".to_string(),
                (_, Some("observed_from_primary_session" | "ci-monitor-event")) => "system".to_string(),
                _ if headless => "sdk".to_string(),
                _ => "prompt".to_string(),
            };
            (kind, src)
        } else if c.tag.as_deref() == Some("command-name") && by_human && !meta {
            ("command".to_string(), c.command.as_deref().map(token).filter(|s| !s.is_empty()))
        } else {
            return;
        };
        self.prompts.push(PromptEv {
            uuid,
            ts: ts_ms.div_euclid(1000),
            session,
            kind,
            source,
            entrypoint: rec.entrypoint,
            permission_mode: rec.permission_mode.filter(|s| !s.is_empty()).map(|s| token(&s)),
            chars: c.chars,
            images: c.images,
        });
    }

    fn is_empty(&self) -> bool {
        self.events.is_empty() && self.titles.is_empty() && self.limits.is_empty() && self.sessions.is_empty() && self.prompts.is_empty()
    }

    /// Earliest event or prompt of the chunk, changed or not: the derived activity rows are
    /// rebuilt from there.
    fn first_ts(&self) -> Option<i64> {
        self.events.iter().map(|e| e.ts).chain(self.prompts.iter().map(|p| p.ts)).min()
    }
}

fn project_label(cwd: &str) -> String {
    let t = cwd.trim_end_matches('/');
    let base = t.rsplit(['/', '\\']).next().unwrap_or(t);
    if base.is_empty() {
        cwd.to_string()
    } else {
        base.to_string()
    }
}

/// Write a parsed chunk. Must run inside a transaction.
fn store(conn: &Connection, cfg: &Config, org: Option<&str>, file_id: i64, p: &Parsed, st: &mut IngestStats) -> Result<()> {
    {
        let mut up = conn.prepare_cached(
            "INSERT INTO usage_event(dedupe, ts, session, agent, sidechain, model, family, effort, speed,
               service_tier, entrypoint, input, output, cache_write_5m, cache_write_1h, cache_read,
               web_search, web_fetch, cost_usd, file, extra)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)
             ON CONFLICT(dedupe) DO UPDATE SET
               output = MAX(usage_event.output, excluded.output),
               cost_usd = CASE WHEN excluded.output > usage_event.output THEN excluded.cost_usd ELSE usage_event.cost_usd END,
               extra = excluded.extra
             WHERE excluded.output > usage_event.output OR usage_event.extra IS NOT excluded.extra",
        )?;
        let mut old = conn.prepare_cached("SELECT extra FROM usage_event WHERE dedupe = ?1")?;
        for e in &p.events {
            let cost = cost_usd(&cfg.price_of(&e.family), e.input, e.output, e.cw5, e.cw1h, e.cr);
            // merge with what an earlier pass stored for the same request
            let mut ex: Extra = old
                .query_row([&e.dedupe], |r| r.get::<_, Option<String>>(0))
                .optional()?
                .flatten()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            ex.merge_max(&e.extra);
            let extra = ex.to_json();
            let n = up.execute(params![
                e.dedupe,
                e.ts,
                e.session,
                e.agent,
                e.sidechain as i64,
                e.model,
                e.family,
                e.effort,
                e.speed,
                e.service_tier,
                e.entrypoint,
                e.input as i64,
                e.output as i64,
                e.cw5 as i64,
                e.cw1h as i64,
                e.cr as i64,
                e.web_search as i64,
                e.web_fetch as i64,
                cost,
                file_id,
                extra
            ])?;
            if n > 0 {
                st.rows_changed += 1;
                st.touch(e.ts);
            }
        }
    }
    {
        let mut ss = conn.prepare_cached(
            "INSERT INTO session(id, project, project_label, entrypoint, git_branch, cc_version, first_ts, last_ts)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(id) DO UPDATE SET
               project = CASE WHEN session.project IS NULL OR excluded.last_ts >= COALESCE(session.last_ts, 0)
                              THEN COALESCE(excluded.project, session.project) ELSE session.project END,
               project_label = CASE WHEN session.project_label IS NULL OR excluded.last_ts >= COALESCE(session.last_ts, 0)
                              THEN COALESCE(excluded.project_label, session.project_label) ELSE session.project_label END,
               entrypoint = COALESCE(session.entrypoint, excluded.entrypoint),
               git_branch = CASE WHEN excluded.last_ts >= COALESCE(session.last_ts, 0)
                              THEN COALESCE(excluded.git_branch, session.git_branch) ELSE session.git_branch END,
               cc_version = CASE WHEN excluded.last_ts >= COALESCE(session.last_ts, 0)
                              THEN COALESCE(excluded.cc_version, session.cc_version) ELSE session.cc_version END,
               first_ts = MIN(COALESCE(session.first_ts, excluded.first_ts), excluded.first_ts),
               last_ts = MAX(COALESCE(session.last_ts, excluded.last_ts), excluded.last_ts)",
        )?;
        for (id, s) in &p.sessions {
            ss.execute(params![
                id,
                s.project,
                s.project.as_deref().map(project_label),
                s.entrypoint,
                s.git_branch,
                s.version,
                s.first_ts,
                s.last_ts
            ])?;
        }
    }
    {
        let mut tt = conn.prepare_cached(
            // Title records carry no entrypoint: when a scope is set, only name sessions already
            // known (so sessions of other surfaces are not created by their titles).
            if p.scope.is_empty() {
                "INSERT INTO session(id, title, title_src) VALUES(?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET title = excluded.title, title_src = excluded.title_src
                 WHERE excluded.title_src >= session.title_src"
            } else {
                "UPDATE session SET title = ?2, title_src = ?3 WHERE id = ?1 AND ?3 >= title_src"
            },
        )?;
        for (id, t, src) in &p.titles {
            tt.execute(params![id, t, src])?;
            st.titles += 1;
        }
    }
    {
        let mut pp = conn.prepare_cached(
            "INSERT OR IGNORE INTO prompt_event(uuid, ts, session, kind, source, entrypoint, permission_mode, chars, images)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        )?;
        for q in &p.prompts {
            let n = pp.execute(params![q.uuid, q.ts, q.session, q.kind, q.source, q.entrypoint, q.permission_mode, q.chars as i64, q.images as i64])?;
            st.prompts += n as u64;
        }
    }
    if let Some(t) = p.first_ts() {
        crate::db::mark_activity_dirty(conn, t)?;
    }
    for l in &p.limits {
        let data = serde_json::json!({
            "rate_limit_type": l.kind, "meter": l.meter, "resets_at": l.resets_at,
            "status": l.status, "session": l.session,
        });
        if crate::db::insert_event(conn, l.ts, "limit_hit", &data, Some(&l.ukey))? {
            st.limit_hits += 1;
        }
        if let Some(m) = &l.meter {
            crate::db::insert_sample(conn, m, l.ts, "transcript", 100.0, l.resets_at, org)?;
        }
    }
    Ok(())
}

struct FileRow {
    id: i64,
    dev: i64,
    inode: i64,
    size: i64,
    offset: i64,
    mtime_ns: i64,
}

/// Ingest the appended bytes of one file. Only complete lines are consumed.
pub fn ingest_file(conn: &Connection, cfg: &Config, org: Option<&str>, tf: &TFile, st: &mut IngestStats) -> Result<()> {
    let meta = match std::fs::metadata(&tf.path) {
        Ok(m) => m,
        Err(_) => return Ok(()), // vanished: keep its rows
    };
    let path_s = tf.path.to_string_lossy().to_string();
    let (dev, inode, size) = (meta.dev() as i64, meta.ino() as i64, meta.size() as i64);
    let mtime_ns = meta.mtime() * 1_000_000_000 + meta.mtime_nsec();
    let row: Option<FileRow> = conn
        .query_row(
            "SELECT id, dev, inode, size, offset, mtime_ns FROM ingest_file WHERE path = ?1",
            [&path_s],
            |r| {
                Ok(FileRow {
                    id: r.get(0)?,
                    dev: r.get::<_, Option<i64>>(1)?.unwrap_or(-1),
                    inode: r.get::<_, Option<i64>>(2)?.unwrap_or(-1),
                    size: r.get::<_, Option<i64>>(3)?.unwrap_or(-1),
                    offset: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                    mtime_ns: r.get::<_, Option<i64>>(5)?.unwrap_or(0),
                })
            },
        )
        .optional()?;
    if let Some(r) = &row {
        if r.dev == dev && r.inode == inode && r.size == size && r.mtime_ns == mtime_ns && r.offset <= size {
            return Ok(());
        }
    }
    let start = match &row {
        Some(r) if r.dev == dev && r.inode == inode && size >= r.offset => r.offset,
        Some(_) => {
            st.files_reset += 1;
            0
        }
        None => 0,
    };
    let file_id = match &row {
        Some(r) => r.id,
        None => {
            conn.execute(
                "INSERT INTO ingest_file(path, dev, inode, size, offset, mtime_ns, root_session, last_scan)
                 VALUES(?1, ?2, ?3, 0, 0, 0, ?4, 0)",
                params![path_s, dev, inode, tf.root],
            )?;
            conn.last_insert_rowid()
        }
    };
    let mut offset = start;
    let mut parsed = Parsed { scope: cfg.scope_entrypoints.clone(), ..Default::default() };
    if size > start {
        let mut f = File::open(&tf.path)?;
        f.seek(SeekFrom::Start(start as u64))?;
        let mut rd = BufReader::with_capacity(256 * 1024, f);
        let finders = Finders::new();
        let mut line: Vec<u8> = Vec::with_capacity(64 * 1024);
        loop {
            line.clear();
            let n = rd.read_until(b'\n', &mut line)?;
            if n == 0 || line.last() != Some(&b'\n') {
                break; // EOF or partial last line: leave it for the next pass
            }
            offset += n as i64;
            st.lines += 1;
            st.bytes_read += n as u64;
            if !parsed.line(&finders, &line, tf, st) {
                st.bad_lines += 1;
            }
            if line.capacity() > 4 << 20 {
                line = Vec::with_capacity(64 * 1024);
            }
        }
        st.files_read += 1;
    }
    let tx = conn.unchecked_transaction()?;
    if !parsed.is_empty() {
        store(&tx, cfg, org, file_id, &parsed, st)?;
    }
    tx.execute(
        "UPDATE ingest_file SET dev = ?2, inode = ?3, size = ?4, offset = ?5, mtime_ns = ?6, root_session = ?7, last_scan = ?8 WHERE id = ?1",
        params![file_id, dev, inode, size, offset, mtime_ns, tf.root, util::now()],
    )?;
    tx.commit()?;
    Ok(())
}

/// Ingest a set of files, reporting progress `(done, total)` at most every ~0.5 s.
pub fn ingest_files(
    conn: &Connection,
    cfg: &Config,
    org: Option<&str>,
    files: &[TFile],
    progress: &mut dyn FnMut(u64, u64, &IngestStats),
) -> Result<IngestStats> {
    let mut st = IngestStats { files_total: files.len() as u64, ..Default::default() };
    let mut last = std::time::Instant::now();
    for (i, tf) in files.iter().enumerate() {
        if let Err(e) = ingest_file(conn, cfg, org, tf, &mut st) {
            crate::log_warn!("ingest: file #{} failed: {e:#}", i);
        }
        if last.elapsed().as_millis() >= 500 {
            progress(i as u64 + 1, files.len() as u64, &st);
            last = std::time::Instant::now();
        }
    }
    progress(files.len() as u64, files.len() as u64, &st);
    if let Some(t) = st.min_ts {
        crate::db::mark_dirty(conn, t)?;
    }
    // activity per minute and session counters, rebuilt from the earliest row seen in this pass
    crate::activity::refresh(conn)?;
    Ok(st)
}

/// Full scan of the projects tree.
pub fn ingest_all(
    conn: &Connection,
    cfg: &Config,
    org: Option<&str>,
    progress: &mut dyn FnMut(u64, u64, &IngestStats),
) -> Result<IngestStats> {
    let files = discover(&cfg.projects_dir());
    ingest_files(conn, cfg, org, &files, progress)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tf() -> TFile {
        TFile { path: PathBuf::from("/p/proj/s1.jsonl"), root: "s1".into(), subagent: false }
    }

    /// A directory for the files of one test, inside the project's build directory.
    fn scratch(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp-tests").join(format!("{name}-{}", std::process::id()))
    }

    fn asst(id: &str, req: &str, out: u64, model: &str, ts: &str) -> String {
        format!(
            r#"{{"type":"assistant","timestamp":"{ts}","sessionId":"s1","cwd":"/home/u/Miam","entrypoint":"cli","isSidechain":false,"requestId":"{req}","perTurnEffort":"high","message":{{"id":"{id}","model":"{model}","content":[{{"type":"text","text":"x \"usage\" y"}}],"usage":{{"input_tokens":3,"output_tokens":{out},"cache_creation_input_tokens":30,"cache_creation":{{"ephemeral_5m_input_tokens":10,"ephemeral_1h_input_tokens":20}},"cache_read_input_tokens":100,"service_tier":"standard","speed":"standard","server_tool_use":{{"web_search_requests":1,"web_fetch_requests":0}}}}}}}}"#
        )
    }

    #[test]
    fn classify_layouts() {
        let p = Path::new("/p");
        assert_eq!(classify(p, Path::new("/p/a/s.jsonl")).unwrap().root, "s");
        let s = classify(p, Path::new("/p/a/s/subagents/agent-x.jsonl")).unwrap();
        assert!(s.subagent && s.root == "s");
        let w = classify(p, Path::new("/p/a/s/subagents/workflows/wf_1/agent-y.jsonl")).unwrap();
        assert!(w.subagent && w.root == "s");
        assert!(classify(p, Path::new("/p/a/s/subagents/workflows/wf_1/journal.jsonl")).is_none());
        assert!(classify(p, Path::new("/p/a/journal.jsonl")).is_none());
        assert!(classify(p, Path::new("/p/a/s/tool-results/x.jsonl")).is_none());
        assert!(classify(p, Path::new("/p/a/s/subagents/agent-x.meta.json")).is_none());
    }

    #[test]
    fn parse_and_dedupe_keeps_larger_output() {
        let f = Finders::new();
        let mut p = Parsed::default();
        let mut st = IngestStats::default();
        let t = tf();
        assert!(p.line(&f, asst("m1", "r1", 5, "claude-fable-5-2", "2026-11-12T20:00:01.500Z").as_bytes(), &t, &mut st));
        assert!(p.line(&f, asst("m1", "r1", 50, "claude-fable-5-2", "2026-11-12T20:00:02Z").as_bytes(), &t, &mut st));
        assert!(p.line(&f, asst("m1", "r1", 20, "claude-fable-5-2", "2026-11-12T20:00:03Z").as_bytes(), &t, &mut st));
        assert!(p.line(&f, asst("m2", "r2", 7, "<synthetic>", "2026-11-12T20:00:03Z").as_bytes(), &t, &mut st));
        assert!(!p.line(&f, b"{\"usage\": broken", &t, &mut st));
        assert_eq!(p.events.len(), 1);
        let e = &p.events[0];
        assert_eq!(e.output, 50);
        assert_eq!((e.input, e.cw5, e.cw1h, e.cr, e.web_search), (3, 10, 20, 100, 1));
        assert_eq!(e.family, "fable");
        assert_eq!(e.effort.as_deref(), Some("high"));
        assert_eq!(e.ts, 1_794_513_601);
        assert_eq!(e.dedupe, "m1:r1");
        assert_eq!(p.sessions["s1"].project.as_deref(), Some("/home/u/Miam"));
    }

    fn tool_line(uuid: &str, tool: &str) -> String {
        format!(
            r#"{{"type":"assistant","uuid":"{uuid}","timestamp":"2026-11-12T20:00:00Z","sessionId":"s1","requestId":"r","requestedModel":"claude-fable-5-2","advisorModel":"claude-opus-5","permissionMode":"auto","message":{{"id":"m","model":"claude-fable-5-2","stop_reason":"tool_use","content":[{{"type":"tool_use","id":"t","name":"{tool}","input":{{"command":"secret stuff"}}}}],"usage":{{"input_tokens":4,"output_tokens":9,"cache_creation_input_tokens":6,"cache_read_input_tokens":90,"inference_geo":"eu","iterations":[{{}},{{}}],"output_tokens_details":{{"thinking_tokens":5}}}}}}}}"#
        )
    }

    #[test]
    fn extra_metadata_without_content() {
        let f = Finders::new();
        let mut p = Parsed::default();
        let mut st = IngestStats::default();
        let t = tf();
        assert!(p.line(&f, tool_line("u1", "Bash").as_bytes(), &t, &mut st));
        assert!(p.line(&f, tool_line("u2", "Bash").as_bytes(), &t, &mut st));
        assert!(p.line(&f, tool_line("u3", "Read").as_bytes(), &t, &mut st));
        assert!(p.line(&f, tool_line("u3", "Read").as_bytes(), &t, &mut st), "same record twice counts once");
        // a string content is tolerated
        let sc = r#"{"type":"assistant","timestamp":"2026-11-12T20:00:00Z","sessionId":"s1","requestId":"z","message":{"id":"z","model":"claude-opus-5","content":"plain","usage":{"input_tokens":1,"output_tokens":2}}}"#;
        assert!(p.line(&f, sc.as_bytes(), &t, &mut st));
        let e = &p.events[0].extra;
        assert_eq!(e.tools.get("Bash"), Some(&2));
        assert_eq!(e.tools.get("Read"), Some(&1));
        assert_eq!(e.thinking_tokens, Some(5));
        assert_eq!(e.stop_reason.as_deref(), Some("tool_use"));
        assert_eq!(e.context_tokens, Some(100));
        assert_eq!(e.iterations, Some(2));
        assert_eq!((e.inference_geo.as_deref(), e.permission_mode.as_deref()), (Some("eu"), Some("auto")));
        assert_eq!(e.requested_model.as_deref(), Some("claude-fable-5-2"));
        assert_eq!(e.advisor_model.as_deref(), Some("claude-opus-5"));
        let j = e.to_json().unwrap();
        assert!(!j.contains("secret") && !j.contains("command"), "{j}");
        // merging a full re-read never double counts
        let mut again = e.clone();
        again.merge_max(e);
        assert_eq!(&again, e);
    }

    #[test]
    fn reread_fills_missing_extra() {
        let dir = scratch("extra");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s1.jsonl");
        std::fs::write(&path, format!("{}\n", tool_line("u1", "Grep"))).unwrap();
        let conn = crate::db::open_memory().unwrap();
        let cfg = Config { scope_entrypoints: vec![], ..Config::default() };
        let t = TFile { path: path.clone(), root: "s1".into(), subagent: false };
        let mut st = IngestStats::default();
        ingest_file(&conn, &cfg, None, &t, &mut st).unwrap();
        // simulate a row written before the column existed, then the v2 re-read
        conn.execute("UPDATE usage_event SET extra = NULL", []).unwrap();
        conn.execute("UPDATE ingest_file SET offset = 0, size = -1, mtime_ns = 0", []).unwrap();
        ingest_file(&conn, &cfg, None, &t, &mut st).unwrap();
        let (n, ex): (i64, Option<String>) =
            conn.query_row("SELECT COUNT(*), MAX(extra) FROM usage_event", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(n, 1);
        assert!(ex.unwrap().contains("\"Grep\":1"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn user(uuid: &str, ts: &str, extra: &str, content: &str) -> String {
        format!(r#"{{"parentUuid":null,"isSidechain":false,"type":"user","uuid":"{uuid}","timestamp":"{ts}","sessionId":"s1","entrypoint":"cli","userType":"external"{extra},"message":{{"role":"user","content":{content}}}}}"#)
    }

    #[test]
    fn turn_starts_and_who_typed_them() {
        let f = Finders::new();
        let mut p = Parsed::default();
        let mut st = IngestStats::default();
        let t = tf();
        let ts = "2026-11-12T20:00:05Z";
        let human = r#","permissionMode":"default","promptSource":"typed","origin":{"kind":"human"}"#;
        let lines = [
            // typed in the terminal
            user("u1", ts, human, r#""a private question""#),
            // sent from the desktop app, an image and a text; older versions have no `origin`
            user("u2", ts, r#","permissionMode":"acceptEdits","promptSource":"sdk""#, r#"[{"type":"image","source":{"type":"base64","data":"AAAA"}},{"type":"text","text":"look at this"}]"#)
                .replace("\"entrypoint\":\"cli\"", "\"entrypoint\":\"claude-desktop\""),
            // a background task reporting back, with and without `origin`
            user("u3", ts, r#","permissionMode":"default","promptSource":"system","origin":{"kind":"task-notification"}"#, r#""<task-notification>done</task-notification>""#),
            user("u4", ts, r#","permissionMode":"default","promptSource":"sdk""#, r#""<task-notification>done</task-notification>""#),
            // a headless SDK run, a peer message, an injected meta turn
            user("u5", ts, r#","permissionMode":"default","promptSource":"sdk""#, r#""run the nightly job""#).replace("\"entrypoint\":\"cli\"", "\"entrypoint\":\"sdk-cli\""),
            user("u6", ts, r#","permissionMode":"default","promptSource":"system","isMeta":true,"origin":{"kind":"peer","from":"x"}"#, r#""ping""#),
            user("u7", ts, r#","permissionMode":"default","isMeta":true"#, r#""continue""#),
            // a local slash command: its name is kept, not its arguments
            user("u8", ts, "", r#""<command-name>/model</command-name>\n<command-message>model</command-message>\n<command-args>hidden args</command-args>""#),
            // not turn starts: command output, a tool result quoting the markers, a meta caveat,
            // a `permission-mode` record, a sidechain record
            user("u9", ts, "", r#""<local-command-stdout>ok</local-command-stdout>""#),
            user("u10", ts, r#","toolUseResult":{"stdout":"\"permissionMode\" <command-name>"},"sourceToolAssistantUUID":"a""#, r#"[{"type":"tool_result","tool_use_id":"t","content":"\"permissionMode\" <command-name>/x</command-name>"}]"#),
            user("u11", ts, r#","isMeta":true"#, r#""<command-name>/clear</command-name>""#),
            r#"{"type":"permission-mode","permissionMode":"default","sessionId":"s1"}"#.to_string(),
            user("u12", ts, human, r#""from a subagent""#).replace("\"isSidechain\":false", "\"isSidechain\":true"),
        ];
        for l in &lines {
            assert!(p.line(&f, l.as_bytes(), &t, &mut st), "{l}");
        }
        let got: Vec<(&str, &str, Option<&str>)> = p.prompts.iter().map(|q| (q.uuid.as_str(), q.kind.as_str(), q.source.as_deref())).collect();
        assert_eq!(
            got,
            vec![
                ("u1", "prompt", Some("typed")),
                ("u2", "prompt", Some("sdk")),
                ("u3", "task-notification", Some("system")),
                ("u4", "task-notification", Some("sdk")),
                ("u5", "sdk", Some("sdk")),
                ("u6", "peer", Some("system")),
                ("u7", "system", None),
                ("u8", "command", Some("/model")),
            ]
        );
        assert_eq!((p.prompts[0].chars, p.prompts[0].images, p.prompts[0].ts), (18, 0, 1_794_513_605));
        assert_eq!((p.prompts[1].chars, p.prompts[1].images), (12, 1));
        assert_eq!(p.prompts[1].permission_mode.as_deref(), Some("acceptedits"));
        let dump = format!("{:?}", p.prompts);
        assert!(!dump.contains("private") && !dump.contains("hidden") && !dump.contains("look at"), "{dump}");
        // the same lines in a subagent file are subagent traffic
        let sub = TFile { path: PathBuf::from("/p/proj/s1/subagents/agent-a.jsonl"), root: "s1".into(), subagent: true };
        let mut q = Parsed::default();
        for l in &lines {
            q.line(&f, l.as_bytes(), &sub, &mut st);
        }
        assert!(q.prompts.is_empty());
    }

    #[test]
    fn prompts_fill_the_activity_tables_once() {
        let dir = scratch("prompts");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s1.jsonl");
        let human = r#","permissionMode":"default","promptSource":"typed","origin":{"kind":"human"}"#;
        let body = [
            user("u1", "2026-11-12T20:00:05Z", human, r#""first""#),
            asst("m1", "r1", 5, "claude-fable-5-2", "2026-11-12T20:00:10Z"),
            tool_line("x1", "Bash").replace("\"id\":\"m\"", "\"id\":\"m2\"").replace("20:00:00Z", "20:03:00Z"),
            asst("m3", "r3", 5, "claude-fable-5-2", "2026-11-12T20:09:00Z"),
            user("u2", "2026-11-12T20:30:00Z", human, r#""second""#),
            user("u3", "2026-11-12T20:30:20Z", "", r#""<command-name>/usage</command-name>""#),
            asst("m4", "r4", 5, "claude-fable-5-2", "2026-11-12T20:30:30Z"),
        ]
        .join("\n")
            + "\n";
        std::fs::write(&path, &body).unwrap();
        let conn = crate::db::open_memory().unwrap();
        let cfg = Config { scope_entrypoints: vec![], ..Config::default() };
        let t = TFile { path: path.clone(), root: "s1".into(), subagent: false };
        let st = ingest_files(&conn, &cfg, None, std::slice::from_ref(&t), &mut |_, _, _| {}).unwrap();
        assert_eq!(st.prompts, 3);
        let check = |conn: &Connection| {
            let kinds: String = conn.query_row("SELECT group_concat(kind || ':' || COALESCE(source, ''), ',') FROM (SELECT * FROM prompt_event ORDER BY ts)", [], |r| r.get(0)).unwrap();
            assert_eq!(kinds, "prompt:typed,prompt:typed,command:/usage");
            let rows: Vec<(i64, i64, i64, i64)> = conn
                .prepare("SELECT minute_ts, requests, user_prompts, tool_calls FROM activity_minute WHERE session = 's1' ORDER BY minute_ts")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(|r| r.unwrap())
                .collect();
            let h = 1_794_513_600;
            assert_eq!(rows, vec![(h, 1, 1, 0), (h + 180, 1, 0, 1), (h + 540, 1, 0, 0), (h + 1800, 1, 1, 0)]);
            let s: (i64, i64, i64, i64) =
                conn.query_row("SELECT prompts, requests, subagents, peak_context FROM session WHERE id = 's1'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
            assert_eq!(s, (2, 4, 0, 133), "slash commands are not prompts; peak context = input + cache");
            // led by the user: the prompt's minute and the five after; 20:09 is autonomous
            let m = crate::activity::load(conn, h, h + 3600).unwrap();
            assert_eq!(m.iter().map(|x| x.led).collect::<Vec<_>>(), vec![true, true, false, true]);
        };
        check(&conn);
        assert_eq!(crate::db::kv_i64(&conn, "activity_dirty_from"), None);
        // a full re-read (what a schema migration asks for) changes nothing
        conn.execute("UPDATE ingest_file SET offset = 0, size = -1, mtime_ns = 0", []).unwrap();
        let st = ingest_files(&conn, &cfg, None, std::slice::from_ref(&t), &mut |_, _, _| {}).unwrap();
        assert_eq!(st.prompts, 0);
        check(&conn);
        // the history copied into the file of a resumed session is the same events
        let copy = dir.join("s2.jsonl");
        std::fs::write(&copy, &body).unwrap();
        let t2 = TFile { path: copy, root: "s2".into(), subagent: false };
        ingest_files(&conn, &cfg, None, &[t, t2], &mut |_, _, _| {}).unwrap();
        check(&conn);
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM activity_minute", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_creation_fallback_and_zero_usage() {
        let f = Finders::new();
        let mut p = Parsed::default();
        let mut st = IngestStats::default();
        let l = r#"{"type":"assistant","timestamp":"2026-11-12T20:00:00Z","sessionId":"s1","requestId":"r","effort":"max","message":{"id":"a","model":"claude-opus-5","usage":{"input_tokens":1,"output_tokens":2,"cache_creation_input_tokens":40,"cache_read_input_tokens":0}}}"#;
        let z = r#"{"type":"assistant","timestamp":"2026-11-12T20:00:00Z","sessionId":"s1","requestId":"q","message":{"id":"b","model":"claude-opus-5","usage":{"input_tokens":0,"output_tokens":0}}}"#;
        p.line(&f, l.as_bytes(), &tf(), &mut st);
        p.line(&f, z.as_bytes(), &tf(), &mut st);
        assert_eq!(p.events.len(), 1);
        assert_eq!((p.events[0].cw5, p.events[0].cw1h), (40, 0));
        assert_eq!(p.events[0].effort.as_deref(), Some("max"));
    }

    #[test]
    fn limit_hits_and_titles() {
        let f = Finders::new();
        let mut p = Parsed::default();
        let mut st = IngestStats::default();
        let l = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-11-12T19:57:22Z","sessionId":"s1","isSidechain":false,"message":{"id":"x","model":"<synthetic>","usage":{"input_tokens":0,"output_tokens":0}},"quotaLimits":{"status":"rejected","resetsAt":1794513600,"rateLimitType":"seven_day"},"apiErrorParams":{"rate_limit_info":{"status":"rejected","resetsAt":1794513600,"rateLimitType":"seven_day"}}}"#;
        p.line(&f, l.as_bytes(), &tf(), &mut st);
        p.line(&f, br#"{"type":"ai-title","sessionId":"s1","aiTitle":"Fix the parser"}"#, &tf(), &mut st);
        p.line(&f, br#"{"type":"custom-title","sessionId":"s1","customTitle":"Mine"}"#, &tf(), &mut st);
        assert_eq!(p.events.len(), 0);
        assert_eq!(p.limits.len(), 1);
        assert_eq!(p.limits[0].meter.as_deref(), Some("weekly_all"));
        assert_eq!(p.limits[0].resets_at, Some(1_794_513_600));
        assert_eq!(p.titles.len(), 2);
    }

    #[test]
    fn subagent_rolls_up_to_root() {
        let f = Finders::new();
        let mut p = Parsed::default();
        let mut st = IngestStats::default();
        let t = TFile { path: PathBuf::from("/p/a/root9/subagents/agent-abc.jsonl"), root: "root9".into(), subagent: true };
        let l = asst("m9", "r9", 5, "claude-opus-5-5", "2026-11-12T20:00:00Z").replace("\"isSidechain\":false", "\"isSidechain\":true");
        p.line(&f, l.as_bytes(), &t, &mut st);
        assert_eq!(p.events[0].session, "root9");
        assert!(p.events[0].sidechain);
        assert_eq!(p.events[0].agent.as_deref(), Some("abc"));
    }

    #[test]
    fn labels() {
        assert_eq!(project_label("/home/u/Dev/Miam/"), "Miam");
        assert_eq!(project_label("C:\\Users\\L\\Proj"), "Proj");
    }
}
