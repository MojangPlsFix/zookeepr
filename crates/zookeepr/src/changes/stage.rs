//! `changes.stage`: whole files into the index (`git add -A`) or back out of it (`git reset`), or some lines of one
//! (`git apply --cached`, [`part`]). None writes a file of the worktree; another git holding the index is waited for once,
//! as for every change to a repository.

use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::files::{ChangeGroup, Part, STALE_DIFF};

use super::parse::{self, Raw, UNMERGED};
use super::part::{self, Refused, Way};
use super::{Range, content_ids, empty_tree, new_stamp, stamp, untracked};
use crate::exec::{ExecError, ExecOutput, ExecRequest};
use crate::files::path;
use crate::git::run::{GitIo, mutation};
use crate::git::view::{Run, View, succeeded};

struct Io<'a> {
    run: Run<'a>,
}

impl GitIo for Io<'_> {
    fn run(&mut self, req: ExecRequest) -> Result<ExecOutput, ExecError> {
        (self.run)(req)
    }

    fn pause(&mut self, wait: Duration) {
        std::thread::sleep(wait);
    }
}

/// Whether `asked`, a file or a folder, is or holds `path`.
fn covers(asked: &str, path: &str) -> bool {
    path.strip_prefix(asked)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// What to give git for `asked`: the changes `waiting` on the side to be moved, both names of a renamed file. A path
/// that only has one in `moved`, the side it goes to, needs nothing.
///
/// # Errors
/// `bad_request` for a path with no change on either side.
fn pick<'a>(
    asked: &[&str],
    waiting: &[(&'a str, Option<&'a str>)],
    moved: &[(&str, Option<&str>)],
) -> Result<Vec<&'a str>, ErrorBody> {
    let mut picked = Vec::new();
    for &path in asked {
        let is = |&(new, old): &(&str, Option<&str>)| covers(path, new) || old.is_some_and(|old| covers(path, old));
        let before = picked.len();
        for &(new, old) in waiting.iter().filter(|change| is(change)) {
            picked.push(new);
            picked.extend(old);
        }
        if picked.len() == before && !moved.iter().any(is) {
            return Err(ErrorBody::bad_request(format!("nothing changed at {path:?}"))
                .with_hint("`zookeepr changes list` shows the changed files"));
        }
    }
    picked.sort_unstable();
    picked.dedup();
    Ok(picked)
}

fn sides<'a>(raw: &[Raw<'a>]) -> Vec<(&'a str, Option<&'a str>)> {
    raw.iter().map(|record| (record.path, record.old_path)).collect()
}

/// Stages (`stage`) or unstages `paths`, files or folders.
///
/// # Errors
/// git's, or `bad_request` for a path out of the worktree or without a change.
pub fn stage(view: &View<'_>, paths: &[String], stage: bool) -> Result<(), ErrorBody> {
    let mut asked = Vec::with_capacity(paths.len());
    for path in paths {
        let path = path.strip_suffix('/').unwrap_or(path);
        asked.push(path::below(cfg!(windows), path)?);
    }
    let options = ["--no-color", "--raw", "-z"];
    let (index, _) = view.read(&Range::staged(view)?.command(&options, &[]))?;
    let (files, _) = view.read(&Range::unstaged().command(&options, &[]))?;
    let (new, _) = untracked(view, &[])?;
    let index = parse::records(&index).raw;
    let files = parse::records(&files).raw;
    let mut unstaged = sides(&files);
    unstaged.extend(new.iter().map(|path| (path.as_str(), None)));
    // `git add` would record the conflict markers as the file, `git reset` would drop the sides of the merge.
    let conflicted = files
        .iter()
        .chain(&index)
        .find(|record| record.status == UNMERGED && asked.iter().any(|asked| covers(asked, record.path)));
    if let Some(record) = conflicted {
        return Err(ErrorBody::new(
            ErrorCode::Conflict,
            format!(
                "{} is unmerged: this would take its conflict markers for resolved; resolve it, then `git add` it",
                record.path
            ),
        ));
    }
    // An unmerged path is in no commit's way out: there is nothing of it to take back.
    let staged: Vec<_> = sides(
        &index
            .iter()
            .filter(|record| record.status != UNMERGED)
            .cloned()
            .collect::<Vec<_>>(),
    );
    let (picked, args): (_, &[&str]) = if stage {
        (pick(&asked, &unstaged, &staged)?, &["add", "-A"])
    } else {
        (pick(&asked, &staged, &unstaged)?, &["reset", "-q"])
    };
    if picked.is_empty() {
        return Ok(());
    }
    // On stdin: many files are too long for a command line.
    let mut names = Vec::new();
    for path in picked {
        names.extend_from_slice(path.as_bytes());
        names.push(0);
    }
    let args = [args, &["--pathspec-from-file=-", "--pathspec-file-nul"]].concat();
    let request = view.request(view.root, &[], &args)?.stdin(names);
    let what = args[0];
    let out = mutation(&mut Io { run: view.run }, request).map_err(|err| crate::git::resolve::failure(what, &err))?;
    succeeded(what, out).map(drop)
}

