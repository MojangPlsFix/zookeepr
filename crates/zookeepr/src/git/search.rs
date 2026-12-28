//! Which `git` and `sh` the core runs: those of the user's terminals (round 6, 2026-12-27). A Linux core is started without a
//! `PATH`, so by itself it would find git in the system's folders alone, and call one from Homebrew, Nix or `/usr/local` not
//! installed.

use std::sync::Arc;

use crate::env::probe::{GIT_VARS, on_windows_drive};
use crate::env::{Probe, sys};
use crate::exec::{ExecError, ExecOutput, ExecRequest};

/// Where programs are when the core has no `PATH`.
const SYSTEM: &str = "/usr/local/bin:/usr/bin:/bin";

/// The login shell's `PATH`, then the core's `own`; what is not absolute and what is on a drive below `windows`, where
/// WSL mounts them, is left out: a program of Windows is never the distro's git.
fn unix_path(login: Option<&str>, own: Option<&str>, windows: Option<&str>) -> String {
    let dirs = login
        .into_iter()
        .chain([own.unwrap_or(SYSTEM)])
        .flat_map(|path| path.split(':'));
    let mut kept: Vec<&str> = Vec::new();
    for dir in dirs {
        if dir.starts_with('/') && !windows.is_some_and(|root| on_windows_drive(root, dir)) && !kept.contains(&dir) {
            kept.push(dir);
        }
    }
    kept.join(":")
}

/// Whether what git printed is only the option it does not know (before 2.31).
fn is_too_old(out: &Result<ExecOutput, ExecError>) -> bool {
    out.as_ref().is_ok_and(|out| out.stdout.starts_with("--path-format"))
}

/// The `PATH` a new terminal gets on Windows; `None` where it is not to be read.
type Fresh = Box<dyn Fn() -> Option<String> + Send + Sync>;

pub struct Search {
    probe: Option<Arc<Probe>>,
    /// The automount root of a distro.
    windows: Option<String>,
    fresh: Fresh,
}

impl Search {
    pub fn new(probe: Option<Arc<Probe>>, wsl: bool, fresh: Fresh) -> Search {
        let windows = probe.as_ref().filter(|_| wsl).map(|probe| probe.automount_root.clone());
        Search { probe, windows, fresh }
    }

    /// The `PATH` with the login shell's, as far as `login` gives it.
    fn unix(&self, login: impl Fn(&Probe) -> Option<&str>) -> String {
        let own = std::env::var("PATH").ok();
        unix_path(
            self.probe.as_deref().and_then(login),
            own.as_deref(),
            self.windows.as_deref(),
        )
    }

    /// What the user's login shell sets of [`GIT_VARS`], which his git in a terminal has too. Waits for that shell.
    pub fn login_vars(&self) -> Vec<(&'static str, &str)> {
        let probe = self.probe.as_deref();
        let vars = GIT_VARS
            .iter()
            .filter_map(|name| Some((*name, probe?.login_var(name)?)));
        vars.collect()
    }

    /// Whether a git runs without waiting for the login shell: that has answered, or the core finds one itself.
    pub fn is_ready(&self) -> bool {
        cfg!(windows)
            || self.probe.as_deref().is_none_or(Probe::login_done)
            || sys::find_in_path(&self.unix(|_| None), "git").is_some()
    }

    /// Runs `req` through `exec` with the git of the user's terminals. Until the login shell has answered, the one the core
    /// finds itself will do; only without one, or with one that is too old, the answer is waited for, so nobody is told that
    /// git is missing before that is known.
    pub fn run(
        &self,
        req: ExecRequest,
        exec: impl Fn(ExecRequest) -> Result<ExecOutput, ExecError>,
    ) -> Result<ExecOutput, ExecError> {
        if cfg!(windows) {
            let own = std::env::var("PATH").unwrap_or_default();
            // Installed after the core started.
            let fresh = sys::find_in_path(&own, "git.exe")
                .is_none()
                .then(|| (self.fresh)())
                .flatten();
            return exec(match fresh {
                Some(fresh) => req.env("PATH", format!("{own};{fresh}")),
                None => req,
            });
        }
        if self.probe.as_deref().is_some_and(|probe| !probe.login_done()) && self.is_ready() {
            let out = exec(req.clone().env("PATH", self.unix(|_| None)));
            if !is_too_old(&out) {
                return out;
            }
        }
        exec(req.env("PATH", self.unix(Probe::login_path)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_login_shells_folders_come_first_and_none_of_windows() {
        let login = "/opt/brew/bin:/usr/bin:/mnt/c/Program Files/Git/cmd:bin:";
        let path = |login, own, windows| unix_path(login, own, windows);
        assert_eq!(
            path(Some(login), None, Some("/mnt/")),
            "/opt/brew/bin:/usr/bin:/usr/local/bin:/bin"
        );
        assert_eq!(path(Some("/mnt/x/bin"), Some("/a"), None), "/mnt/x/bin:/a", "no distro");
        assert_eq!(path(None, Some("/a:/mnt/c/scoop/shims"), Some("/mnt/")), "/a");
        assert_eq!(
            path(Some("/c/Windows:/usr/bin"), Some("/bin"), Some("/")),
            "/usr/bin:/bin",
            "`root = /` in wsl.conf"
        );
        assert_eq!(path(None, None, None), SYSTEM);
    }
}
