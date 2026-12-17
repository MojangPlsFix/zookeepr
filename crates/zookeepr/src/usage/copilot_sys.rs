//! Copilot IO (M4.Q12): file reads, the `gh` spawn and the env-local search paths. IO shell: the rules live in
//! `copilot.rs`.

use std::io::Read;
use std::path::{Path, PathBuf};

use super::copilot::{Copilot, Files, GhCall, GhError, GhOutput, GhRunner, Paths};
use crate::exec::{ExecError, ExecRequest, run};

/// Config and cache files are tiny; anything bigger is not ours.
const MAX_FILE: u64 = 1024 * 1024;

struct StdFiles;

impl Files for StdFiles {
    fn read(&self, path: &Path) -> Option<String> {
        let mut text = String::new();
        std::fs::File::open(path)
            .ok()?
            .take(MAX_FILE)
            .read_to_string(&mut text)
            .ok()?;
        Some(text)
    }
}

struct ExecGh;

impl GhRunner for ExecGh {
    fn run(&self, call: &GhCall) -> Result<GhOutput, GhError> {
        let mut req = ExecRequest::new(call.argv.iter().cloned()).timeout(call.timeout);
        for key in call.unset_env {
            req = req.env_remove(*key);
        }
        match run(req) {
            Ok(out) => Ok(GhOutput {
                code: out.code,
                stdout: out.stdout,
                stderr: out.stderr,
            }),
            Err(ExecError::Spawn(_) | ExecError::NoProgram) => Err(GhError::NotFound),
            Err(ExecError::Timeout) => Err(GhError::Timeout),
            Err(e) => Err(GhError::Other(e.to_string())),
        }
    }
}

fn abs_var(key: &str) -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os(key)?);
    p.is_absolute().then_some(p)
}

/// The search paths for the Copilot root of this environment (`$COPILOT_HOME` or `~/.copilot`, or the isolated
/// `<h>/providers/copilot`). Outside isolation the CLI's XDG config and cache and `%LOCALAPPDATA%` are searched too.
fn paths(root: &Path, isolated: bool) -> Paths {
    let mut p = Paths {
        config: vec![root.join("config.json")],
        cache: vec![root.join("copilot-user-cache.json")],
    };
    if isolated {
        return p;
    }
    let home = abs_var(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    if cfg!(windows) {
        if let Some(local) = abs_var("LOCALAPPDATA") {
            p.cache.push(local.join("copilot").join("copilot-user-cache.json"));
        }
    } else {
        let config = abs_var("XDG_CONFIG_HOME").or_else(|| home.as_ref().map(|h| h.join(".config")));
        let cache = abs_var("XDG_CACHE_HOME").or_else(|| home.as_ref().map(|h| h.join(".cache")));
        if let Some(c) = config {
            p.config.push(c.join("copilot").join("config.json"));
        }
        if let Some(c) = cache {
            p.cache.push(c.join("copilot").join("copilot-user-cache.json"));
        }
    }
    p
}

/// The real Copilot provider for `root` (the layout's `providers.copilot`).
#[must_use]
pub fn provider(root: &Path, isolated: bool) -> Copilot {
    Copilot::new(paths(root, isolated), Box::new(StdFiles), Box::new(ExecGh))
}
