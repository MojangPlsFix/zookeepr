//! IO shell of agent launches (M3.A4–A6): the harness lookup over this environment's `PATH` and files, the
//! cached `codex --help` run, and fresh session ids. The decisions live in [`super::launch`], [`super::probe`]
//! and [`super::prompt`].

use std::sync::Arc;
use std::time::Duration;

use zookeepr_proto::msg::AutoBool;

use super::harness::{self, Harness, Options};
use super::launch::{self, Kind, LaunchError, Plan, Target};
use super::probe::CodexProbe;
use crate::env::Probe;
use crate::exec::{self, ExecRequest};
use crate::pty::win_plan;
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
            codex: CodexProbe::default(),
        }
    }

    /// The `PATH` harnesses are looked up on: the login shell's (waiting for it when `wait`), else the daemon's.
    fn path(&self, wait: bool) -> String {
        let login = self.probe.as_deref().and_then(|probe| {
            if wait {
                probe.login_path()
            } else {
                probe.login_path_ready()
            }
        });
        login.map_or_else(|| std::env::var("PATH").unwrap_or_default(), str::to_owned)
    }

    /// Where `harness` is installed, if anywhere.
    fn find(&self, harness: Harness, path: &str) -> Option<Target> {
        let is_file = |file: &str| std::path::Path::new(file).is_file();
        match Os::HOST {
            Os::Unix => launch::unix_find(harness.program(), path, self.skip.as_deref(), is_file).map(|_| {
                let shell = self
                    .probe
                    .as_deref()
                    .and_then(|p| p.shell.as_deref()?.to_str().map(str::to_owned));
                Target::Unix { shell }
            }),
            Os::Windows => {
                let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| win_plan::DEFAULT_PATHEXT.to_owned());
                let read = |file: &str| std::fs::read_to_string(file).ok();
                launch::windows_find(harness.program(), path, &pathext, &is_file, &read).map(Target::Windows)
            }
        }
    }

    /// `welcome` / `core.status` `harnesses`: the harnesses installed now. Never waits for the login shell.
    pub fn harnesses(&self) -> Vec<String> {
        let path = self.path(false);
        harness::available(|h| self.find(h, &path).is_some())
    }

    /// The launch of `req`, or why there is none (no terminal may be created then).
    pub fn plan(&self, req: &Request<'_>) -> Result<Plan, LaunchError> {
        let path = self.path(true);
        let target = self
            .find(req.harness, &path)
            .ok_or(LaunchError::NotFound(req.harness))?;
        let codex_no_daemon =
            req.harness == Harness::Codex && self.codex.no_daemon(req.codex_no_daemon, || codex_help(&target, &path));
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

/// `codex --help`'s stdout, run as the launch would run Codex (Unix: on the login `PATH`, for its node shebang).
fn codex_help(target: &Target, path: &str) -> Option<String> {
    let argv = vec![Harness::Codex.program().to_owned(), "--help".to_owned()];
    let argv = match target {
        Target::Unix { .. } => argv,
        Target::Windows(resolved) => resolved.argv(argv),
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
