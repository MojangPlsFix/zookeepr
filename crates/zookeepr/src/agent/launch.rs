//! The launch plan of an agent terminal (M3.A4, D40, PLAN §Harness table). The agent is the PTY's direct
//! program:
//!
//! - Unix/WSL: through the user's login-interactive shell so `PATH` and env match a typed command, which then
//!   `exec`s the harness at the path the lookup found (never a name the shell looks up again):
//!   `$SHELL -lic 'PATH="$ZOOKEEPR_BIN_DIR:$PATH"; exec "$@"' zookeepr <argv…>` for bash and zsh, `exec $argv` for
//!   fish, `/bin/sh -c` for any other shell. A harness found in an install folder the login `PATH` lacks gets those
//!   folders appended to it ([`unix_tail`]), so its `#!/usr/bin/env node` finds nvm's node.
//! - Windows: a real `<harness>.exe` on `PATH` first, then what an npm `.cmd` shim runs, its package's own `.exe` or
//!   the node entry point (`node.exe <entry.js> …`), and only then the shim itself, which the PTY runs via
//!   `cmd.exe /d /s /c`.
//!
//! An isolated instance (`ZOOKEEPR_HOME` without `ZOOKEEPR_ALLOW_REAL_HOME=1`, D52) finds no harness under the real
//! home, and runs no shim whose entry script or node is there: see [`Fence`] and [`Access`].
//!
//! Pure: [`super::sys`] gathers the facts (shell, `PATH`, files, the Codex probe) and spawns.

use std::path::{Path, PathBuf};

use zookeepr_proto::agent::PromptDelivery;
use zookeepr_proto::error::{ErrorBody, ErrorCode};

use super::harness::{self, Harness, Options, Start};
use super::prompt::{self, PromptError};
use crate::env::probe::on_windows_drive;
use crate::pty::win_plan;
use crate::resume::plan::is_uuid;

/// The bash/zsh (and `/bin/sh` fallback) script: `ZOOKEEPR_BIN_DIR` first again, since some `/etc/profile`s reset
/// `PATH`, then the harness replaces the shell.
pub const POSIX_SCRIPT: &str = r#"PATH="$ZOOKEEPR_BIN_DIR:$PATH"; exec "$@""#;
/// The fish script: fish passes the arguments after `-c` as `$argv`.
pub const FISH_SCRIPT: &str = "set -gx PATH $ZOOKEEPR_BIN_DIR $PATH; exec $argv";
/// [`POSIX_SCRIPT`] that also appends its first argument, `:`-separated folders ([`unix_tail`]), to `PATH`.
pub const POSIX_TAIL_SCRIPT: &str = r#"PATH="$ZOOKEEPR_BIN_DIR:$PATH:$1"; shift; exec "$@""#;
/// [`FISH_SCRIPT`] that also appends its first argument, `:`-separated folders ([`unix_tail`]), to `PATH`.
pub const FISH_TAIL_SCRIPT: &str =
    "set -gx PATH $ZOOKEEPR_BIN_DIR $PATH (string split : -- $argv[1]); exec $argv[2..-1]";
/// The shell for every shell without a known login-interactive form.
pub const FALLBACK_SHELL: &str = "/bin/sh";
/// `$0` of the POSIX script.
const ARG0: &str = "zookeepr";

/// `argv` wrapped in the login shell `shell` (`$SHELL`; `None` when unset), which appends `tail` ([`unix_tail`]) to
/// its `PATH` unless empty.
pub fn unix_wrap(shell: Option<&str>, tail: &str, argv: Vec<String>) -> Vec<String> {
    let name = shell.map(|s| s.rsplit('/').next().unwrap_or(s));
    let (posix, fish) = if tail.is_empty() {
        (POSIX_SCRIPT, FISH_SCRIPT)
    } else {
        (POSIX_TAIL_SCRIPT, FISH_TAIL_SCRIPT)
    };
    let head: [&str; 5] = match (shell, name) {
        (Some(shell), Some("bash" | "zsh")) => [shell, "-lic", posix, ARG0, tail],
        (Some(shell), Some("fish")) => [shell, "-lic", fish, "", tail],
        _ => [FALLBACK_SHELL, "-c", posix, ARG0, tail],
    };
    let mut out: Vec<String> = head.iter().filter(|s| !s.is_empty()).map(|s| (*s).to_owned()).collect();
    out.extend(argv);
    out
}

