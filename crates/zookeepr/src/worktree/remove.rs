//! `worktree remove` (M2.P6; D35; PLAN §Remove flow, "Git command table" G3, G12–G15): refuse the main checkout,
//! a locked worktree and the caller's own (even with `--force`), and a dirty one without `--force`; warn about
//! commits on no remote; once those pass, refuse a worktree whose agent works or waits unless `stop_busy`, else
//! close the worktree's terminals and wait at most 10 s for them to exit (a survivor stops the removal before git
//! runs); `git worktree remove`; keep the branch unless `--delete-branch`, and then delete
//! it only with the safe `-d`, never the default branch. A directory git could not delete is reported, never
//! retried or deleted. Runs under the project's mutation lock, which the caller holds. Pure over the injected
//! [`GitIo`], path probe and terminal closer.

use std::time::Duration;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::worktree::{BranchKept, WorktreeRemove};

use super::{branch_of, listing};
use crate::git::porcelain::Worktree;
use crate::git::resolve;
use crate::git::run::{self, GitIo};
use crate::git::script;
use crate::model::{PathStyle, normalize};

/// G12's timeout.
pub const DIRTY_TIMEOUT: Duration = Duration::from_secs(30);
/// G13's timeout.
pub const UNPUSHED_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the worktree's terminals get to exit.
pub const EXIT_WAIT: Duration = Duration::from_secs(10);
/// G14's timeout.
pub const REMOVE_TIMEOUT: Duration = Duration::from_secs(600);
/// G15's timeout.
pub const BRANCH_TIMEOUT: Duration = Duration::from_secs(10);

/// The worktree to remove, as the model knows it.
#[derive(Clone, Copy, Debug)]
pub struct Target<'a> {
    /// The project's main checkout.
    pub root: &'a str,
    /// The worktree's path, normalised in `style`.
    pub path: &'a str,
    pub style: PathStyle,
    /// The project's default branch, never deleted (R11).
    pub default_branch: Option<&'a str>,
    /// The caller runs inside the worktree: its terminal belongs to it, or its cwd is under it.
    pub caller_inside: bool,
}

/// What `worktree remove` did, apart from the terminals the caller closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removed {
    pub branch: Option<String>,
    pub branch_deleted: bool,
    pub branch_kept_reason: Option<BranchKept>,
    pub warnings: Vec<String>,
    pub leftover_path: Option<String>,
    /// G3 after the removal, when it succeeded.
    pub listing: Option<Vec<Worktree>>,
}

/// Uncommitted changes by the acceptance definition of dirty (ignored files never count).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dirt {
    pub staged: u32,
    pub unstaged: u32,
    pub untracked: u32,
    pub conflicted: u32,
}

impl Dirt {
    #[must_use]
    pub fn is_dirty(self) -> bool {
        self.staged + self.unstaged + self.untracked + self.conflicted > 0
    }
}

/// Counts G12 output (`status --porcelain -z`): `XY path` records, a rename or copy followed by its source.
#[must_use]
pub fn dirt(out: &[u8]) -> Dirt {
    let mut d = Dirt::default();
    let mut fields = out.split(|&b| b == 0);
    while let Some(f) = fields.next() {
        let [x, y, b' ', ..] = *f else { continue };
        match (x, y) {
            (b'?', b'?') => d.untracked += 1,
            (b'!', b'!') => {}
            (b'D', b'D') | (b'A', b'U') | (b'U', b'D') | (b'U', b'A') | (b'D', b'U') | (b'A', b'A') | (b'U', b'U') => {
                d.conflicted += 1;
            }
            _ => {
                d.staged += u32::from(x != b' ');
                d.unstaged += u32::from(y != b' ');
                if matches!(x, b'R' | b'C') {
                    fields.next();
                }
            }
        }
    }
    d
}

fn is(style: PathStyle, listed: &str, path: &str) -> bool {
    normalize(style, listed).is_ok_and(|p| p == path)
}

/// The guards that hold even with `--force`, in PLAN order.
fn guard(target: &Target<'_>, listing: &[Worktree]) -> Result<Worktree, ErrorBody> {
    let at = listing
        .iter()
        .position(|w| !w.bare && is(target.style, &w.path, target.path))
        .ok_or_else(|| {
            ErrorBody::new(
                ErrorCode::WorktreeNotFound,
                format!("git does not list a worktree at {}", target.path),
            )
        })?;
    let w = &listing[at];
    if at == 0 {
        return Err(ErrorBody::new(
            ErrorCode::IsMainWorktree,
            format!("{} is the main checkout", target.path),
        ));
    }
    if let Some(reason) = &w.locked {
        let why = if reason.is_empty() {
            String::new()
        } else {
            format!(" ({reason})")
        };
        return Err(ErrorBody::new(
            ErrorCode::LockedWorktree,
            format!("{} is locked{why}", target.path),
        ));
    }
    if target.caller_inside {
        return Err(ErrorBody::new(
            ErrorCode::CallerInside,
            format!("{} is the worktree this command runs in", target.path),
        ));
    }
    Ok(w.clone())
}

