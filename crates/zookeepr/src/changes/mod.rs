//! `changes.list|diff|bases|stage`: what changed in a worktree, as git ([`View`]) compares it. `list` counts, `diff`
//! gives the lines, `stage` moves whole files into the index or out of it; no file of the worktree is ever written.

mod bases;
mod diff;
mod ends;
mod list;
pub mod parse;
pub mod part;
pub mod patch;
mod side;
mod stage;

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::Path;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::files::{Against, ChangeGroup};

use self::parse::{Raw, UNMERGED};

pub use bases::bases;
pub use diff::diff;
pub use list::{list, total};
pub use side::{Sides, content, file, renames};
pub use stage::{stage, stage_part};

use crate::files;
use crate::git::view::{DIFF, View, succeeded};

/// The most files one comparison answers.
pub const MAX_CHANGES: usize = 5000;
/// Paths on one command line, in bytes: Windows takes 32,767 characters.
const ARGS: usize = 24 * 1024;

/// The id of a tree with nothing in it, which git knows without having it.
fn empty_tree(view: &View<'_>) -> Result<&'static str, ErrorBody> {
    let (format, _) = view.read(&["rev-parse", "--show-object-format"])?;
    Ok(match format.trim() {
        "sha256" => "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321",
        _ => "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
    })
}

/// [`FileDiff::stamp`](zookeepr_proto::files::FileDiff::stamp) of a file git compared: none where lines of it cannot be
/// moved alone (unmerged, a link, a submodule). `content` is the id of the worktree's file where that is the new side
/// ([`content_ids`]): git has not read every such file, and an older one none.
fn stamp(record: &Raw<'_>, content: Option<&str>) -> Option<String> {
    let text = |mode: &str| matches!(mode, "000000" | "100644" | "100755");
    let new_id = content.unwrap_or(record.new_id);
    let read = new_id.bytes().any(|digit| digit != b'0') || record.new_mode == "000000";
    (record.status != UNMERGED && text(record.old_mode) && text(record.new_mode) && read)
        .then(|| format!("{}.{new_id}", record.old_id))
}

/// [`Change::content`](zookeepr_proto::files::Change::content) of a file with the id `old` before; `listed` and `mode` are
/// what git listed of it now, and `read` the id of the worktree's file where that is the new side ([`content_ids`]). None
/// for one that could not be read.
fn identity(old: &str, (listed, mode): (&str, &str), read: Option<&str>) -> Option<String> {
    let none = |id: &str| id.bytes().all(|digit| digit == b'0');
    let id = read.unwrap_or(listed);
    if none(id) && !none(mode) {
        return None;
    }
    // Enough of an id to tell two apart, and one `0` for no file, however long a hash is here.
    let short = |id: &str| {
        if none(id) {
            "0".to_owned()
        } else {
            id.chars().take(16).collect()
        }
    };
    // Of a file it does not know yet git told no mode.
    let mode = if none(old) { NEW[2] } else { mode };
    Some(format!("{}.{}.{mode}", short(old), short(id)))
}

/// The old id, the new one and the mode for [`identity`] of a file without an old side: one git does not know, and one that
/// is not merged, of which it names several and none is what is shown.
const NEW: [&str; 3] = ["0", "0", "new"];

/// The ids git would give the content of the worktree's files and links among `paths`, its filters applied.
fn content_ids<'a>(view: &View<'_>, paths: &[&'a str]) -> Result<HashMap<&'a str, String>, ErrorBody> {
    let mut ids = HashMap::new();
    let mut files = Vec::new();
    for &path in paths {
        let full = Path::new(view.root).join(path);
        let Ok(meta) = fs::symlink_metadata(&full) else {
            continue;
        };
        if meta.is_file() {
            files.push(path);
        } else if meta.is_symlink()
            && let Ok(target) = fs::read_link(&full)
        {
            let args = ["hash-object", "--stdin", "--no-filters"];
            let request = view
                .request(view.root, &[], &args)?
                .stdin(target.into_os_string().into_encoded_bytes());
            let (id, _) = succeeded("hash-object", view.call("hash-object", request)?)?;
            ids.insert(path, id.trim().to_owned());
        }
    }
    // As arguments: a list on stdin takes a name that begins with `"` for a quoted one and drops a CR at its end.
    for run in runs(&files) {
        let args: Vec<&str> = ["hash-object", "--"].into_iter().chain(run.iter().copied()).collect();
        let (found, _) = view.read(&args)?;
        ids.extend(run.iter().copied().zip(found.lines().map(str::to_owned)));
    }
    Ok(ids)
}

/// [`stamp`] of the new file git does not know whose content has the id `id`.
fn new_stamp(id: &str) -> String {
    format!("new.{id}")
}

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

/// One comparison and the group of what it finds. Where the files are read it is git's plumbing: `git diff` writes the
/// index to remember what it read, `--no-optional-locks` or not, and would take its lock from an agent's git.
struct Range {
    group: ChangeGroup,
    /// `diff-files` (the index against the files) or `diff-index` (a commit against them, `--cached` against the index).
    command: &'static str,
    cached: bool,
    /// The commit, none for the index.
    commit: Option<String>,
}

impl Range {
    fn of(view: &View<'_>, against: &Against) -> Result<Vec<Range>, ErrorBody> {
        Ok(match against {
            Against::Commit => vec![Range::staged(view)?, Range::unstaged()],
            Against::Branch(branch) => vec![Range::with(ChangeGroup::Branch, base(view, branch)?)],
            Against::Unknown(_) => return Err(unknown_against()),
        })
    }

    /// Whether it is a side of the index, whose lines can be moved into it or out of it.
    fn stages(&self) -> bool {
        self.cached || self.command == "diff-files"
    }

    /// The last commit against the index; a branch without one has the empty tree there.
    fn staged(view: &View<'_>) -> Result<Range, ErrorBody> {
        let head = view.git(&["rev-parse", "--verify", "--quiet", "HEAD"])?;
        let commit = if head.code == Some(0) {
            head.stdout.trim().to_owned()
        } else {
            empty_tree(view)?.to_owned()
        };
        Ok(Range {
            cached: true,
            ..Range::with(ChangeGroup::Staged, commit)
        })
    }

    fn unstaged() -> Range {
        Range {
            group: ChangeGroup::Unstaged,
            command: "diff-files",
            cached: false,
            commit: None,
        }
    }

    /// The files against `commit`.
    fn with(group: ChangeGroup, commit: String) -> Range {
        Range {
            group,
            command: "diff-index",
            cached: false,
            commit: Some(commit),
        }
    }

    /// The git command of this comparison with `options`, of `paths` or of all.
    fn command<'a>(&'a self, options: &[&'a str], paths: &[&'a str]) -> Vec<&'a str> {
        let mut args = Vec::with_capacity(DIFF.len() + options.len() + paths.len() + 3);
        args.push(self.command);
        args.extend_from_slice(&DIFF);
        args.extend_from_slice(options);
        // A file added with `git add -N` has nothing in the index yet: it is an unstaged one alone.
        if self.cached {
            args.extend(["--cached", "--ita-invisible-in-index"]);
        }
        args.extend(self.commit.as_deref());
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
