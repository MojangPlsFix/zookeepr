//! IO shell of agent launches (M3.A4–A6): the harness lookup over this environment's `PATH` and files, the
//! cached `codex --help` run, and fresh session ids. The decisions live in [`super::launch`], [`super::probe`]
//! and [`super::prompt`].

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use zookeepr_proto::msg::AutoBool;

use super::harness::{self, Harness, Options};
use super::launch::{self, Access, Fence, Kind, LaunchError, Plan, Target};
use super::probe::CodexProbe;
use crate::env::Probe;
use crate::exec::{self, ExecRequest};
use crate::pty::{self, win_plan};
use crate::term::spawn::Os;

/// Bound on `codex --help`.
pub const HELP_TIMEOUT: Duration = Duration::from_secs(5);

/// The agent launch facts of this daemon's environment.
#[derive(Debug)]
pub struct Agents {
    /// `core serve`'s start-time probe (`$SHELL`, login `PATH`); `None` for other servers.
    probe: Option<Arc<Probe>>,
    /// A WSL daemon's Windows drive root (`/mnt/`), skipped in the `PATH` search.
    skip: Option<String>,
    /// What an isolated instance keeps out of the search (D52). Resolved on first use: it canonicalises `$HOME`,
    /// which an isolated instance's audit forbids until a harness file is actually checked.
    fence: LazyLock<Fence>,
    codex: CodexProbe,
}

/// One agent launch request.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub harness: Harness,
    pub kind: Kind<'a>,
    /// `[agents] codex_no_daemon`.
    pub codex_no_daemon: AutoBool,
    /// Claude's `--settings` (M4 statusline).
    pub settings: Option<&'a str>,
    pub extra: &'a [String],
}

impl Agents {
    /// Facts over `probe`; its login shell is awaited on a thread of its own, so the `harnesses` lists of
    /// `welcome`/`core.status`, which never wait, use the login `PATH` as soon as it is known.
    pub fn new(probe: Option<Arc<Probe>>, wsl: bool) -> Agents {
        if let Some(probe) = probe.as_ref().map(Arc::clone) {
            let warm = std::thread::Builder::new()
                .name("zk-login-path".to_owned())
                .spawn(move || {
                    probe.login_path();
                });
            if let Err(err) = warm {
                tracing::warn!(%err, "cannot await the login shell early; harness lists use the daemon's PATH");
            }
        }
        let skip = wsl.then(|| probe.as_ref().map(|p| p.automount_root.clone())).flatten();
        Agents {
            probe,
            skip,
            fence: LazyLock::new(fence),
            codex: CodexProbe::default(),
        }
    }

    /// The `PATH` and `PATHEXT` harnesses are looked up on. Unix: the login shell's `PATH` (waiting for it when
    /// `wait`), else the daemon's, then the harness install folders of the home ([`launch::unix_search_path`])
    /// unless the instance is isolated (its fence keeps them out anyway). Windows: the daemon's, then, unless the
    /// instance is isolated (the registry is the real user's), the `PATH` and `PATHEXT` a new terminal gets
    /// ([`pty::base_env`]).
    fn search(&self, wait: bool) -> (String, String) {
        let own = |key: &str| std::env::var(key).ok();
        let pathext = || own("PATHEXT").unwrap_or_else(|| win_plan::DEFAULT_PATHEXT.to_owned());
        match Os::HOST {
            Os::Unix => {
                let login = self.probe.as_deref().and_then(|probe| {
                    if wait {
                        probe.login_path()
                    } else {
                        probe.login_path_ready()
                    }
                });
                let path = login.map_or_else(|| own("PATH").unwrap_or_default(), str::to_owned);
                let home = self
                    .probe
                    .as_deref()
                    .map_or_else(crate::env::sys::home, |probe| probe.home.clone())
                    .filter(|home| self.fence.is_open() && home.is_absolute());
                let path = match home.as_deref().and_then(Path::to_str) {
                    Some(home) => launch::unix_search_path(&path, home, &nvm_versions(Path::new(home))),
                    None => path,
                };
                (path, pathext())
            }
            Os::Windows if self.fence.is_open() => {
                let fresh = pty::base_env();
                let var = |key: &str| {
                    fresh
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case(key))
                        .and_then(|(_, value)| value.to_str())
                };
                let path = launch::windows_path(&own("PATH").unwrap_or_default(), var("PATH"));
                (path, var("PATHEXT").map_or_else(pathext, str::to_owned))
            }
            Os::Windows => (own("PATH").unwrap_or_default(), pathext()),
        }
    }

    /// Where `harness` is installed, if anywhere: an executable file the fence allows, found where a typed
    /// command would be.
    fn find(&self, harness: Harness, (path, pathext): &(String, String)) -> Option<Target> {
        let access = |file: &str| access(&self.fence, file);
        match Os::HOST {
            Os::Unix => launch::unix_find(harness.program(), path, self.skip.as_deref(), |file| {
                access(file) == Access::Usable
            })
            .map(|program| {
                let shell = self
                    .probe
                    .as_deref()
                    .and_then(|p| p.shell.as_deref()?.to_str().map(str::to_owned));
                Target::Unix { program, shell }
            }),
            Os::Windows => {
                let read = |file: &str| std::fs::read_to_string(file).ok();
                launch::windows_find(harness.program(), path, pathext, &access, &read).map(Target::Windows)
            }
        }
    }

    /// `welcome` / `core.status` `harnesses`: the harnesses installed now. Never waits for the login shell.
    pub fn harnesses(&self) -> Vec<String> {
        let search = self.search(false);
        harness::available(|h| self.find(h, &search).is_some())
    }

    /// The PTY argv of an agent terminal that resumes the command `argv` its OSC 7577 record reported: on Unix
    /// through the login shell, which `exec`s it (a bare name found on the login `PATH`, never parsed); on Windows
    /// as it is (the spawn looks a bare name up on `PATH`).
    pub fn reported(&self, argv: Vec<String>) -> Vec<String> {
        match Os::HOST {
            Os::Unix => {
                let shell = self
                    .probe
                    .as_deref()
                    .and_then(|p| p.shell.as_deref()?.to_str().map(str::to_owned));
                launch::unix_wrap(shell.as_deref(), argv)
            }
            Os::Windows => argv,
        }
    }

    /// The table resume `argv` of a hand-typed `harness` session ([`launch::typed_resume`]) at the program a typed
    /// command would find; `None` when the harness is not installed.
    pub fn typed_resume(&self, harness: Harness, argv: Vec<String>) -> Option<Vec<String>> {
        let target = self.find(harness, &self.search(true))?;
        Some(launch::typed_resume(argv, &target))
    }

    /// The launch of `req`, or why there is none (no terminal may be created then).
    pub fn plan(&self, req: &Request<'_>) -> Result<Plan, LaunchError> {
        let search = self.search(true);
        let path = &search.0;
        let target = self
            .find(req.harness, &search)
            .ok_or(LaunchError::NotFound(req.harness))?;
        let codex_no_daemon =
            req.harness == Harness::Codex && self.codex.no_daemon(req.codex_no_daemon, || codex_help(&target, path));
        let session = match req.kind {
            Kind::New { .. } if req.harness.owns_session_id() => Some(new_session_id()?),
            _ => None,
        };
        let opts = Options {
            codex_no_daemon,
            settings: req.settings,
            extra: req.extra,
        };
        launch::plan(req.harness, req.kind, session.as_deref(), &opts, &target)
    }
}