/// The command that a recorded launch runs: `argv` without the login shell of [`unix_wrap`].
pub fn unwrapped(argv: &[String]) -> &[String] {
    let words = match argv {
        [_, flag, script, ..] if ["-lic", "-c"].contains(&flag.as_str()) => match script.as_str() {
            POSIX_SCRIPT => 4,
            POSIX_TAIL_SCRIPT => 5,
            FISH_SCRIPT => 3,
            FISH_TAIL_SCRIPT => 4,
            _ => 0,
        },
        _ => 0,
    };
    argv.get(words..).unwrap_or_default()
}

/// The folders a Unix launch of `program` appends to the login shell's `PATH`, `:`-separated: all of `installs`
/// ([`unix_install_dirs`]) when the lookup found it in one of them, so a `#!/usr/bin/env node` launcher finds the
/// node beside it (nvm) or in another of them; else none, the login `PATH` having found it.
pub fn unix_tail(program: &str, installs: &[String]) -> String {
    let dir = program.rsplit_once('/').map_or("", |(dir, _)| dir);
    if installs.iter().any(|install| install == dir) {
        installs.join(":")
    } else {
        String::new()
    }
}

/// The first `<dir>/<program>` of the `:`-separated `path` that `usable` (an executable file the [`Fence`]
/// allows), skipping relative directories (the daemon's cwd is no harness location) and directories on a drive
/// below `skip` (where WSL mounts those of Windows: its programs are not this environment's harnesses).
pub fn unix_find(program: &str, path: &str, skip: Option<&str>, usable: impl Fn(&str) -> bool) -> Option<String> {
    path.split(':')
        .filter(|dir| dir.starts_with('/') && !skip.is_some_and(|root| on_windows_drive(root, dir)))
        .map(|dir| format!("{}/{program}", dir.trim_end_matches('/')))
        .find(|file| usable(file))
}

/// Where harness installers put their programs, under the home: `~/.local/bin` (Claude Code's and Codex's
/// installers), `~/.bun/bin` (omp and pi through bun) and `~/.npm-global/bin` (a common npm prefix); those of one
/// harness alone ([`Spec::install_dir`](super::harness::Spec::install_dir)) and nvm's node versions follow them
/// ([`unix_search_path`]).
pub const INSTALL_DIRS: [&str; 3] = [".local/bin", ".bun/bin", ".npm-global/bin"];

/// The harness install folders under `home`: [`INSTALL_DIRS`] and the harnesses' own, then the `bin` of nvm's `nvm`
/// versions newest first.
pub fn unix_install_dirs(home: &str, nvm: &[String]) -> Vec<String> {
    let home = home.trim_end_matches('/');
    let mut versions: Vec<&String> = nvm.iter().collect();
    versions.sort_by_cached_key(|name| std::cmp::Reverse(node_version(name)));
    let own = harness::supported().filter_map(|harness| harness.spec().install_dir);
    let installs = INSTALL_DIRS.into_iter().chain(own).map(|dir| format!("{home}/{dir}"));
    let nvm = versions
        .iter()
        .map(|version| format!("{home}/.nvm/versions/node/{version}/bin"));
    installs.chain(nvm).collect()
}

/// The Unix search path: `path` (the login shell's), then the harness install folders `installs`
/// ([`unix_install_dirs`]), so a harness is found even when the startup file that adds its folder could not be
/// probed, as Orca's lookup does.
pub fn unix_search_path(path: &str, installs: &[String]) -> String {
    let parts: Vec<&str> = std::iter::once(path)
        .filter(|path| !path.is_empty())
        .chain(installs.iter().map(String::as_str))
        .collect();
    parts.join(":")
}

