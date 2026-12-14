//! IO half of the environment probe (M1.W6): files, env vars, bounded child processes.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use super::probe;

/// Run `cmd`, capture stdout, kill it after `timeout`. `None` on spawn failure or timeout.
pub fn run_bounded(mut cmd: Command, timeout: Duration) -> Option<String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    let out = rx.recv_timeout(timeout).ok();
    if out.is_none() {
        let _ = child.kill();
    }
    let _ = child.wait();
    out.map(|b| String::from_utf8_lossy(&b).into_owned())
}

pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

#[cfg(unix)]
pub fn shell() -> Option<PathBuf> {
    if let Some(s) = std::env::var_os("SHELL").filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(s));
    }
    let uid = rustix::process::getuid().as_raw();
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    probe::parse_passwd_shell(&passwd, uid).map(PathBuf::from)
}

#[cfg(not(unix))]
pub fn shell() -> Option<PathBuf> {
    None
}

/// PATH of a login shell, or `None` on failure/timeout.
pub fn login_path(shell: &Path, timeout: Duration) -> Option<String> {
    let mut cmd = Command::new(shell);
    cmd.arg("-l").arg("-c").arg(probe::path_script());
    probe::parse_marker_output(&run_bounded(cmd, timeout)?)
}

pub fn automount_root() -> String {
    std::fs::read_to_string("/etc/wsl.conf")
        .map(|t| probe::parse_wsl_conf_root(&t))
        .unwrap_or_else(|_| probe::DEFAULT_AUTOMOUNT_ROOT.to_owned())
}

/// First executable `name` in `path_var`.
pub fn find_in_path(path_var: &str, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path_var)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// Locate git (login PATH first, then the process PATH) and read its version.
pub fn git_facts(login_path: Option<&str>, timeout: Duration) -> Option<super::GitFacts> {
    let process_path = std::env::var("PATH").ok();
    let path = login_path
        .and_then(|p| find_in_path(p, "git"))
        .or_else(|| process_path.as_deref().and_then(|p| find_in_path(p, "git")))?;
    let mut cmd = Command::new(&path);
    cmd.arg("--version");
    let version = probe::parse_git_version(&run_bounded(cmd, timeout)?)?;
    Some(super::GitFacts { path, version })
}