/// The folder names under nvm's `~/.nvm/versions/node` (none without nvm).
fn nvm_versions(home: &Path) -> Vec<String> {
    std::fs::read_dir(home.join(".nvm/versions/node"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

/// What a launch may do with `file`: an executable file there (links followed), judged by `fence` on its canonical
/// path.
fn access(fence: &Fence, file: &str) -> Access {
    fence.access(pty::executable(Path::new(file)), || std::fs::canonicalize(file).ok())
}

/// The search fence of this process's instance layout: open unless isolated without `ZOOKEEPR_ALLOW_REAL_HOME=1`;
/// closed around the user's home ([`crate::env::sys::home`]: `$HOME`, `%USERPROFILE%` on Windows) when the layout
/// cannot be resolved, and around everything when no absolute home can be established. Both roots are canonical,
/// as the files compared with them are.
fn fence() -> Fence {
    let canonical = |path: PathBuf| std::fs::canonicalize(&path).unwrap_or(path);
    let instance = match crate::layout::resolve_current() {
        Ok(layout) if layout.real_home => return Fence::Open,
        Ok(layout) => layout.home,
        Err(err) => {
            tracing::warn!(%err, "no instance layout; harnesses under the home are not looked up");
            None
        }
    };
    let home = crate::env::sys::home().filter(|home| home.is_absolute());
    if home.is_none() {
        tracing::warn!("no home directory; no harness is looked up");
    }
    Fence::isolated(home.map(canonical), instance.map(canonical))
}

/// `codex --help`'s stdout, run as the launch would run Codex (Unix: on the login `PATH`, for its node shebang).
fn codex_help(target: &Target, path: &str) -> Option<String> {
    let help = "--help".to_owned();
    let argv = match target {
        Target::Unix { program, .. } => vec![program.clone(), help],
        Target::Windows(resolved) => resolved.argv(vec![Harness::Codex.program().to_owned(), help]),
    };
    let req = ExecRequest::new(argv).env("PATH", path).timeout(HELP_TIMEOUT);
    exec::run(req)
        .inspect_err(|err| tracing::warn!(?err, "codex --help failed; launching Codex without --no-daemon"))
        .ok()
        .map(|out| out.stdout)
}

/// A fresh lowercase UUIDv4 from the OS random source.
pub fn new_session_id() -> Result<String, LaunchError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|err| LaunchError::NoRandom(err.to_string()))?;
    Ok(harness::uuid_v4(bytes))
}

#[cfg(all(test, windows))]
#[path = "sys_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
mod unix_tests {
    use super::*;

    #[test]
    fn a_reported_command_runs_through_the_login_shell_which_execs_it() {
        let agents = Agents::new(None, false);
        let argv = agents.reported(vec!["omp".to_owned(), "--restore".to_owned()]);
        assert_eq!(
            argv,
            ["/bin/sh", "-c", launch::POSIX_SCRIPT, "zookeepr", "omp", "--restore"]
        );
    }
}