/// The numbers of an nvm version folder name (`v26.15.0` → `[26, 15, 0]`); a part that is no number counts 0.
fn node_version(name: &str) -> Vec<u64> {
    name.trim_start_matches('v')
        .split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect()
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
pub enum Fence {
    /// Real-home discovery is on.
    #[default]
    Open,
    /// Nothing under `home` but what is under `instance`.
    Home {
        home: PathBuf,
        /// `ZOOKEEPR_HOME`, when it lies below `home`.
        instance: Option<PathBuf>,
    },
    /// The home is off limits but unknown: nothing is allowed.
    Shut,
}

impl Fence {
    /// Nothing under `home` but what is under `instance` (only when `instance` lies below `home`).
    pub fn new(home: PathBuf, instance: Option<PathBuf>) -> Fence {
        let instance = instance.filter(|instance| instance != &home && instance.starts_with(&home));
        Fence::Home { home, instance }
    }

    /// The fence of an isolated instance: around `home`, and around everything when no home could be established
    /// (fails closed).
    pub fn isolated(home: Option<PathBuf>, instance: Option<PathBuf>) -> Fence {
        home.map_or(Fence::Shut, |home| Fence::new(home, instance))
    }

    pub fn is_open(&self) -> bool {
        *self == Fence::Open
    }

    /// Whether a harness file may be used: always when open, never when shut, else when `canonical` (its path
    /// with every link resolved; `None`: unresolvable) is outside the home or inside the instance.
    pub fn allows(&self, canonical: impl FnOnce() -> Option<PathBuf>) -> bool {
        let (home, instance) = match self {
            Fence::Open => return true,
            Fence::Shut => return false,
            Fence::Home { home, instance } => (home, instance),
        };
        let Some(file) = canonical() else {
            return false;
        };
        let inside = |root: &Path| file.starts_with(root);
        !inside(home) || instance.as_deref().is_some_and(inside)
    }

    /// What a launch may do with the file at `path`: `exists` (an executable file there, links followed), and
    /// `canonical` as for [`Fence::allows`].
    pub fn access(&self, exists: bool, canonical: impl FnOnce() -> Option<PathBuf>) -> Access {
        if !exists {
            Access::Missing
        } else if self.allows(canonical) {
            Access::Usable
        } else {
            Access::Forbidden
        }
    }
}

/// What a launch may do with a file it would run or have node run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// An executable file the [`Fence`] allows.
    Usable,
    /// No executable file there.
    Missing,
    /// A file the [`Fence`] keeps out: it never runs, directly or through a shim.
    Forbidden,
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

/// The Windows resolution order of D40 over `PATH`, `PATHEXT` and the file system (`access` judges a file, `read`
/// returns its text). A shim that would run a [`Access::Forbidden`] entry script or node is passed over like a
/// forbidden harness.
pub fn windows_find(
    program: &str,
    path: &str,
    pathext: &str,
    access: &dyn Fn(&str) -> Access,
    read: &dyn Fn(&str) -> Option<String>,
) -> Option<Resolved> {
    let usable = |file: &str| access(file) == Access::Usable;
    if let Some(exe) = win_plan::resolve(program, path, ".exe", usable) {
        return Some(Resolved::Exe(exe));
    }
    // The plan of the last batch file judged: the one found, when the search ends on a batch file.
    let shim = std::cell::RefCell::new(None);
    let found = win_plan::resolve(program, path, pathext, |file| {
        if !usable(file) {
            return false;
        }
        if !win_plan::is_batch(file) {
            return true;
        }
        let plan = windows_shim(file, path, pathext, access, read);
        let runs = plan.is_some();
        *shim.borrow_mut() = plan;
        runs
    })?;
    Some(shim.into_inner().unwrap_or(Resolved::Exe(found)))
}

/// What runs the batch file `shim` (`None`: it would run a forbidden file). A program an npm shim runs is run directly
/// when it is usable, its entry script under node when both are; otherwise the shim runs, unless its entry script or the node it would pick
/// (the one beside it, else the first `node` on `PATH`) is forbidden. An opaque shim runs as it is.
fn windows_shim(
    shim: &str,
    path: &str,
    pathext: &str,
    access: &dyn Fn(&str) -> Access,
    read: &dyn Fn(&str) -> Option<String>,
) -> Option<Resolved> {
    let run_shim = || Some(Resolved::Shim(shim.to_owned()));
    let Some(entry) = read(shim).and_then(|text| npm_entry(shim, &text)) else {
        return run_shim();
    };
    let entry_access = access(&entry);
    if entry_access == Access::Forbidden {
        return None;
    }
    if is_exe(&entry) {
        return if entry_access == Access::Usable {
            Some(Resolved::Exe(entry))
        } else {
            run_shim()
        };
    }
    let beside = format!("{}\\node.exe", parent(shim));
    let beside_access = access(&beside);
    if entry_access == Access::Usable {
        let node = if beside_access == Access::Usable {
            Some(beside)
        } else {
            win_plan::resolve("node", path, ".exe", |file| access(file) == Access::Usable)
        };
        if let Some(node) = node {
            return Some(Resolved::Node { node, entry });
        }
    }
    let shim_node = match beside_access {
        Access::Missing => win_plan::resolve("node", path, pathext, |file| access(file) != Access::Missing)
            .map_or(Access::Missing, |node| access(&node)),
        found => found,
    };
    if shim_node == Access::Forbidden {
        None
    } else {
        run_shim()
    }
}

/// The directory part of a Windows path.
fn parent(file: &str) -> &str {
    file.rfind(['\\', '/']).map_or("", |i| &file[..i])
}

fn is_exe(file: &str) -> bool {
    file.to_ascii_lowercase().ends_with(".exe")
}

/// The node entry script or program an npm `.cmd` shim at `shim` runs: its `%dp0%\node_modules\…\x.js` or `….exe` (or
/// `%~dp0\…`) token, made absolute against the shim's directory.
pub fn npm_entry(shim: &str, text: &str) -> Option<String> {
    text.split(|c: char| c == '"' || c.is_whitespace()).find_map(|token| {
        let rest = token.strip_prefix("%dp0%").or_else(|| token.strip_prefix("%~dp0"))?;
        let rest = rest.trim_start_matches(['\\', '/']);
        let lower = rest.to_ascii_lowercase();
        let entry = [".js", ".mjs", ".cjs", ".exe"].iter().any(|ext| lower.ends_with(ext));
        (entry && lower.starts_with("node_modules")).then(|| format!("{}\\{rest}", parent(shim)))
    })
}

/// Where the harness was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// `program` on the Unix search path; run through `shell` (`$SHELL`), which appends `tail` ([`unix_tail`]) to
    /// the login `PATH`.
    Unix {
        program: String,
        shell: Option<String>,
        tail: String,
    },
    Windows(Resolved),
}

