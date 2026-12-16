//! Updates: `cld update` runs the installer's own copy (`~/.local/share/cld-help/update.sh`, the
//! repository's `install.sh`), and `cld doctor` reports what it left behind: `install.conf` (how
//! Cadence was installed) and `update.state` (what the last check found). Both are `KEY=value`
//! lines written by the shell scripts; nothing here touches the network.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use cld_engine::{tr, trs};

use crate::paths::{self, Paths};
use crate::platform::LAUNCHD_LABEL;
use crate::util;

pub const INSTALL_COMMAND: &str = "curl -fsSL https://raw.githubusercontent.com/LightZirconite/Cadence/main/install.sh | bash";

/// The minisign key the releases are signed with (Ed25519, id B46787ED2006FFDB); the secret half
/// lives only in the repository's GitHub Actions secrets. Also in install.sh and INSTALL.md.
pub const RELEASE_PUBLIC_KEY: &str = "RWTb/wYg7YdntEmGjzpfLk0ofpj3nDlQFGYFVI/5xqCuXT+MsTj0PvzO";

/// Checks `file` (a release's SHA256SUMS) against its minisign signature, made with
/// [`RELEASE_PUBLIC_KEY`] for this very release: the signed (trusted) comment must be
/// `cadence vVERSION`, so that an older signed SHA256SUMS cannot be passed off as a newer release.
/// CADENCE_MINISIGN_PUBKEY replaces the key, for forks and for tools/test-release.sh.
pub fn verify_release(file: &Path, signature: &Path, version: &str) -> Result<()> {
    let key_b64 = std::env::var("CADENCE_MINISIGN_PUBKEY").ok().filter(|k| !k.trim().is_empty());
    check_signature(
        key_b64.as_deref().unwrap_or(RELEASE_PUBLIC_KEY),
        &std::fs::read(file).with_context(|| format!("reading {}", file.display()))?,
        &std::fs::read_to_string(signature).with_context(|| format!("reading {}", signature.display()))?,
        version,
    )
}

fn check_signature(key_b64: &str, content: &[u8], signature: &str, version: &str) -> Result<()> {
    use minisign_verify::{PublicKey, Signature};
    let key = PublicKey::from_base64(key_b64.trim()).map_err(|e| anyhow::anyhow!("invalid public key: {e}"))?;
    let sig = Signature::decode(signature).map_err(|e| anyhow::anyhow!("invalid signature file: {e}"))?;
    key.verify(content, &sig, false).map_err(|e| anyhow::anyhow!("bad signature: {e}"))?;
    let want = format!("cadence v{version}");
    if sig.trusted_comment().trim() != want {
        bail!("the signature is for « {} », not « {want} »", sig.trusted_comment().trim());
    }
    Ok(())
}

/// Where packaging/install.sh records the installation (XDG paths, like the script itself).
pub fn install_conf() -> PathBuf {
    paths::xdg_config_home().join("cld-help/install.conf")
}

/// The installed copy of the installer, which also does the updates.
pub fn update_script() -> PathBuf {
    paths::xdg_data_home().join("cld-help/update.sh")
}

pub fn state_file(p: &Paths) -> PathBuf {
    p.state_dir.join("update.state")
}

/// The daily check: a systemd user timer, or a LaunchAgent on macOS.
fn scheduler_file() -> PathBuf {
    if cfg!(target_os = "macos") {
        paths::home().join(format!("Library/LaunchAgents/{LAUNCHD_LABEL}.update.plist"))
    } else {
        paths::xdg_config_home().join("systemd/user/cld-help-update.timer")
    }
}

fn read_kv(path: &Path) -> Option<HashMap<String, String>> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(
        text.lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect(),
    )
}

/// `cld update`: install the latest release; `check` only compares versions.
pub fn run(check: bool, enable_auto: bool, disable_auto: bool) -> Result<i32> {
    let script = update_script();
    if !script.is_file() {
        bail!(tr!(
            "mise à jour impossible : {} est absent (Cadence n'a pas été installé par install.sh).\n\
             Installer la dernière version, avec les mises à jour automatiques :\n  {INSTALL_COMMAND}",
            "cannot update: {} is missing (Cadence was not installed by install.sh).\n\
             Install the latest version, with automatic updates:\n  {INSTALL_COMMAND}",
            script.display()
        ));
    }
    let flag = if enable_auto {
        "--enable-auto-update"
    } else if disable_auto {
        "--disable-auto-update"
    } else if check {
        "--check"
    } else {
        "--update"
    };
    let status = std::process::Command::new("bash").arg(&script).arg(flag).status().context(trs!("lancement de bash", "starting bash"))?;
    Ok(status.code().unwrap_or(1))
}

pub struct Status {
    pub ok: bool,
    pub detail: String,
    pub fix: String,
}

