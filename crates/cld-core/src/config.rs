//! `config.toml`: every key optional, defaults below. `config-set` edits keys by dotted path.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use cld_engine::{tr, trs};
use serde::{Deserialize, Serialize};

use crate::paths::{home, Paths};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// Language of the texts: "fr", "en", or empty for the system's (CADENCE_LANG overrides it).
    pub lang: String,
    /// IANA time zone; empty = system zone.
    pub tz: String,
    pub safety_margin_pts: f64,
    pub day_start_hour: u8,
    /// Weekday daytime span [from, to) in local hours (busy-week detection).
    pub busy_hours: [u8; 2],
    /// Plan id override ("pro" | "max" | "ultra"); empty = from the account tier.
    pub plan: String,
    pub plans: BTreeMap<String, PlanCfg>,
    /// USD per million tokens, per family ("fable", "opus", "sonnet", "haiku"; "other" uses sonnet).
    pub prices: BTreeMap<String, PriceCfg>,
    pub usd_to_eur: f64,
    pub default_pts_per_usd: f64,
    /// Weight of a day marked "à fond" against a normal day (budget and projection).
    pub intense_factor: f64,
    /// Weight of a day marked "absent".
    pub away_factor: f64,
    pub inform_claude: bool,
    /// Entrypoints counted by Cadence (`entrypoint` of the transcripts and of the plugin pushes).
    /// Default: Claude Desktop only; the CLI, VS Code and SDK are ignored (they may run on another
    /// account). Empty = count everything.
    pub scope_entrypoints: Vec<String>,
    /// Families that have a weekly scoped meter even before it is observed.
    pub scoped_families: Vec<String>,
    pub notify: NotifyCfg,
    /// Default `~/.claude`.
    pub claude_dir: String,
    /// Default `~/.config/Claude` (Linux), `~/Library/Application Support/Claude` (macOS).
    pub claude_desktop_dir: String,
    /// Default `~/.claude.json`.
    pub claude_json: String,
    /// Default `~/.claude-switch`.
    pub claude_switch_dir: String,
    /// Free-form settings of the Qt app (e.g. `close_to_tray`), kept as is.
    pub gui: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PlanCfg {
    pub label: String,
    pub price_eur: f64,
    pub capacity: f64,
    pub selectable: bool,
}

impl Default for PlanCfg {
    fn default() -> Self {
        PlanCfg { label: String::new(), price_eur: 0.0, capacity: 1.0, selectable: true }
    }
}

