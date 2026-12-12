//! Runtime paths (XDG with CLD_HELP_* overrides) and a tiny append-only log.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Clone, Debug)]
pub struct Paths {
    pub data_dir: PathBuf,
    pub state_dir: PathBuf,
    pub config_dir: PathBuf,
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    match std::env::var_os(var) {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => home().join(fallback),
    }
}

/// `$XDG_DATA_HOME` (`~/.local/share`), where packaging/install.sh puts the program files.
pub fn xdg_data_home() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share")
}

/// `$XDG_CONFIG_HOME` (`~/.config`).
pub fn xdg_config_home() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
}

fn over(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

impl Paths {
    pub fn from_env() -> Self {
        Paths {
            data_dir: over("CLD_HELP_DATA_DIR").unwrap_or_else(|| xdg("XDG_DATA_HOME", ".local/share").join("cld-help")),
            state_dir: over("CLD_HELP_STATE_DIR").unwrap_or_else(|| xdg("XDG_STATE_HOME", ".local/state").join("cld-help")),
            config_dir: over("CLD_HELP_CONFIG_DIR").unwrap_or_else(|| xdg("XDG_CONFIG_HOME", ".config").join("cld-help")),
        }
    }
    pub fn at(dir: &Path) -> Self {
        Paths { data_dir: dir.join("data"), state_dir: dir.join("state"), config_dir: dir.join("config") }
    }
    pub fn db(&self) -> PathBuf {
        self.data_dir.join("cld.db")
    }
    pub fn dashboard(&self) -> PathBuf {
        self.state_dir.join("dashboard.json")
    }
    pub fn log(&self) -> PathBuf {
        self.state_dir.join("cld.log")
    }
    pub fn pid(&self) -> PathBuf {
        self.state_dir.join("daemon.pid")
    }
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }
}

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

pub fn init_log(p: &Paths) {
    let _ = LOG_PATH.set(p.log());
}

/// Append one line to the log (rotated at 1 MiB). Callers never pass file contents, e-mails or ids.
pub fn log(level: &str, msg: &str) {
    let Some(path) = LOG_PATH.get() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(path).map(|m| m.len() > 1 << 20).unwrap_or(false) {
        let _ = std::fs::rename(path, path.with_extension("log.1"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let ts = jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ");
        let _ = writeln!(f, "{ts} [{level}] {msg}");
    }
}

#[macro_export]
macro_rules! log_info { ($($a:tt)*) => { $crate::paths::log("INFO", &format!($($a)*)) } }
#[macro_export]
macro_rules! log_warn { ($($a:tt)*) => { $crate::paths::log("WARN", &format!($($a)*)) } }