/// The "updates" line of `cld doctor`.
pub fn status(p: &Paths, now: i64) -> Status {
    status_from(read_kv(&install_conf()).as_ref(), read_kv(&state_file(p)).as_ref(), scheduler_file().is_file(), now)
}

/// A successful check older than this means the daily one has stopped working.
const STALE_AFTER: i64 = 3 * 86_400;

fn status_from(conf: Option<&HashMap<String, String>>, state: Option<&HashMap<String, String>>, scheduled: bool, now: i64) -> Status {
    let info = |detail: String| Status { ok: true, detail, fix: String::new() };
    let Some(conf) = conf else {
        return info(trs!("non installées : Cadence n'a pas été installé par install.sh", "not installed: Cadence was not installed by install.sh").into());
    };
    let get = |k: &str| conf.get(k).map(String::as_str).unwrap_or("");
    let version = get("VERSION");
    if get("CHANNEL") == "dev" || get("CHANNEL").is_empty() {
        let dir = get("SOURCE_DIR");
        return info(tr!(
            "version {version} installée depuis une copie de travail{} : pas de mise à jour automatique (git pull, puis packaging/install.sh)",
            "version {version} installed from a working copy{}: no automatic update (git pull, then packaging/install.sh)",
            if dir.is_empty() { String::new() } else { format!(" ({dir})") }
        ));
    }
    if get("AUTO_UPDATE") == "0" {
        return info(if scheduled {
            tr!(
                "désactivées · version {version} · « cld update » met à jour, « cld update --enable-auto » les réactive",
                "disabled · version {version} · \"cld update\" updates, \"cld update --enable-auto\" turns them back on"
            )
        } else {
            tr!(
                "désactivées · version {version} · « cld update » met à jour (installé sans vérification quotidienne : --no-service ou --no-auto-update)",
                "disabled · version {version} · \"cld update\" updates (installed without the daily check: --no-service or --no-auto-update)"
            )
        });
    }
    if !scheduled {
        return Status {
            ok: false,
            detail: tr!("version {version} · la vérification quotidienne n'est pas programmée", "version {version} · the daily check is not scheduled"),
            fix: tr!("Réinstaller pour la programmer : {INSTALL_COMMAND}", "Reinstall to schedule it: {INSTALL_COMMAND}"),
        };
    }
    let st = |k: &str| state.and_then(|s| s.get(k)).map(String::as_str).unwrap_or("");
    let ts = |k: &str| st(k).parse::<i64>().unwrap_or(0);
    let age = |t: i64| tr!("il y a {}", "{} ago", util::fmt_duration_fr(now - t));
    let (last_check, last_ok) = (ts("last_check"), ts("last_ok"));
    let latest = st("latest");
    let found = match st("result") {
        "updated" => tr!("mise à jour vers {latest} faite", "updated to {latest}"),
        "available" => tr!("version {latest} disponible", "version {latest} available"),
        "installed" | "current" => trs!("à jour", "up to date").to_string(),
        "error" => tr!("échec : {}", "failed: {}", if st("error").is_empty() { trs!("raison inconnue", "unknown reason") } else { st("error") }),
        _ => String::new(),
    };
    if last_ok > 0 && now - last_ok < STALE_AFTER {
        let when = if last_check > last_ok {
            tr!("dernière vérification réussie {} ; celle d'{} ({found})", "last successful check {}; latest attempt {} ({found})", age(last_ok), age(last_check))
        } else {
            tr!("dernière vérification {} ({found})", "last check {} ({found})", age(last_check))
        };
        return info(tr!("actives · version {version} · {when}", "active · version {version} · {when}"));
    }
    Status {
        ok: false,
        detail: if last_check > 0 {
            tr!(
                "version {version} · aucune vérification réussie depuis {} · dernière tentative {} ({found})",
                "version {version} · no successful check since {} · last attempt {} ({found})",
                if last_ok > 0 { age(last_ok) } else { trs!("l'installation", "installation").into() },
                age(last_check)
            )
        } else {
            tr!("version {version} · jamais vérifiées", "version {version} · never checked")
        },
        fix: if cfg!(target_os = "macos") {
            tr!(
                "Lancer « cld update » pour voir l'erreur ; journal : ~/.local/state/cld-help/update.log ; agent : launchctl print gui/$(id -u)/{LAUNCHD_LABEL}.update",
                "Run \"cld update\" to see the error; log: ~/.local/state/cld-help/update.log; agent: launchctl print gui/$(id -u)/{LAUNCHD_LABEL}.update"
            )
        } else {
            trs!("Lancer « cld update » pour voir l'erreur ; journal : journalctl --user -u cld-help-update -n 30", "Run \"cld update\" to see the error; log: journalctl --user -u cld-help-update -n 30").into()
        },
    }
}

