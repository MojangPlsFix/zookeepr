//! `changes.stage`: whole files into the index (`git add -A`) or back out of it (`git reset`). Neither writes a file of
//! the worktree; another git holding the index is waited for once, as for every change to a repository.

use std::time::Duration;

use zookeepr_proto::error::ErrorBody;

use super::parse::{self, Raw, UNMERGED};
use super::untracked;
use crate::exec::{ExecError, ExecOutput, ExecRequest};
use crate::files::path;
use crate::git::run::{GitIo, mutation};
use crate::git::view::{DIFF, Run, View, succeeded};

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
    let mut head = DIFF.to_vec();
    head.extend(["--no-color", "--raw", "-z"]);
    let (index, _) = view.read(&[head.as_slice(), &["--cached", "--"]].concat())?;
    let (files, _) = view.read(&[head.as_slice(), &["--"]].concat())?;
    let (new, _) = untracked(view, &[])?;
    let index = parse::records(&index).raw;
    let files = parse::records(&files).raw;
    let mut unstaged = sides(&files);
    unstaged.extend(new.iter().map(|path| (path.as_str(), None)));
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

#[cfg(test)]
mod tests {
    use super::*;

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
