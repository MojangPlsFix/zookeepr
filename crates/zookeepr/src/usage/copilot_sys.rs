//! Copilot IO (M4.Q12): its files, and the runs of `copilot` and `gh`. Both run as an agent does, by the user's login
//! shell with its `PATH`: a sign-in, a proxy or a certificate it sets counts, and a WSL core, which starts without a
//! shell, has none of them itself. IO shell: the rules live in `copilot.rs`.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::copilot::{Copilot, GhCall, Output, RunError, System};
use super::copilot_ask as ask;
use super::copilot_files::Login;
use crate::agent::sys::{Agents, Located};
use crate::agent::update::version;
use crate::env::probe::RESOLVING_VAR;
use crate::exec::{ExecError, ExecRequest, run};

/// Config and cache files are tiny; anything bigger is not ours.
const MAX_FILE: u64 = 1024 * 1024;
/// What Copilot may take: the login shell, and once after an update unpacking itself (10 s seen).
const ASK_TIMEOUT: Duration = Duration::from_secs(30);
/// Bound on `copilot --version`.
const VERSION_TIMEOUT: Duration = Duration::from_secs(20);

/// Where the core looks.
pub struct Place {
    /// `$COPILOT_HOME` or `~/.copilot`, or the isolated `<h>/providers/copilot`.
    pub root: PathBuf,
    /// The isolated instance's home: only its own files and programs count.
    pub only: Option<PathBuf>,
    /// An own folder that may come and go.
    pub scratch: PathBuf,
    pub agents: Arc<Agents>,
}

struct Machine {
    place: Place,
    /// A version that may be asked was seen; it only ever gets newer.
    new_enough: AtomicBool,
}

fn read(path: &Path) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_FILE)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

fn abs_var(key: &str) -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os(key)?);
    p.is_absolute().then_some(p)
}

fn error(err: &ExecError) -> RunError {
    match err {
        ExecError::Spawn(_) | ExecError::NoProgram => RunError::NotFound,
        ExecError::Timeout => RunError::Timeout,
        ExecError::Io(_) | ExecError::Pool(_) => RunError::Failed,
    }
}

impl Machine {
    /// The folder variable `key` of the login shell, else of the core.
    fn var(&self, key: &str, wait: bool) -> Option<PathBuf> {
        let login = self.place.agents.login_var(key, wait).map(PathBuf::from);
        login.filter(|dir| dir.is_absolute()).or_else(|| abs_var(key))
    }

    /// The folders of Copilot's own config, then of the others that had it.
    fn config_dirs(&self, wait: bool) -> Vec<PathBuf> {
        let root = self.place.root.clone();
        if self.place.only.is_some() {
            return vec![root];
        }
        let mut dirs = vec![self.var("COPILOT_HOME", wait).unwrap_or(root)];
        if cfg!(unix) {
            let config = abs_var("XDG_CONFIG_HOME").or_else(|| Some(abs_var("HOME")?.join(".config")));
            dirs.extend(config.map(|dir| dir.join("copilot")));
        }
        dirs
    }

    fn cache_dirs(&self) -> Vec<PathBuf> {
        let root = self.place.root.clone();
        if self.place.only.is_some() {
            return vec![root];
        }
        let shared = if cfg!(windows) {
            abs_var("LOCALAPPDATA")
        } else {
            self.var("XDG_CACHE_HOME", true)
                .or_else(|| Some(abs_var("HOME")?.join(".cache")))
        };
        let shared = shared.map(|dir| dir.join("copilot"));
        let own = self.var("COPILOT_CACHE_HOME", true);
        own.into_iter().chain(shared).chain([root]).collect()
    }

    /// The program `name` where the user's terminals find it.
    fn locate(&self, name: &str) -> Result<Located, RunError> {
        let located = self.place.agents.locate_program(name);
        located
            .filter(|found| {
                let only = self.place.only.as_deref();
                only.is_none_or(|home| Path::new(found.file()).starts_with(home))
            })
            .ok_or(RunError::NotFound)
    }

    fn may_ask(&self, copilot: &Located) -> Result<(), RunError> {
        if self.new_enough.load(Ordering::Relaxed) {
            return Ok(());
        }
        let req = ExecRequest::new(copilot.direct(&["--no-auto-update", "--version"]))
            .env("PATH", copilot.path())
            .timeout(VERSION_TIMEOUT);
        let out = run(req).map_err(|err| error(&err))?;
        let version = version::find(&out.stdout).ok_or(RunError::Failed)?;
        if !ask::may_ask(&version) {
            return Err(RunError::TooOld);
        }
        self.new_enough.store(true, Ordering::Relaxed);
        Ok(())
    }
}

impl System for Machine {
    fn config(&self, wait: bool) -> Option<String> {
        let mut dirs = self.config_dirs(wait).into_iter();
        dirs.find_map(|dir| read(&dir.join("config.json")))
    }

    fn caches(&self) -> Vec<String> {
        let dirs = self.cache_dirs().into_iter();
        dirs.filter_map(|dir| read(&dir.join("copilot-user-cache.json")))
            .collect()
    }

    fn copilot(&self, others: &[Login]) -> Result<String, RunError> {
        // harness-name: the usage provider's own program
        let copilot = self.locate("copilot")?;
        self.may_ask(&copilot)?;
        // Its log goes with the run, and it starts where no project's settings are.
        let logs = &self.place.scratch;
        std::fs::create_dir_all(logs).map_err(|_| RunError::Failed)?;
        let dir = logs.to_str().ok_or(RunError::Failed)?;
        let mut req = ExecRequest::new(copilot.launched(&[&ask::ARGS[..], &[ask::LOG_DIR, dir]].concat()))
            .cwd(logs)
            .stdin(ask::request(others))
            .env(RESOLVING_VAR, "1")
            .timeout(ASK_TIMEOUT);
        if self.place.only.is_some() {
            req = req.env("COPILOT_HOME", self.place.root.to_string_lossy());
        }
        let out = run(req);
        if let Err(err) = std::fs::remove_dir_all(logs) {
            tracing::debug!(%err, "Copilot's log of a usage read stays until the next");
        }
        out.map(|out| out.stdout).map_err(|err| error(&err))
    }

    fn gh(&self, call: &GhCall) -> Result<Output, RunError> {
        let gh = self.locate("gh")?;
        let args: Vec<&str> = call.argv.iter().skip(1).map(String::as_str).collect();
        let mut req = ExecRequest::new(gh.launched_without(call.unset_env, &args))
            .env(RESOLVING_VAR, "1")
            .timeout(call.timeout);
        for key in call.unset_env {
            req = req.env_remove(*key);
        }
        let out = run(req).map_err(|err| error(&err))?;
        Ok(Output {
            code: out.code,
            stdout: out.stdout,
            stderr: out.stderr,
        })
    }
}

/// The real Copilot provider.
#[must_use]
pub fn provider(place: Place) -> Copilot<impl System> {
    Copilot::new(Machine {
        place,
        new_enough: AtomicBool::new(false),
    })
}