/// The start of a launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind<'a> {
    New {
        prompt: Option<&'a str>,
    },
    Resume(&'a str),
    /// Resume a session by the file or id its harness reported ([`harness::Spec::resumes_by_path`]): its own ids are none
    /// a launch with zookeepr's id takes.
    Reported(&'a str),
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

/// The table's resume `argv` of a hand-typed agent ([`harness::typed_argv`]) for its resumed shell to run (D41: it
/// comes back inside its shell), with the program the lookup found (Windows: what runs it), without the
/// login-shell wrapper, which the shell itself stands in for, and without the statusline `--settings` the user's
/// own run never had.
pub fn typed_resume(argv: Vec<String>, target: &Target) -> Vec<String> {
    match target {
        Target::Unix { program, .. } => std::iter::once(program.clone())
            .chain(argv.into_iter().skip(1))
            .collect(),
        Target::Windows(resolved) => resolved.argv(argv),
    }
}

/// The user's own options of `argv`, the recorded launch of an agent of `harness`, when it began the new session `id` and
/// nothing else: without a prompt, and with no option but the [`plain_flags`](harness::Transcript::plain_flags). `None`
/// otherwise, for a resume too, and for a harness whose sessions have no known file.
pub fn empty_start<'a>(harness: Harness, argv: &'a [String], id: &str) -> Option<&'a [String]> {
    let spec = harness.spec();
    let plain = spec.transcript?.plain_flags;
    let begins = |settings| {
        let start = Start::New {
            session: Some(id),
            prompt: None,
        };
        let opts = Options {
            settings,
            ..Options::default()
        };
        (spec.launch)(start, &opts)
    };
    let bare = begins(None);
    let at = argv.windows(bare.len()).position(|words| words == bare)?;
    let argv = &argv[at..];
    let mut own = &argv[bare.len()..];
    // The statusline zookeepr added is added anew.
    if let Some(settings) = own.get(1).filter(|value| crate::usage::inject::ours(value)) {
        own = argv.strip_prefix(begins(Some(settings)).as_slice())?;
    }
    let mut left = own;
    while let [flag, rest @ ..] = left {
        let (_, takes_value) = plain.iter().find(|(name, _)| name == flag)?;
        left = if *takes_value { rest.get(1..)? } else { rest };
    }
    Some(own)
}

/// [`empty_start`] of whichever session `argv` began: the flags a new, empty session in its place starts with.
pub fn start_flags(harness: Harness, argv: &[String]) -> Option<&[String]> {
    let mut ids = argv.iter().filter(|word| is_uuid(word));
    ids.find_map(|id| empty_start(harness, argv, id))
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
    let begin = |start| harness::argv(harness, start, opts);
    let (argv, prompt, session_id) = match kind {
        Kind::New { prompt } => (begin(Start::New { session, prompt }), prompt, session),
        Kind::Resume(id) => (begin(Start::Resume(id)), None, Some(id)),
        Kind::Reported(value) => {
            let mut argv = harness::reported_argv(harness, value);
            argv.extend(opts.extra.iter().cloned());
            (argv, None, None)
        }
        Kind::Continue => (begin(Start::Continue), None, None),
    };
    if let Some(prompt) = prompt {
        prompt::check_text(harness, prompt).map_err(LaunchError::Prompt)?;
    }
    let argv = match target {
        Target::Unix { program, shell, tail } => {
            prompt.map_or(Ok(()), prompt::check_unix).map_err(LaunchError::Prompt)?;
            let argv = std::iter::once(program.clone())
                .chain(argv.into_iter().skip(1))
                .collect();
            unix_wrap(shell.as_deref(), tail, argv)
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