/// USD per million tokens. Accepted as a table (`input`, `output`, `cache_write_5m`,
/// `cache_write_1h`, `cache_read`) or as an array in that order.
#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq)]
pub struct PriceCfg {
    pub input: f64,
    pub output: f64,
    pub cache_write_5m: f64,
    pub cache_write_1h: f64,
    pub cache_read: f64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PriceRepr {
    List(Vec<f64>),
    Table {
        #[serde(default)]
        input: f64,
        #[serde(default)]
        output: f64,
        #[serde(default)]
        cache_write_5m: f64,
        #[serde(default)]
        cache_write_1h: f64,
        #[serde(default)]
        cache_read: f64,
    },
}

impl<'de> Deserialize<'de> for PriceCfg {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(match PriceRepr::deserialize(d)? {
            PriceRepr::List(v) => {
                let g = |i: usize| v.get(i).copied().unwrap_or(0.0);
                price(g(0), g(1), g(2), g(3), g(4))
            }
            PriceRepr::Table { input, output, cache_write_5m, cache_write_1h, cache_read } => {
                price(input, output, cache_write_5m, cache_write_1h, cache_read)
            }
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NotifyCfg {
    /// Send desktop notifications. Alerts are still recorded and listed when false.
    /// The environment variable CLD_HELP_NO_NOTIFY=1 also disables sending.
    pub enabled: bool,
    pub thresholds: bool,
    pub threshold_values: Vec<f64>,
    pub p_hit: bool,
    pub burst: bool,
    pub burst_pts: f64,
    pub burst_cooldown_min: i64,
    pub reset_reminder: bool,
    pub reset_reminder_hours: Vec<i64>,
    pub waste_min_pts: f64,
    /// Announce that a reset happened.
    pub reset_done: bool,
}

impl Default for NotifyCfg {
    fn default() -> Self {
        NotifyCfg {
            enabled: true,
            thresholds: true,
            threshold_values: vec![80.0, 90.0, 95.0, 100.0],
            p_hit: true,
            burst: true,
            burst_pts: 4.0,
            burst_cooldown_min: 30,
            reset_reminder: true,
            reset_reminder_hours: vec![24, 6, 2],
            waste_min_pts: 5.0,
            reset_done: true,
        }
    }
}

fn price(i: f64, o: f64, w5: f64, w1: f64, r: f64) -> PriceCfg {
    PriceCfg { input: i, output: o, cache_write_5m: w5, cache_write_1h: w1, cache_read: r }
}

pub fn default_prices() -> BTreeMap<String, PriceCfg> {
    let mut m = BTreeMap::new();
    m.insert("fable".into(), price(8.0, 40.0, 10.0, 16.0, 0.20));
    m.insert("opus".into(), price(4.0, 20.0, 5.0, 8.0, 0.20));
    m.insert("sonnet".into(), price(2.0, 10.0, 2.5, 4.0, 0.10));
    m.insert("haiku".into(), price(0.10, 0.50, 0.125, 0.20, 0.01));
    m
}

pub fn default_plans() -> BTreeMap<String, PlanCfg> {
    let mut m = BTreeMap::new();
    let p = |l: &str, e: f64, c: f64| PlanCfg { label: l.into(), price_eur: e, capacity: c, selectable: true };
    m.insert("pro".into(), p("Pro", 20.0, 1.0));
    m.insert("max".into(), p("Max", 100.0, 5.0));
    m.insert("ultra".into(), p("Ultra", 200.0, 10.0));
    m
}

impl Default for Config {
    fn default() -> Self {
        Config {
            lang: String::new(),
            tz: String::new(),
            safety_margin_pts: 3.0,
            day_start_hour: 4,
            busy_hours: [8, 17],
            plan: String::new(),
            plans: default_plans(),
            prices: default_prices(),
            usd_to_eur: 0.92,
            default_pts_per_usd: 0.1,
            intense_factor: 2.0,
            away_factor: 0.05,
            inform_claude: true,
            scope_entrypoints: vec!["claude-desktop".into()],
            scoped_families: vec!["fable".into()],
            notify: NotifyCfg::default(),
            claude_dir: String::new(),
            claude_desktop_dir: String::new(),
            claude_json: String::new(),
            claude_switch_dir: String::new(),
            gui: BTreeMap::new(),
        }
    }
}

fn expand(s: &str, default: PathBuf) -> PathBuf {
    if s.is_empty() {
        default
    } else if let Some(rest) = s.strip_prefix("~/") {
        home().join(rest)
    } else {
        PathBuf::from(s)
    }
}

impl Config {
    /// Load the configuration; a missing file gives the defaults. Missing plan / price entries are
    /// filled from the defaults so that a partial `[prices.fable]` keeps the other families.
    pub fn load(paths: &Paths) -> Result<Config> {
        let f = paths.config_file();
        match std::fs::read_to_string(&f) {
            Ok(s) => Config::from_toml(&s).with_context(|| format!("config invalide: {}", f.display())),
            Err(_) => Ok(Config::default()),
        }
    }

    /// Parse a configuration, merging it key by key over the defaults (so `[prices.fable]` with
    /// only `output` keeps the default input / cache prices of Fable).
    pub fn from_toml(s: &str) -> Result<Config> {
        let user: toml::Table = toml::from_str(s)?;
        let mut base = serde_json::to_value(Config::default())?;
        deep_merge(&mut base, serde_json::to_value(user)?);
        Ok(serde_json::from_value(base)?)
    }

    pub fn load_or_default(paths: &Paths) -> Config {
        Self::load(paths).unwrap_or_else(|e| {
            crate::log_warn!("config: {e:#}");
            Config::default()
        })
    }

    /// Is this entrypoint counted? Unknown (missing) entrypoints are not.
    pub fn in_scope(&self, entrypoint: Option<&str>) -> bool {
        self.scope_entrypoints.is_empty() || entrypoint.is_some_and(|e| self.scope_entrypoints.iter().any(|s| s == e))
    }

    pub fn tz_name(&self) -> String {
        if self.tz.is_empty() {
            crate::util::system_tz_name()
        } else {
            self.tz.clone()
        }
    }

    pub fn claude_dir(&self) -> PathBuf {
        expand(&self.claude_dir, home().join(".claude"))
    }
    pub fn projects_dir(&self) -> PathBuf {
        self.claude_dir().join("projects")
    }
    pub fn desktop_dir(&self) -> PathBuf {
        expand(&self.claude_desktop_dir, crate::platform::claude_desktop_dir())
    }
    pub fn claude_json(&self) -> PathBuf {
        expand(&self.claude_json, home().join(".claude.json"))
    }
    pub fn switch_dir(&self) -> PathBuf {
        expand(&self.claude_switch_dir, home().join(".claude-switch"))
    }
    pub fn statusline_file(&self) -> PathBuf {
        self.claude_dir().join("token-optimizer/rate-limits.json")
    }
    pub fn desktop_history(&self) -> PathBuf {
        self.desktop_dir().join("plan-usage-history.json")
    }

    /// Price of a family (`other` and unknown families use sonnet).
    pub fn price_of(&self, family: &str) -> PriceCfg {
        self.prices
            .get(family)
            .or_else(|| self.prices.get("sonnet"))
            .copied()
            .unwrap_or_else(|| price(2.0, 10.0, 2.5, 4.0, 0.10))
    }

    pub fn desktop_notifications_enabled(&self) -> bool {
        let env_off = std::env::var("CLD_HELP_NO_NOTIFY").map(|v| !v.is_empty() && v != "0").unwrap_or(false);
        self.notify.enabled && !env_off
    }

    pub fn to_json(&self) -> serde_json::Value {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        if let Some(o) = v.as_object_mut() {
            o.insert("tz_effective".into(), self.tz_name().into());
            // Prices are shown as [input, output, cache_write_5m, cache_write_1h, cache_read].
            let prices: serde_json::Map<String, serde_json::Value> = self
                .prices
                .iter()
                .map(|(k, p)| (k.clone(), serde_json::json!([p.input, p.output, p.cache_write_5m, p.cache_write_1h, p.cache_read])))
                .collect();
            o.insert("prices".into(), prices.into());
        }
        v
    }
}

fn deep_merge(base: &mut serde_json::Value, over: serde_json::Value) {
    match (base, over) {
        (serde_json::Value::Object(b), serde_json::Value::Object(o)) => {
            for (k, v) in o {
                match b.get_mut(&k) {
                    Some(slot) => deep_merge(slot, v),
                    None => {
                        b.insert(k, v);
                    }
                }
            }
        }
        (slot, v) => *slot = v,
    }
}

pub fn cost_usd(p: &PriceCfg, input: u64, output: u64, cw5: u64, cw1h: u64, cr: u64) -> f64 {
    (input as f64 * p.input
        + output as f64 * p.output
        + cw5 as f64 * p.cache_write_5m
        + cw1h as f64 * p.cache_write_1h
        + cr as f64 * p.cache_read)
        / 1e6
}

/// Parse a command-line value as TOML (number, bool, array, quoted string), else a bare string.
fn parse_value(raw: &str) -> toml::Value {
    let doc = format!("v = {raw}");
    match toml::from_str::<toml::Table>(&doc) {
        Ok(mut t) => t.remove("v").unwrap_or(toml::Value::String(raw.into())),
        Err(_) => toml::Value::String(raw.into()),
    }
}

/// Set `key` (dotted path) to `raw` in the configuration file, validating the result.
pub fn set_key(paths: &Paths, key: &str, raw: &str) -> Result<Config> {
    let f = paths.config_file();
    let mut table: toml::Table = match std::fs::read_to_string(&f) {
        Ok(s) => toml::from_str(&s).context(trs!("config.toml illisible", "config.toml is unreadable"))?,
        Err(_) => toml::Table::new(),
    };
    let parts: Vec<&str> = key.split('.').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        bail!(trs!("clé vide", "empty key"));
    }
    // Reject unknown top-level keys early.
    let known = serde_json::to_value(Config::default())?;
    if known.get(parts[0]).is_none() {
        bail!(tr!("clé inconnue: {}", "unknown key: {}", parts[0]));
    }
    let mut cur = &mut table;
    for p in &parts[..parts.len() - 1] {
        let e = cur.entry(p.to_string()).or_insert_with(|| toml::Value::Table(toml::Table::new()));
        cur = e.as_table_mut().ok_or_else(|| anyhow!(tr!("{p} n'est pas une table", "{p} is not a table")))?;
    }
    let mut value = parse_value(raw);
    // Strings for string-typed keys stay strings even if they look like numbers.
    if parts.len() == 1 && known.get(parts[0]).map(|v| v.is_string()).unwrap_or(false) {
        value = toml::Value::String(raw.trim_matches('"').to_string());
    }
    cur.insert(parts[parts.len() - 1].to_string(), value);
    let text = toml::to_string_pretty(&table)?;
    let cfg = Config::from_toml(&text).context(trs!("valeur invalide pour cette clé", "invalid value for this key"))?;
    // Reject keys that serde silently ignored (typos in nested tables).
    let back = serde_json::to_value(&cfg)?;
    let mut node = &back;
    for p in &parts {
        node = match node.get(*p) {
            Some(n) => n,
            None if node.is_object() && (parts[0] == "plans" || parts[0] == "prices") && parts.len() >= 2 => break,
            None => bail!(tr!("clé inconnue: {key}", "unknown key: {key}")),
        };
    }
    std::fs::create_dir_all(&paths.config_dir)?;
    crate::util::write_atomic(&f, text.as_bytes())?;
    Config::load(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_partial_file() {
        let c = Config::from_toml("[prices.fable]\ninput = 1.0\n[notify]\nburst_pts = 6\n").unwrap();
        assert_eq!(c.prices.get("fable").unwrap().output, 40.0);
        assert_eq!(c.prices.get("fable").unwrap().input, 1.0);
        assert_eq!(c.notify.burst_pts, 6.0);
        assert!(c.notify.reset_done);
        let a = Config::from_toml("[prices.opus]\n").unwrap();
        assert_eq!(a.prices["opus"].output, 20.0);
        let b = Config::from_toml("prices = { opus = [1, 2, 3, 4, 5] }\n").unwrap();
        assert_eq!(b.prices["opus"].cache_read, 5.0);
        let j = b.to_json();
        assert_eq!(j["prices"]["opus"][1], 2.0);
        let back: Config = serde_json::from_value(j).unwrap();
        assert_eq!(back.prices["opus"], b.prices["opus"]);
        assert_eq!(c.day_start_hour, 4);
        let d = Config::default();
        assert_eq!(d.price_of("other"), d.price_of("sonnet"));
        let p = d.price_of("fable");
        // 1 M output tokens of Fable = 40 USD.
        assert!((cost_usd(&p, 0, 1_000_000, 0, 0, 0) - 40.0).abs() < 1e-9);
    }

    #[test]
    fn value_parsing() {
        assert_eq!(parse_value("4"), toml::Value::Integer(4));
        assert_eq!(parse_value("false"), toml::Value::Boolean(false));
        assert_eq!(parse_value("Europe/Paris"), toml::Value::String("Europe/Paris".into()));
        assert!(parse_value("[8, 18]").is_array());
    }
}

/// Sets the language of every text for this process: CADENCE_LANG, then the `lang` key of
/// config.toml, then the system locale (French when it is French, English otherwise).
pub fn init_lang(paths: &Paths) {
    let env = |k: &str| std::env::var(k).ok();
    let cfg = Config::load(paths).map(|c| c.lang).unwrap_or_default();
    let (cl, lc_all, lc_msg, lang) = (env("CADENCE_LANG"), env("LC_ALL"), env("LC_MESSAGES"), env("LANG"));
    cld_engine::lang::set(cld_engine::lang::resolve(
        &[cl.as_deref(), Some(cfg.as_str())],
        &[lc_all.as_deref(), lc_msg.as_deref(), lang.as_deref()],
    ));
}