/// The file is not what the diff of the part showed.
fn stale() -> ErrorBody {
    ErrorBody::new(ErrorCode::Conflict, "the file changed since this diff; read it again").with_detail(STALE_DIFF)
}

fn refused(why: Refused) -> ErrorBody {
    ErrorBody::bad_request(match why {
        Refused::Nothing => "these lines have no change to move",
        Refused::Hidden => {
            "spacing or line endings differ here too, which this view does not show: take the whole file"
        }
        Refused::Whole => "this file has no lines to take one by one: take the whole file",
    })
}

/// Whether `patch` is of the two contents `stamp` names: the file can change between the look at it and git's diff.
fn made_of(patch: &[u8], stamp: &str) -> bool {
    let Some((old, new)) = stamp.split_once('.') else {
        return false;
    };
    let ids = if old == "new" {
        format!("..{new}")
    } else {
        format!(" {old}..{new}")
    };
    patch
        .split(|&b| b == b'\n')
        .filter_map(|line| line.strip_prefix(b"index"))
        .any(|line| line.windows(ids.len()).any(|at| at == ids.as_bytes()))
}

/// git's patch of the `paths` of `range`, in its bytes, with `flags`.
fn patch_of(
    view: &View<'_>,
    range: &Range,
    flags: &[&str],
    paths: &[&str],
    index: Option<&Path>,
) -> Result<Vec<u8>, ErrorBody> {
    let mut options = vec![
        "--no-color",
        "-p",
        "-U3",
        "--inter-hunk-context=0",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--full-index",
    ];
    options.extend_from_slice(flags);
    let mut request = view
        .request(view.root, &[], &range.command(&options, paths))?
        .keep_bytes();
    if let Some(index) = index {
        request = request.env("GIT_INDEX_FILE", index.to_string_lossy());
    }
    let out = view.call("diff", request)?;
    let cut = out.stdout_truncated;
    let bytes = if out.code == Some(0) && !cut {
        out.bytes
    } else if cut {
        return Err(refused(Refused::Whole));
    } else {
        return Err(crate::git::resolve::exited("diff", &out));
    };
    Ok(bytes)
}

/// git's patch that adds the whole of the new file `path`, as `git add` would take it: through an index of its own.
fn patch_of_new(view: &View<'_>, path: &str) -> Result<Vec<u8>, ErrorBody> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    // In the repository's own folder: a name in the shared temporary folder can be taken by another user.
    let (git_dir, _) = view.read(&["rev-parse", "--absolute-git-dir"])?;
    let index = Path::new(git_dir.trim_end_matches(['\n', '\r'])).join(format!(
        "zookeepr-index-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let made = (|| {
        let request = view.request(view.root, &[], &["add", "--", path])?;
        let request = request.env("GIT_INDEX_FILE", index.to_string_lossy());
        succeeded("add", view.call("add", request)?)?;
        let empty = Range {
            cached: true,
            ..Range::with(ChangeGroup::Unstaged, empty_tree(view)?.to_owned())
        };
        patch_of(view, &empty, &[], &[path], Some(&index))
    })();
    // whose-path: made here, in the repository's own folder.
    let _ = std::fs::remove_file(&index);
    made
}