/// G12 in the worktree; dirty is `dirty_worktree` with its counts.
fn clean(io: &mut impl GitIo, path: &str) -> Result<(), ErrorBody> {
    let req = script::git(path, &["--no-optional-locks", "status", "--porcelain", "-z"]).timeout(DIRTY_TIMEOUT);
    let out = io.run(req).map_err(|e| resolve::failure("status", &e))?;
    if out.code != Some(0) {
        return Err(resolve::exited("status", &out));
    }
    let d = dirt(out.stdout.as_bytes());
    if !d.is_dirty() {
        return Ok(());
    }
    Err(ErrorBody::new(
        ErrorCode::DirtyWorktree,
        format!(
            "{path} has uncommitted changes: {} staged, {} unstaged, {} untracked, {} conflicted",
            d.staged, d.unstaged, d.untracked, d.conflicted
        ),
    )
    .with_hint("commit or stash them, or pass --force to discard them"))
}

/// G13: a warning when the worktree's commits are on no remote (the branch is kept, so it never blocks).
fn unpushed(io: &mut impl GitIo, path: &str, branch: Option<&str>) -> Option<String> {
    let req = script::git(path, &["rev-list", "--count", "HEAD", "--not", "--remotes"]).timeout(UNPUSHED_TIMEOUT);
    let out = io.run(req).ok().filter(|out| out.code == Some(0))?;
    let n: u64 = out.stdout.trim().parse().ok().filter(|n| *n > 0)?;
    let commits = if n == 1 { "commit" } else { "commits" };
    Some(match branch {
        Some(b) => format!("{b} has {n} {commits} on no remote; the branch is kept"),
        None => format!("the detached HEAD has {n} {commits} on no remote"),
    })
}

/// G15 when asked for: never the default branch, only `-d`.
fn delete_branch(io: &mut impl GitIo, target: &Target<'_>, branch: &str) -> (bool, Option<BranchKept>) {
    if target.default_branch == Some(branch) {
        return (false, Some(BranchKept::DefaultBranch));
    }
    let req = script::git(target.root, &["branch", "-d", branch]).timeout(BRANCH_TIMEOUT);
    match run::mutation(io, req) {
        Ok(out) if out.code == Some(0) => (true, None),
        _ => (false, Some(BranchKept::NotMerged)),
    }
}

/// Runs the remove flow; `close`, called only once git's guards pass, checks the worktree's terminals (`busy`
/// refuses), ends them and reports whether every program exited within the wait it is given. The caller holds the
/// project's mutation lock.
pub fn remove(
    io: &mut impl GitIo,
    exists: impl Fn(&str) -> bool,
    target: Target<'_>,
    ask: &WorktreeRemove,
    close: impl FnOnce(Duration) -> Result<bool, ErrorBody>,
) -> Result<Removed, ErrorBody> {
    let w = guard(&target, &listing(io, target.root)?)?;
    if !ask.force {
        clean(io, &w.path)?;
    }
    let branch = branch_of(&w).map(str::to_owned);
    let mut warnings: Vec<String> = unpushed(io, &w.path, branch.as_deref()).into_iter().collect();
    if !close(EXIT_WAIT)? {
        return Err(ErrorBody::new(
            ErrorCode::Timeout,
            format!(
                "the terminals in {} did not exit within {} s; nothing was removed",
                target.path,
                EXIT_WAIT.as_secs()
            ),
        ));
    }
    let mut args = vec!["worktree", "remove"];
    if ask.force {
        args.push("--force");
    }
    args.push(&w.path);
    let removed = run::mutation(io, script::git(target.root, &args).timeout(REMOVE_TIMEOUT));
    let after = listing(io, target.root);
    let gone = after
        .as_ref()
        .is_ok_and(|l| !l.iter().any(|x| is(target.style, &x.path, target.path)));
    match removed {
        Ok(out) if out.code == Some(0) => {}
        _ if gone => {}
        Ok(out) => return Err(resolve::exited("worktree remove", &out)),
        Err(e) => return Err(resolve::failure("worktree remove", &e)),
    }
    let (branch_deleted, branch_kept_reason) = match &branch {
        Some(b) if ask.delete_branch => delete_branch(io, &target, b),
        _ => (false, None),
    };
    // Git deletes only a merged branch, so nothing of it is lost and nothing was kept.
    if branch_deleted {
        warnings.clear();
    }
    Ok(Removed {
        branch,
        branch_deleted,
        branch_kept_reason,
        warnings,
        leftover_path: exists(target.path).then(|| target.path.to_owned()),
        listing: after.ok(),
    })
}

#[cfg(test)]
#[path = "remove_tests.rs"]
mod tests;
