//! Copilot IO (M4.Q12): its files, and the runs of `copilot` and `gh`. Both run as an agent does, by the user's login
//! shell with its `PATH`: a sign-in, a proxy or a certificate it sets counts, and a WSL core, which starts without a
//! shell, has none of them itself. IO shell: the rules live in `copilot.rs`.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::copilot::{Copilot, GhCall, Output, RunError, System};
use super::copilot_ask as ask;
use super::copilot_files::Login;
use crate::agent::harness::Harness;
use crate::agent::sys::{Agents, Located};
use crate::agent::update::gate::Gate;
use crate::env::probe::RESOLVING_VAR;
use crate::exec::{Dialogue, ExecError, ExecOutput, ExecRequest, run};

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
    /// Its files are not run while they are being replaced.
    pub gate: Arc<Gate>,
}

struct Machine {
    place: Place,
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

    /// A program found where the user's terminals find it, if it counts.
    fn ours(&self, located: Option<Located>) -> Result<Located, RunError> {
        located
            .filter(|found| {
                let only = self.place.only.as_deref();
                only.is_none_or(|home| Path::new(found.file()).starts_with(home))
            })
            .ok_or(RunError::NotFound)
    }

    /// Runs `copilot <args>` in the scratch folder, where no project's settings are, as the user's terminals would.
    fn run(
        &self,
        copilot: &Located,
        args: &[&str],
        ask: impl FnOnce(ExecRequest) -> ExecRequest,
    ) -> Result<ExecOutput, RunError> {
        let mut req = ExecRequest::new(copilot.launched(args))
            .cwd(&self.place.scratch)
            .env(RESOLVING_VAR, "1");
        if self.place.only.is_some() {
            req = req.env("COPILOT_HOME", self.place.root.to_string_lossy());
        }
        run(ask(req)).map_err(|err| error(&err))
    }

    /// What `copilot`, the program of `harness`, says of the account in use and of `others`.
    fn ask(&self, harness: Harness, copilot: &Located, others: &[Login]) -> Result<String, RunError> {
        // The version the user gets may be another than the installed one: it updates itself beside it.
        let out = self.run(copilot, &["--version"], |req| req.timeout(VERSION_TIMEOUT))?;
        let version = harness.spec().own_version.and_then(|own| own(&out.stdout));
        let version = version.ok_or(RunError::Failed)?;
        if !ask::may_ask(&version) {
            return Err(RunError::TooOld);
        }
        let (version, logs) = (version.to_string(), self.place.scratch.to_str());
        let args = [&ask::ARGS[..], &[&version, ask::LOG_DIR, logs.ok_or(RunError::Failed)?]].concat();
        let dialogue = Dialogue {
            requests: ask::requests(others),
            answered: ask::answered,
        };
        let out = self.run(copilot, &args, |req| req.dialogue(dialogue).timeout(ASK_TIMEOUT))?;
        Ok(out.stdout)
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
        let harness = Harness::from_key("copilot").ok_or(RunError::NotFound)?;
        let _looking = self.place.gate.look(harness).ok_or(RunError::Updating)?;
        let copilot = self.ours(self.place.agents.locate(harness))?;
        // Its log goes with the run.
        let scratch = &self.place.scratch;
        std::fs::create_dir_all(scratch).map_err(|_| RunError::Failed)?;
        let said = self.ask(harness, &copilot, others);
        if let Err(err) = std::fs::remove_dir_all(scratch) {
            tracing::debug!(%err, "Copilot's log of a usage read stays until the next");
        }
        said
    }

    fn gh(&self, call: &GhCall) -> Result<Output, RunError> {
        let gh = self.ours(self.place.agents.locate_program("gh"))?;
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
    Copilot::new(Machine { place })
}