#[cfg(test)]
mod tests {
    // A throwaway key (not the release key) and a signature it made with « cadence v1.2.3 ».
    const TEST_KEY: &str = "RWQljuIdTvC5NKFalP/Tw4CfgaEofU0UDLchJv7rA7qYjXOTv+zfKeuP";
    const TEST_SUMS: &[u8] = b"abc  cadence-1.2.3-linux-x86_64.tar.gz\n";
    const TEST_SIG: &str = "untrusted comment: signature from rsign secret key
RUQljuIdTvC5NLZ0/4S/UTHcDzUR8pVG01DaMjSFEvTNnix1PqFMUO3E06fOgc91ost+De3OjkmNTqOfNjf9wr3lqF4sS6Dg9gU=
trusted comment: cadence v1.2.3
rqJZexXiUvWtNjT/eRRPCqnmoiT0WCdeDEUJ8CHXrNxNrl571rqEQ0dDG068j8EIXjmLKySIzY74n1IseXbUCw==
";

    #[test]
    fn signature_accepts_the_signed_release() {
        check_signature(TEST_KEY, TEST_SUMS, TEST_SIG, "1.2.3").unwrap();
    }

    #[test]
    fn signature_refuses_tampering_another_version_or_key() {
        assert!(check_signature(TEST_KEY, b"abd  cadence-1.2.3-linux-x86_64.tar.gz\n", TEST_SIG, "1.2.3").is_err());
        assert!(check_signature(TEST_KEY, TEST_SUMS, TEST_SIG, "1.2.4").is_err());
        assert!(check_signature(RELEASE_PUBLIC_KEY, TEST_SUMS, TEST_SIG, "1.2.3").is_err());
        assert!(check_signature(TEST_KEY, TEST_SUMS, "not a signature", "1.2.3").is_err());
    }

    use super::*;

    fn kv(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    const NOW: i64 = 1_800_000_000;

    #[test]
    fn not_installed_by_the_installer_is_fine() {
        let s = status_from(None, None, false, NOW);
        assert!(s.ok);
        assert!(s.detail.contains("non installées"));
    }

    #[test]
    fn working_copy_has_no_automatic_updates() {
        let conf = kv(&[("CHANNEL", "dev"), ("VERSION", "0.1.0"), ("SOURCE_DIR", "/src/Cadence")]);
        let s = status_from(Some(&conf), None, false, NOW);
        assert!(s.ok);
        assert!(s.detail.contains("copie de travail (/src/Cadence)"), "{}", s.detail);
    }

    #[test]
    fn release_install_checked_recently_is_ok() {
        let conf = kv(&[("CHANNEL", "release"), ("VERSION", "0.1.0"), ("AUTO_UPDATE", "1")]);
        let state = kv(&[("last_check", &(NOW - 3600).to_string()), ("last_ok", &(NOW - 3600).to_string()), ("latest", "0.1.0"), ("result", "current")]);
        let s = status_from(Some(&conf), Some(&state), true, NOW);
        assert!(s.ok, "{}", s.detail);
        assert!(s.detail.contains("actives · version 0.1.0") && s.detail.contains("à jour"), "{}", s.detail);
    }

    #[test]
    fn missing_timer_is_a_problem() {
        let conf = kv(&[("CHANNEL", "release"), ("VERSION", "0.1.0"), ("AUTO_UPDATE", "1")]);
        let s = status_from(Some(&conf), None, false, NOW);
        assert!(!s.ok);
        assert!(s.fix.contains("install.sh"));
    }

    #[test]
    fn failing_checks_for_days_are_a_problem() {
        let conf = kv(&[("CHANNEL", "release"), ("VERSION", "0.1.0"), ("AUTO_UPDATE", "1")]);
        let state = kv(&[("last_check", &(NOW - 600).to_string()), ("last_ok", &(NOW - 5 * 86_400).to_string()), ("result", "error"), ("error", "réseau injoignable")]);
        let s = status_from(Some(&conf), Some(&state), true, NOW);
        assert!(!s.ok);
        assert!(s.detail.contains("réseau injoignable"), "{}", s.detail);
        assert!(s.fix.contains("cld update"));
    }

    #[test]
    fn turned_off_is_reported_not_flagged() {
        let conf = kv(&[("CHANNEL", "release"), ("VERSION", "0.1.0"), ("AUTO_UPDATE", "0")]);
        let s = status_from(Some(&conf), None, true, NOW);
        assert!(s.ok);
        assert!(s.detail.starts_with("désactivées"));
    }

    #[test]
    fn reads_key_value_files() {
        let dir = std::env::temp_dir().join(format!("cld-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("install.conf");
        std::fs::write(&f, "# comment\nCHANNEL=release\nVERSION=0.2.0\nerror=a=b\n").unwrap();
        let m = read_kv(&f).unwrap();
        assert_eq!(m["CHANNEL"], "release");
        assert_eq!(m["VERSION"], "0.2.0");
        assert_eq!(m["error"], "a=b");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
