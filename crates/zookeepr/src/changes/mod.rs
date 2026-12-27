//! `changes.list|diff|bases|stage`: what changed in a worktree, as git ([`View`]) compares it. `list` counts, `diff`
//! gives the lines, `stage` moves whole files into the index or out of it; no file of the worktree is ever written.

mod bases;
mod diff;
mod list;
pub mod parse;
pub mod patch;
mod stage;

use std::fs;
use std::io::Read;
use std::path::Path;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::files::{Against, ChangeGroup};

pub use bases::bases;
pub use diff::diff;
pub use list::{list, total};
pub use stage::stage;

use crate::files;
use crate::git::view::{View, succeeded};

/// The most files one comparison answers.
pub const MAX_CHANGES: usize = 5000;
/// Paths on one command line, in bytes: Windows takes 32,767 characters.
const ARGS: usize = 24 * 1024;

/// The commit `branch` names and where `HEAD` left it: the merge base, else the commit itself.
///
/// # Errors
/// `bad_request` for a name that is no commit.
pub(crate) fn base(view: &View<'_>, branch: &str) -> Result<String, ErrorBody> {
    let name = format!("{branch}^{{commit}}");
    let out = view.git(&["rev-parse", "--verify", "--quiet", "--end-of-options", &name])?;
    if out.code == Some(1) || out.code == Some(128) {
        return Err(ErrorBody::bad_request(format!("no branch or commit named {branch:?}"))
            .with_hint("`zookeepr changes bases` lists the branches"));
    }
    let (commit, _) = succeeded("rev-parse", out)?;
    let commit = commit.trim().to_owned();
    let out = view.git(&["merge-base", &commit, "HEAD"])?;
    // 1: nothing in common. 128: a branch without a commit.
    Ok(match out.code {
        Some(0) => out.stdout.trim().to_owned(),
        Some(1 | 128) => commit,
        _ => return Err(crate::git::resolve::exited("merge-base", &out)),
    })
}

/// One comparison and the group of what it finds.
struct Range {
    group: ChangeGroup,
    /// What git takes after its options: `--cached`, a commit, or nothing for the index against the files.
    args: Option<String>,
}

impl Range {
    fn of(view: &View<'_>, against: &Against) -> Result<Vec<Range>, ErrorBody> {
        let range = |group, args: Option<String>| Range { group, args };
        Ok(match against {
            Against::Commit => vec![
                range(ChangeGroup::Staged, Some("--cached".into())),
                range(ChangeGroup::Unstaged, None),
            ],
            Against::Branch(branch) => vec![range(ChangeGroup::Branch, Some(base(view, branch)?))],
            Against::Unknown(_) => return Err(unknown_against()),
        })
    }

    /// `head`, the range, `--`, `paths`.
    fn command<'a>(&'a self, head: &[&'a str], paths: &[&'a str]) -> Vec<&'a str> {
        let mut args = Vec::with_capacity(head.len() + paths.len() + 2);
        args.extend_from_slice(head);
        args.extend(self.args.as_deref());
        args.push("--");
        args.extend_from_slice(paths);
        args
    }
}

/// `paths` in runs short enough for a command line.
fn runs<'a, 'b>(mut paths: &'b [&'a str]) -> impl Iterator<Item = &'b [&'a str]> {
    std::iter::from_fn(move || {
        if paths.is_empty() {
            return None;
        }
        let mut len = 0;
        let fit = paths
            .iter()
            .take_while(|path| {
                len += path.len() + 3;
                len <= ARGS
            })
            .count();
        let (run, rest) = paths.split_at(fit.max(1));
        paths = rest;
        Some(run)
    })
}

/// The new files git does not know and does not ignore, `name` of a repository inside this one left out.
fn untracked(view: &View<'_>, paths: &[&str]) -> Result<(Vec<String>, bool), ErrorBody> {
    let mut args = vec!["ls-files", "-z", "--others", "--exclude-standard", "--"];
    args.extend_from_slice(paths);
    let (out, cut) = view.read(&args)?;
    let mut names: Vec<String> = out.split_terminator('\0').map(str::to_owned).collect();
    if cut {
        names.pop();
    }
    names.retain(|name| !name.ends_with('/'));
    Ok((names, cut))
}

/// What a new file holds.
enum New {
    /// A link's target, which git shows as its text.
    Link(String),
    /// Its beginning is in the buffer; `cut` when there is more.
    Text {
        cut: bool,
    },
    Binary,
    /// Gone, or no file.
    Nothing,
}

/// Reads the new file `rel` of the worktree into `bytes`, at most `cap` of it.
fn read_new(view: &View<'_>, rel: &str, cap: usize, bytes: &mut Vec<u8>) -> New {
    bytes.clear();
    let full = Path::new(view.root).join(rel);
    let Ok(own) = fs::symlink_metadata(&full) else {
        return New::Nothing;
    };
    if own.is_symlink() {
        return fs::read_link(&full).map_or(New::Nothing, |target| New::Link(target.to_string_lossy().into_owned()));
    }
    let Ok(Some((file, _))) = files::open(&full) else {
        return New::Nothing;
    };
    if file.take(cap as u64 + 1).read_to_end(bytes).is_err() {
        return New::Nothing;
    }
    if files::binary(bytes) {
        return New::Binary;
    }
    let cut = bytes.len() > cap;
    bytes.truncate(cap);
    New::Text { cut }
}

/// The lines of the new file `rel`, as `--numstat` would count them; `None` for a binary one and one over `cap`.
fn new_lines(view: &View<'_>, rel: &str, cap: usize, bytes: &mut Vec<u8>) -> Option<u32> {
    match read_new(view, rel, cap, bytes) {
        New::Link(_) => Some(1),
        New::Text { cut: false } => {
            let ends = bytes.iter().filter(|&&byte| byte == b'\n').count();
            let last = usize::from(bytes.last().is_some_and(|&byte| byte != b'\n'));
            u32::try_from(ends + last).ok()
        }
        New::Text { cut: true } | New::Binary | New::Nothing => None,
    }
}

/// A comparison only a newer build knows.
pub(crate) fn unknown_against() -> ErrorBody {
    ErrorBody::bad_request("this core cannot compare with that: it is older than the one asking")
}

/// `changes.diff` asked for a group that `against` has not.
fn wrong_group() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::BadRequest,
        "the group of a file is `branch` against a branch, else `staged` or `unstaged`",
    )
}