/// Moves the lines of `part` of the file `path` into the index (`stage`) or out of it, by `git apply --cached` with a
/// patch made from a fresh diff; the file on disk is not touched.
///
/// # Errors
/// git's; `conflict` with [`STALE_DIFF`] when the file changed since the diff of `part`; `bad_request` for lines that
/// cannot be taken alone.
pub fn stage_part(view: &View<'_>, path: &str, part: &Part, stage: bool) -> Result<(), ErrorBody> {
    let path = path::below(cfg!(windows), path)?;
    let range = if stage { Range::unstaged() } else { Range::staged(view)? };
    // The whole list: a renamed file's old name is needed.
    let options = ["--no-color", "--raw", "-z"];
    let (listing, _) = view.read(&range.command(&options, &[]))?;
    let records = parse::records(&listing).raw;
    let record = records.iter().find(|record| record.path == path);
    let (now, truth, shown) = if let Some(record) = record {
        let worktree = if stage && record.status != b'D' {
            &[path][..]
        } else {
            &[]
        };
        let ids = content_ids(view, worktree)?;
        let Some(now) = stamp(record, ids.get(path).map(String::as_str)) else {
            return Err(refused(Refused::Whole));
        };
        if now != part.stamp {
            return Err(stale());
        }
        let paths: Vec<&str> = std::iter::once(path).chain(record.old_path).collect();
        let truth = patch_of(view, &range, &[], &paths, None)?;
        let mut flags = vec!["--ignore-cr-at-eol"];
        if part.ignore_spacing {
            flags.push("-w");
        }
        (now, truth, Some(patch_of(view, &range, &flags, &paths, None)?))
    } else {
        // A new file git does not know has no old side to differ from.
        if !stage || !untracked(view, &[path])?.0.iter().any(|name| name == path) {
            return Err(stale());
        }
        // Not git's own look at the path: it opens what a link leads to.
        let id = content_ids(view, &[path])?.remove(path).ok_or_else(stale)?;
        (new_stamp(&id), patch_of_new(view, path)?, None)
    };
    if now != part.stamp || !made_of(&truth, &now) {
        return Err(stale());
    }
    let way = if stage { Way::Stage } else { Way::Unstage };
    let patch = part::build(&truth, shown.as_deref().unwrap_or(&truth), &part.blocks, way).map_err(refused)?;
    let mut args = vec!["apply", "--cached", "--whitespace=nowarn"];
    args.extend((!stage).then_some("--reverse"));
    args.push("-");
    let request = view
        .request(view.root, &["apply.ignoreWhitespace=no"], &args)?
        .stdin(patch);
    let out =
        mutation(&mut Io { run: view.run }, request).map_err(|err| crate::git::resolve::failure("apply", &err))?;
    // The index moved between the diff and here.
    if out.code != Some(0) && out.stderr.contains("patch does not apply") {
        return Err(stale());
    }
    succeeded("apply", out).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_of_other_contents_than_the_stamp_is_outdated() {
        let patch = b"diff --git a/f b/f\nindex aaa..bbb 100644\n--- a/f\n+++ b/f\n+index aaa..ccc\n";
        assert!(made_of(patch, "aaa.bbb"));
        assert!(made_of(patch, "new.bbb"));
        for other in ["aaa.ccc", "ddd.bbb", "new.ccc", "aaa"] {
            assert!(!made_of(patch, other), "{other}");
        }
    }

    /// A renamed file takes its old name along, a folder its files, and a path without a change is a mistake.
    #[test]
    fn what_git_is_given() {
        let waiting = [
            ("new.rs", Some("old.rs")),
            ("src/a", None),
            ("src/b", None),
            ("srcx", None),
        ];
        let done = [("done", None)];
        let pick = |asked: &[&str]| pick(asked, &waiting, &done);
        assert_eq!(pick(&["new.rs"]).unwrap(), ["new.rs", "old.rs"]);
        assert_eq!(pick(&["src", "src/a"]).unwrap(), ["src/a", "src/b"]);
        assert_eq!(pick(&["done"]).unwrap(), Vec::<&str>::new(), "already there");
        assert!(pick(&["src/a", "nothing"]).is_err());
        assert!(pick(&["sr"]).is_err());
    }
}
