//! The launch plan of an agent terminal (M3.A4, D40, PLAN §Harness table). The agent is the PTY's direct
//! program:
//!
//! - Unix/WSL: through the user's login-interactive shell so `PATH` and env match a typed command, which then
//!   `exec`s the harness at the path the lookup found (never a name the shell looks up again):
//!   `$SHELL -lic 'PATH="$ZOOKEEPR_BIN_DIR:$PATH"; exec "$@"' zookeepr <argv…>` for bash and zsh, `exec $argv` for
//!   fish, `/bin/sh -c` for any other shell.
//! - Windows: a real `<harness>.exe` on `PATH` first, then the node entry point behind an npm `.cmd` shim
//!   (`node.exe <entry.js> …`), and only then the shim itself, which the PTY runs via `cmd.exe /d /s /c`.
//!
//! An isolated instance (`ZOOKEEPR_HOME` without `ZOOKEEPR_ALLOW_REAL_HOME=1`, D52) finds no harness under the real
//! home: see [`Fence`].
//!
//! Pure: [`super::sys`] gathers the facts (shell, `PATH`, files, the Codex probe) and spawns.

use std::path::{Path, PathBuf};

use zookeepr_proto::agent::PromptDelivery;
use zookeepr_proto::error::{ErrorBody, ErrorCode};

use super::harness::{self, Harness, Options, Start};
use super::prompt::{self, PromptError};
use crate::pty::win_plan;

/// The bash/zsh (and `/bin/sh` fallback) script: `ZOOKEEPR_BIN_DIR` first again, since some `/etc/profile`s reset
/// `PATH`, then the harness replaces the shell.
pub const POSIX_SCRIPT: &str = r#"PATH="$ZOOKEEPR_BIN_DIR:$PATH"; exec "$@""#;
/// The fish script: fish passes the arguments after `-c` as `$argv`.
pub const FISH_SCRIPT: &str = "set -gx PATH $ZOOKEEPR_BIN_DIR $PATH; exec $argv";
/// The shell for every shell without a known login-interactive form.
pub const FALLBACK_SHELL: &str = "/bin/sh";
/// `$0` of the POSIX script.
const ARG0: &str = "zookeepr";

/// `argv` wrapped in the login shell `shell` (`$SHELL`; `None` when unset).
pub fn unix_wrap(shell: Option<&str>, argv: Vec<String>) -> Vec<String> {
    let name = shell.map(|s| s.rsplit('/').next().unwrap_or(s));
    let head: [&str; 4] = match (shell, name) {
        (Some(shell), Some("bash" | "zsh")) => [shell, "-lic", POSIX_SCRIPT, ARG0],
        (Some(shell), Some("fish")) => [shell, "-lic", FISH_SCRIPT, ""],
        _ => [FALLBACK_SHELL, "-c", POSIX_SCRIPT, ARG0],
    };
    let mut out: Vec<String> = head.iter().filter(|s| !s.is_empty()).map(|s| (*s).to_owned()).collect();
    out.extend(argv);
    out
}

/// The first `<dir>/<program>` of the `:`-separated `path` that `usable` (an executable file the [`Fence`]
/// allows), skipping relative directories (the daemon's cwd is no harness location) and directories under `skip`
/// (a WSL daemon's Windows drives: Windows programs are not this environment's harnesses).
pub fn unix_find(program: &str, path: &str, skip: Option<&str>, usable: impl Fn(&str) -> bool) -> Option<String> {
    path.split(':')
        .filter(|dir| dir.starts_with('/') && !skip.is_some_and(|skip| dir.starts_with(skip)))
        .map(|dir| format!("{}/{program}", dir.trim_end_matches('/')))
        .find(|file| usable(file))
}

/// The Windows search path: the daemon's own `PATH`, then `fresh`, the `PATH` a new terminal gets from the
/// registry (when consulted), so a harness installed after the daemon started is found.
pub fn windows_path(own: &str, fresh: Option<&str>) -> String {
    match fresh {
        Some(fresh) if !fresh.is_empty() => format!("{own};{fresh}"),
        _ => own.to_owned(),
    }
}

/// Where an isolated instance may not find harnesses (D52, AC-ENV-12): the real home, except the instance's own
/// `ZOOKEEPR_HOME` when it lies inside it. Paths are compared as given ([`super::sys`] passes canonical ones), by
/// whole components. The default fence is open: real-home discovery is on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fence {
    /// The real home, when its harnesses are off limits.
    home: Option<PathBuf>,
    /// `ZOOKEEPR_HOME`, when it lies below `home`.
    instance: Option<PathBuf>,
}

impl Fence {
    /// Nothing under `home` but what is under `instance` (only when `instance` lies below `home`).
    pub fn new(home: PathBuf, instance: Option<PathBuf>) -> Fence {
        let instance = instance.filter(|instance| instance != &home && instance.starts_with(&home));
        Fence {
            home: Some(home),
            instance,
        }
    }

    pub fn is_open(&self) -> bool {
        self.home.is_none()
    }

    /// Whether a harness file may be used: always without a home to keep out of, else when `canonical` (its path
    /// with every link resolved; `None`: unresolvable) is outside the home or inside the instance.
    pub fn allows(&self, canonical: impl FnOnce() -> Option<PathBuf>) -> bool {
        let Some(home) = &self.home else {
            return true;
        };
        let Some(file) = canonical() else {
            return false;
        };
        let inside = |root: &Path| file.starts_with(root);
        !inside(home) || self.instance.as_deref().is_some_and(inside)
    }
}

