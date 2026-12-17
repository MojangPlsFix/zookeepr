//! IO half of the environment probe (M1.W6): files, env vars, and child processes on the runner (M1.D10).

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::probe;
use crate::exec::{self, ExecRequest, Pending};

/// This user's home ([`probe::pick_home`]): `$HOME`; on Windows `%USERPROFILE%`, else the profile folder.
pub fn home() -> Option<PathBuf> {
    probe::pick_home(cfg!(windows), |key| std::env::var_os(key), profile)
}

/// The profile folder of this process's user, from the OS rather than the environment.
fn profile() -> Option<PathBuf> {
    #[cfg(windows)]
    return crate::pty::profile_dir()
        .inspect_err(|err| tracing::warn!(%err, "cannot read the user profile folder"))
        .ok()
        .map(PathBuf::from);
    #[cfg(not(windows))]
    None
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

/// Queues `shell -l -c <path script>` on the runner, killed after `timeout`; `None` when the shell's path is not
/// UTF-8 (the runner takes text argv).
pub fn login_shell(shell: &Path, timeout: Duration) -> Option<Pending> {
    let req = ExecRequest::new([shell.to_str()?, "-l", "-c", probe::path_script().as_str()]).timeout(timeout);
    Some(exec::submit(req))
}

/// The PATH the queued login shell printed; `None` when it failed, timed out or printed no marker.
pub fn login_path(pending: Pending) -> Option<String> {
    let out = pending
        .wait()
        .inspect_err(|err| tracing::warn!(%err, "login-shell probe failed; terminals keep the daemon's PATH"))
        .ok()?;
    probe::parse_marker_output(&out.stdout)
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

/// Locate git (login PATH first, then the process PATH) and read its version on the runner.
pub fn git_facts(login_path: Option<&str>, timeout: Duration) -> Option<super::GitFacts> {
    let process_path = std::env::var("PATH").ok();
    let path = login_path
        .and_then(|p| find_in_path(p, "git"))
        .or_else(|| process_path.as_deref().and_then(|p| find_in_path(p, "git")))?;
    let out = exec::run(ExecRequest::new([path.to_str()?, "--version"]).timeout(timeout)).ok()?;
    let version = probe::parse_git_version(&out.stdout)?;
    Some(super::GitFacts { path, version })
}
