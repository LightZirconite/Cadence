//! What differs between Linux and macOS: reading another process's arguments, this process's
//! resident memory, where Claude Desktop keeps its files, and the service manager that runs
//! `cld daemon` (systemd user service on Linux, LaunchAgent on macOS).

use std::path::PathBuf;

use crate::paths::home;

/// Label of the LaunchAgent that runs `cld daemon` on macOS (packaging/macos/).
pub const LAUNCHD_LABEL: &str = "io.github.lightzirconite.cld-help";

/// Command line that enables and starts the collector service, for hints.
pub fn service_enable_hint() -> String {
    if cfg!(target_os = "macos") {
        format!("launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/{LAUNCHD_LABEL}.plist")
    } else {
        "systemctl --user enable --now cld-help".into()
    }
}

/// Command line that starts the (already installed) collector service now, for hints.
pub fn service_start_hint() -> String {
    if cfg!(target_os = "macos") {
        format!("launchctl kickstart gui/$(id -u)/{LAUNCHD_LABEL}")
    } else {
        "systemctl --user start cld-help".into()
    }
}

/// Default directory of Claude Desktop (Electron `userData`).
pub fn claude_desktop_dir() -> PathBuf {
    if cfg!(target_os = "macos") {
        home().join("Library/Application Support/Claude")
    } else {
        home().join(".config/Claude")
    }
}

/// Arguments of a running process (argv, each without its NUL), `None` when it is gone or
/// cannot be read.
#[cfg(target_os = "linux")]
pub fn process_args(pid: i32) -> Option<Vec<Vec<u8>>> {
    let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    Some(cmd.split(|b| *b == 0).map(<[u8]>::to_vec).collect())
}

#[cfg(target_os = "macos")]
pub fn process_args(pid: i32) -> Option<Vec<Vec<u8>>> {
    use std::mem::size_of;
    use std::ptr::null_mut;
    if pid <= 0 {
        return None;
    }
    let mut argmax: libc::c_int = 0;
    let mut len = size_of::<libc::c_int>();
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    // SAFETY: the out-buffer is a c_int and `len` holds its size.
    let r = unsafe { libc::sysctl(mib.as_mut_ptr(), 2, (&mut argmax as *mut libc::c_int).cast(), &mut len, null_mut(), 0) };
    if r != 0 || argmax <= 0 {
        return None;
    }
    let mut buf = vec![0u8; argmax as usize];
    let mut len = buf.len();
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    // SAFETY: the out-buffer is `buf` and `len` holds its size; the kernel writes at most `len`.
    let r = unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, null_mut(), 0) };
    if r != 0 || len < size_of::<libc::c_int>() {
        return None;
    }
    buf.truncate(len);
    // Layout: argc (c_int), the executable path, NUL padding, then argc NUL-terminated arguments
    // (followed by the environment, which is never read).
    let argc = libc::c_int::from_ne_bytes(buf[..4].try_into().ok()?).max(0) as usize;
    let rest = &buf[4..];
    let mut p = rest.iter().position(|b| *b == 0)?;
    while p < rest.len() && rest[p] == 0 {
        p += 1;
    }
    let args: Vec<Vec<u8>> = rest[p..].split(|b| *b == 0).take(argc).map(<[u8]>::to_vec).collect();
    (!args.is_empty()).then_some(args)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn process_args(_pid: i32) -> Option<Vec<Vec<u8>>> {
    None
}

/// Resident memory of this process in kB (0 when unknown), for the daemon's log.
#[cfg(target_os = "linux")]
pub fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("VmRSS:")).and_then(|l| l.split_whitespace().nth(1)?.parse().ok()))
        .unwrap_or(0)
}

#[cfg(target_os = "macos")]
pub fn rss_kb() -> u64 {
    let size = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
    // SAFETY: proc_taskinfo is plain data; the kernel fills at most `size` bytes of it.
    unsafe {
        let mut info: libc::proc_taskinfo = std::mem::zeroed();
        let n = libc::proc_pidinfo(libc::getpid(), libc::PROC_PIDTASKINFO, 0, (&mut info as *mut libc::proc_taskinfo).cast(), size);
        if n == size {
            info.pti_resident_size / 1024
        } else {
            0
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn rss_kb() -> u64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_own_arguments_and_memory() {
        let args = process_args(std::process::id() as i32).expect("own argv");
        let exe = std::env::args_os().next().unwrap();
        assert_eq!(args.first().map(|a| a.as_slice()), Some(exe.as_encoded_bytes()));
        assert!(rss_kb() > 0);
        assert!(process_args(-1).is_none());
    }
}