/// What runs a harness on Windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// A real executable, run directly.
    Exe(String),
    /// `node.exe` with the npm package's entry script, read from its `.cmd` shim.
    Node { node: String, entry: String },
    /// A batch shim, run by the PTY through `cmd.exe /d /s /c`.
    Shim(String),
}

impl Resolved {
    /// `argv` (a harness argv, program first) with the program replaced by what runs it.
    pub fn argv(&self, argv: Vec<String>) -> Vec<String> {
        let head = match self {
            Resolved::Exe(exe) | Resolved::Shim(exe) => vec![exe.clone()],
            Resolved::Node { node, entry } => vec![node.clone(), entry.clone()],
        };
        head.into_iter().chain(argv.into_iter().skip(1)).collect()
    }
}

/// The Windows resolution order of D40 over `PATH`, `PATHEXT` and the file system (`read` returns a file's
/// text).
pub fn windows_find(
    program: &str,
    path: &str,
    pathext: &str,
    is_file: &dyn Fn(&str) -> bool,
    read: &dyn Fn(&str) -> Option<String>,
) -> Option<Resolved> {
    if let Some(exe) = win_plan::resolve(program, path, ".exe", is_file) {
        return Some(Resolved::Exe(exe));
    }
    let found = win_plan::resolve(program, path, pathext, is_file)?;
    if !win_plan::is_batch(&found) {
        return Some(Resolved::Exe(found));
    }
    let node_entry = read(&found)
        .and_then(|text| npm_entry(&found, &text))
        .filter(|e| is_file(e));
    let Some(entry) = node_entry else {
        return Some(Resolved::Shim(found));
    };
    let beside = format!("{}\\node.exe", parent(&found));
    let node = if is_file(&beside) {
        Some(beside)
    } else {
        win_plan::resolve("node", path, ".exe", is_file)
    };
    Some(node.map_or(Resolved::Shim(found), |node| Resolved::Node { node, entry }))
}

/// The directory part of a Windows path.
fn parent(file: &str) -> &str {
    file.rfind(['\\', '/']).map_or("", |i| &file[..i])
}

/// The node entry script an npm `.cmd` shim at `shim` runs: its `%dp0%\node_modules\…\x.js` (or `%~dp0\…`)
/// token, made absolute against the shim's directory.
pub fn npm_entry(shim: &str, text: &str) -> Option<String> {
    text.split(|c: char| c == '"' || c.is_whitespace()).find_map(|token| {
        let rest = token.strip_prefix("%dp0%").or_else(|| token.strip_prefix("%~dp0"))?;
        let rest = rest.trim_start_matches(['\\', '/']);
        let lower = rest.to_ascii_lowercase();
        let script = [".js", ".mjs", ".cjs"].iter().any(|ext| lower.ends_with(ext));
        (script && lower.starts_with("node_modules")).then(|| format!("{}\\{rest}", parent(shim)))
    })
}

/// Where the harness was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// `program` on the Unix login `PATH`; run through `shell` (`$SHELL`).
    Unix {
        program: String,
        shell: Option<String>,
    },
    Windows(Resolved),
}

/// The start of a launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind<'a> {
    New { prompt: Option<&'a str> },
    Resume(&'a str),
    Continue,
}

/// A planned agent launch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The PTY's argv.
    pub argv: Vec<String>,
    /// The session id zookeepr picked (new sessions) or resumes; `None` for Codex until captured.
    pub session_id: Option<String>,
    pub prompt: PromptDelivery,
}

/// Why an agent cannot be launched; no terminal is created.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchError {
    NotFound(Harness),
    Prompt(PromptError),
    /// The OS random source failed, so no session id could be made.
    NoRandom(String),
}

impl From<LaunchError> for ErrorBody {
    fn from(err: LaunchError) -> ErrorBody {
        match err {
            LaunchError::NotFound(h) => ErrorBody::new(
                ErrorCode::HarnessNotFound,
                format!("{} was not found on this environment's PATH", h.program()),
            ),
            LaunchError::Prompt(err) => err.into(),
            LaunchError::NoRandom(err) => ErrorBody::new(
                ErrorCode::SpawnFailed,
                format!("no random source for a session id: {err}"),
            ),
        }
    }
}

/// The launch of `harness` at `target`. `session` is the fresh id of a new session (ignored for Codex).
pub fn plan(
    harness: Harness,
    kind: Kind<'_>,
    session: Option<&str>,
    opts: &Options<'_>,
    target: &Target,
) -> Result<Plan, LaunchError> {
    let session = if harness.owns_session_id() { session } else { None };
    let (start, prompt, session_id) = match kind {
        Kind::New { prompt } => (Start::New { session, prompt }, prompt, session),
        Kind::Resume(id) => (Start::Resume(id), None, Some(id)),
        Kind::Continue => (Start::Continue, None, None),
    };
    if let Some(prompt) = prompt {
        prompt::check_text(harness, prompt).map_err(LaunchError::Prompt)?;
    }
    let argv = harness::argv(harness, start, opts);
    let argv = match target {
        Target::Unix { program, shell } => {
            prompt.map_or(Ok(()), prompt::check_unix).map_err(LaunchError::Prompt)?;
            let argv = std::iter::once(program.clone())
                .chain(argv.into_iter().skip(1))
                .collect();
            unix_wrap(shell.as_deref(), argv)
        }
        Target::Windows(resolved) => {
            let argv = resolved.argv(argv);
            if prompt.is_some() {
                prompt::check_windows(resolved, &argv).map_err(LaunchError::Prompt)?;
            }
            argv
        }
    };
    Ok(Plan {
        argv,
        session_id: session_id.map(str::to_owned),
        prompt: prompt::delivery(prompt),
    })
}

#[cfg(test)]
#[path = "launch_tests.rs"]
mod tests;
