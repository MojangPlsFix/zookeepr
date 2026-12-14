//! Environment facts: once-per-start probe (home, shell, login PATH, automount root), lazy git facts (M1.W6).

pub mod probe;
pub mod shell_integration;
pub mod sys;

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

/// Bound on the one login-shell run at daemon start.
pub const LOGIN_SHELL_TIMEOUT: Duration = Duration::from_secs(5);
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
    /// PATH reported by the login shell; `None` if it failed or timed out.
    pub login_path: Option<String>,
    /// Always ends in `/`.
    pub automount_root: String,
    git: OnceLock<Option<GitFacts>>,
    git_loader: GitLoader,
}

impl std::fmt::Debug for Probe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Probe")
            .field("home", &self.home)
            .field("shell", &self.shell)
            .field("login_path", &self.login_path)
            .field("automount_root", &self.automount_root)
            .finish_non_exhaustive()
    }
}

impl Probe {
    /// Probe the real system (runs the login shell once).
    #[must_use]
    pub fn detect() -> Self {
        let shell = sys::shell();
        let login_path = shell.as_deref().and_then(|s| sys::login_path(s, LOGIN_SHELL_TIMEOUT));
        Self::from_parts(
            sys::home(),
            shell,
            login_path,
            sys::automount_root(),
            Box::new(|lp| sys::git_facts(lp, GIT_TIMEOUT)),
        )
    }

    /// Assemble a probe from known facts and a git loader (used by `detect` and tests).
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
            login_path,
            automount_root,
            git: OnceLock::new(),
            git_loader,
        }
    }

    /// Git path and version; computed on first call, cached after.
    pub fn git(&self) -> Option<&GitFacts> {
        self.git
            .get_or_init(|| (self.git_loader)(self.login_path.as_deref()))
            .as_ref()
    }
}
