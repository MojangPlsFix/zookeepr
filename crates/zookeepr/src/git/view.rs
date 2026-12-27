//! git as `files.*` and `changes.*` ask it: nothing a repository's configuration names is started for it (no file
//! monitor, hook, external diff or text conversion; a `clean` filter runs, as in the status refresh), and no setting of
//! it changes what is printed. The options of a `diff` that do the same are [`DIFF`].

use std::time::Instant;

use zookeepr_proto::error::{ErrorBody, ErrorCode};

use super::resolve;
use super::script::{GIT_ENV, STEP_TIMEOUT};
use crate::exec::{ExecError, ExecOutput, ExecRequest};

/// Runs one command and waits for it: the git the core found.
pub type Run<'a> = &'a (dyn Fn(ExecRequest) -> Result<ExecOutput, ExecError> + Sync);

/// Output kept of one call.
pub const MAX_OUTPUT: usize = 8 * 1024 * 1024;

/// Every `diff`: no program of the repository's, its own order of the files, submodules as one line.
pub const DIFF: [&str; 6] = [
    "diff",
    "--no-ext-diff",
    "--no-textconv",
    "-O/dev/null",
    "--submodule=short",
    "-M",
];

/// Settings forced over the repository's and the user's, for git and every git it starts itself.
const CONFIG: [&str; 7] = [
    "core.longpaths=true",
    "core.fsmonitor=false",
    "core.hooksPath=/dev/null",
    "diff.autoRefreshIndex=true",
    "diff.relative=false",
    "diff.suppressBlankEmpty=false",
    "submodule.recurse=false",
];

/// Variables that would change what a `diff` prints.
const REMOVED: [&str; 2] = ["GIT_DIFF_OPTS", "GIT_EXTERNAL_DIFF"];

/// git for one request about one worktree.
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub run: Run<'a>,
    /// The worktree's root.
    pub root: &'a str,
    /// No call runs past this.
    pub until: Instant,
}

impl View<'_> {
    /// `git -c … -C <dir> <args…>`, with `config` set on top; paths among `args` are taken literally.
    ///
    /// # Errors
    /// The request's time is up.
    pub fn request(&self, dir: &str, config: &[&str], args: &[&str]) -> Result<ExecRequest, ErrorBody> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorBody::new(ErrorCode::GitFailed, "git took too long, try again"));
        }
        let mut argv = vec!["git"];
        for setting in CONFIG.iter().chain(config) {
            argv.extend(["-c", setting]);
        }
        argv.extend(["-C", dir, "--no-optional-locks"]);
        // `check-ignore` takes names, not pathspecs, and refuses the option.
        if args.first() != Some(&"check-ignore") {
            argv.push("--literal-pathspecs");
        }
        argv.extend_from_slice(args);
        let mut req = ExecRequest::new(argv)
            .timeout(left.min(STEP_TIMEOUT))
            .max_output(MAX_OUTPUT);
        for (key, value) in GIT_ENV {
            req = req.env(key, value);
        }
        for key in REMOVED {
            req = req.env_remove(key);
        }
        Ok(req)
    }

    /// Runs `req`, whose command `what` names in an error.
    ///
    /// # Errors
    /// git could not be run or took too long; a failure of git's own is in the output.
    pub fn call(&self, what: &str, req: ExecRequest) -> Result<ExecOutput, ErrorBody> {
        (self.run)(req).map_err(|err| resolve::failure(what, &err))
    }

    /// Runs `args` at the root; a failure of git's own is in the output.
    ///
    /// # Errors
    /// As [`View::call`].
    pub fn git(&self, args: &[&str]) -> Result<ExecOutput, ErrorBody> {
        self.call(args.first().unwrap_or(&""), self.request(self.root, &[], args)?)
    }

    /// The output of `args`, which must succeed, and whether only its beginning is there.
    ///
    /// # Errors
    /// As [`View::call`], or `git_failed`.
    pub fn read(&self, args: &[&str]) -> Result<(String, bool), ErrorBody> {
        succeeded(args.first().unwrap_or(&""), self.git(args)?)
    }
}

/// The output of a call that must have succeeded, without the runner's note about what it cut off.
///
/// # Errors
/// `git_failed` with what git said.
pub fn succeeded(what: &str, out: ExecOutput) -> Result<(String, bool), ErrorBody> {
    if out.code != Some(0) {
        return Err(resolve::exited(what, &out));
    }
    let mut text = out.stdout;
    if out.stdout_truncated
        && let Some(note) = text.rfind("\n[truncated: ")
    {
        text.truncate(note);
    }
    Ok((text, out.stdout_truncated))
}
