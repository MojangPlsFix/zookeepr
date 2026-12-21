//! Environment facts: once-per-start probe (home, shell, login PATH, automount root), lazy git facts (M1.W6).

pub mod probe;
pub mod shell_integration;
pub mod sys;

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use crate::exec::Pending;

/// Bound on each login-shell run of the probe at daemon start ([`probe::login_runs`]): an interactive rc file can be
/// slow (VS Code and Orca allow 10 s too).
pub const LOGIN_SHELL_TIMEOUT: Duration = Duration::from_secs(10);
/// Bound on `git --version`.
pub const GIT_TIMEOUT: Duration = Duration::from_secs(5);

/// Git location and version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitFacts {
    pub path: PathBuf,
    pub version: String,
}

type GitLoader = Box<dyn Fn(Option<&str>) -> Option<GitFacts> + Send + Sync>;

/// Facts probed once per daemon start; git facts are fetched on first request only.
pub struct Probe {
    pub home: Option<PathBuf>,
    pub shell: Option<PathBuf>,
    /// Always ends in `/`.
    pub automount_root: String,
    /// The first login-shell run, queued at start, until its PATH is first asked for.
    login: Mutex<Option<Pending>>,
    /// PATH reported by the login shell; `None` if it failed or timed out.
    login_path: OnceLock<Option<String>>,
    /// The harness config variables the login shell reported ([`probe::VARS`]), set with `login_path`.
    login_vars: OnceLock<Vec<(String, String)>>,
    git: OnceLock<Option<GitFacts>>,
    git_loader: GitLoader,
}

impl std::fmt::Debug for Probe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Probe")
            .field("home", &self.home)
            .field("shell", &self.shell)
            .field("login_path", &self.login_path.get())
            .field("automount_root", &self.automount_root)
            .finish_non_exhaustive()
    }
}

impl Probe {
    /// Probes the real system: reads home, shell and automount root now and queues the first login-shell run on
    /// the runner (M1.D10) without waiting for it; [`Probe::login_path`] waits on first use.
    #[must_use]
    pub fn detect() -> Self {
        let shell = sys::shell();
        let login = shell.as_deref().and_then(|s| sys::login_shell(s, LOGIN_SHELL_TIMEOUT));
        Self {
            home: sys::home(),
            shell,
            automount_root: sys::automount_root(),
            login: Mutex::new(login),
            login_path: OnceLock::new(),
            login_vars: OnceLock::new(),
            git: OnceLock::new(),
            git_loader: Box::new(|lp| sys::git_facts(lp, GIT_TIMEOUT)),
        }
    }

    /// Assemble a probe from known facts and a git loader (tests).
    #[must_use]
    pub fn from_parts(
        home: Option<PathBuf>,
        shell: Option<PathBuf>,
        login_path: Option<String>,
        automount_root: String,
        git_loader: GitLoader,
    ) -> Self {
        Self {
            home,
            shell,
            automount_root,
            login: Mutex::new(None),
            login_path: OnceLock::from(login_path),
            login_vars: OnceLock::from(Vec::new()),
            git: OnceLock::new(),
            git_loader,
        }
    }

    /// The PATH the login shell reported; waits for the queued run (and the fallback run when it gives no answer)
    /// on the first call, cached after.
    pub fn login_path(&self) -> Option<&str> {
        self.login_path
            .get_or_init(|| {
                let queued = self.login.lock().unwrap_or_else(PoisonError::into_inner).take();
                let shell = self.shell.as_deref().and_then(std::path::Path::to_str);
                let out = queued
                    .zip(shell)
                    .and_then(|(run, shell)| sys::login_output(run, shell, LOGIN_SHELL_TIMEOUT));
                let _ = self
                    .login_vars
                    .set(out.as_deref().map(probe::parse_vars).unwrap_or_default());
                out.as_deref().and_then(probe::parse_marker_output)
            })
            .as_deref()
    }

    /// The login environment's value of `name`, one of [`probe::VARS`] (waits for the login shell like
    /// [`Probe::login_path`]); `None` when it is unset or the probe failed.
    pub fn login_var(&self, name: &str) -> Option<&str> {
        self.login_path();
        self.login_vars
            .get()?
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// The login shell's PATH if it is known already; never waits for the queued run.
    pub fn login_path_ready(&self) -> Option<&str> {
        self.login_path.get().and_then(Option::as_deref)
    }

    /// Git path and version; computed on first call, cached after.
    pub fn git(&self) -> Option<&GitFacts> {
        self.git.get_or_init(|| (self.git_loader)(self.login_path())).as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::Probe;

    #[test]
    fn login_vars_answer_by_name() {
        let mut p = probe(Some("/bin"));
        p.login_vars = std::sync::OnceLock::from(vec![
            ("CODEX_HOME".to_owned(), "/c".to_owned()),
            ("CLAUDE_CONFIG_DIR".to_owned(), "/cl".to_owned()),
        ]);
        assert_eq!(p.login_var("CLAUDE_CONFIG_DIR"), Some("/cl"));
        assert_eq!(p.login_var("CODEX_HOME"), Some("/c"));
        assert_eq!(p.login_var("PI_CONFIG_DIR"), None);
    }

    fn probe(login_path: Option<&str>) -> Probe {
        Probe::from_parts(
            None,
            None,
            login_path.map(str::to_owned),
            "/mnt/".to_owned(),
            Box::new(|_| None),
        )
    }

    #[test]
    fn login_path_ready_is_the_known_path_or_none() {
        assert_eq!(
            probe(Some("/usr/local/bin:/usr/bin")).login_path_ready(),
            Some("/usr/local/bin:/usr/bin")
        );
        assert_eq!(probe(None).login_path_ready(), None);
    }
}
