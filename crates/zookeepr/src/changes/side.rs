//! The text of one side of a changed file as its diff has it: what the lines of a note are read from.

use std::fs;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::files::{Against, ChangeGroup};

use super::{Range, base, parse, unknown_against};
use crate::files;
use crate::git::view::View;

/// The largest worktree file notes are placed in.
const MAX_FILE: u64 = 64 << 20;

/// What a group is compared with, asked of git once: `HEAD` or the branch's merge base.
pub struct Sides {
    range: Range,
}

impl Sides {
    /// # Errors
    /// `bad_request` for a branch group without a branch, or one git does not know.
    pub fn of(view: &View<'_>, group: ChangeGroup, against: &Against) -> Result<Sides, ErrorBody> {
        let range = match (group, against) {
            (ChangeGroup::Unstaged, _) => Range::unstaged(),
            (ChangeGroup::Staged, _) => Range::staged(view)?,
            (ChangeGroup::Branch, Against::Branch(branch)) => Range::with(group, base(view, branch)?),
            (ChangeGroup::Branch, Against::Commit) => {
                return Err(ErrorBody::bad_request("a note on branch changes names the branch"));
            }
            _ => return Err(unknown_against()),
        };
        Ok(Sides { range })
    }

    /// The commit the group is against, none for the index.
    #[must_use]
    pub fn commit(&self) -> Option<&str> {
        self.range.commit.as_deref()
    }
}

fn no_file(path: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::PathNotFound, format!("there is no file {path} on that side"))
}

fn blob(view: &View<'_>, rev: &str, path: &str) -> Result<String, ErrorBody> {
    let spec = format!("{rev}:{path}");
    match view.read(&["cat-file", "blob", &spec]) {
        Ok((text, _)) => Ok(text),
        Err(err) if err.code == ErrorCode::GitFailed => Err(no_file(path)),
        Err(err) => Err(err),
    }
}

/// The text of the new side of `path` (`old`: of the old one) in `sides`, and for the old side of a renamed file the
/// name it had. Bytes that are no UTF-8 are replaced, as in a diff.
///
/// # Errors
/// `path_not_found` when that side has no such file; git's.
pub fn content(view: &View<'_>, sides: &Sides, old: bool, path: &str) -> Result<(String, Option<String>), ErrorBody> {
    let range = &sides.range;
    if old {
        let (listing, _) = view.read(&range.command(&["--no-color", "--raw", "-z"], &[]))?;
        let records = parse::records(&listing).raw;
        let old_path = records
            .iter()
            .find(|record| record.path == path)
            .and_then(|record| record.old_path);
        let rev = match (range.group, sides.commit()) {
            (ChangeGroup::Unstaged, _) | (_, None) => "",
            (_, Some(commit)) => commit,
        };
        return Ok((blob(view, rev, old_path.unwrap_or(path))?, old_path.map(str::to_owned)));
    }
    if range.group == ChangeGroup::Staged {
        return Ok((blob(view, "", path)?, None));
    }
    let full = files::inside(view.root, path)?;
    if !fs::metadata(&full).is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_FILE) {
        return Err(no_file(path));
    }
    let bytes = fs::read(full).map_err(|_| no_file(path))?;
    Ok((String::from_utf8_lossy(&bytes).into_owned(), None))
}

/// Commits that are looked through for a rename.
const RENAMES_IN: &str = "50";

/// The files git calls renamed, old name and new, in the last commits and then in the index: the oldest first.
#[must_use]
pub fn renames(view: &View<'_>) -> Vec<(String, String)> {
    let read = |args: &[&str]| {
        let listing = view.read(args).map_or(String::new(), |(listing, _)| listing);
        let raw = parse::records(&listing).raw;
        let renamed = raw
            .iter()
            .filter_map(|record| Some((record.old_path?.to_owned(), record.path.to_owned())));
        renamed.collect::<Vec<_>>()
    };
    let options = [
        "--no-ext-diff",
        "--no-textconv",
        "-M",
        "--diff-filter=R",
        "--raw",
        "-z",
        "--no-color",
    ];
    let log = ["log", "-n", RENAMES_IN, "--format="];
    let mut found = read(&[&log[..], &options].concat());
    found.reverse();
    if let Ok(range) = Range::staged(view) {
        found.extend(read(&range.command(&["--no-color", "--raw", "-z"], &[])));
    }
    found
}
