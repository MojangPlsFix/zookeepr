//! What a repository can hold that a list, a diff or a stage trips over: names git would read otherwise, a FIFO where a
//! file was, a mode or a final newline that is the whole change, a file only announced to the index, a stopped merge.

mod view_repo;

use std::fs;

use view_repo::Repo;
use zookeepr::changes;
use zookeepr::git::view::View;
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::files::{
    Against, Block, Change, ChangeGroup, ChangeId, ChangesDiff, FileDiff, LineKind, Only, Part,
};

use ChangeGroup::{Staged, Unstaged};

#[track_caller]
fn listed(repo: &Repo) -> Vec<Change> {
    changes::list(&repo.view(), &Against::Commit, false, &[]).unwrap().files
}

#[track_caller]
fn diffs(repo: &Repo, files: &[(ChangeGroup, &str)]) -> Vec<FileDiff> {
    let params = ChangesDiff {
        worktree: String::new(),
        against: Against::Commit,
        ignore_spacing: false,
        files: files
            .iter()
            .map(|&(group, path)| ChangeId {
                group,
                path: path.into(),
            })
            .collect(),
        context: None,
    };
    changes::diff(&repo.view(), &params).unwrap()
}

/// Every changed line of `diff`.
fn all(diff: &FileDiff) -> Part {
    let mut blocks = Vec::new();
    for hunk in &diff.hunks {
        let (mut old, mut new) = (hunk.old_start, hunk.new_start);
        for line in &hunk.lines {
            match line.kind {
                LineKind::Removed => blocks.push(Block {
                    old: Some((old, old)),
                    new: None,
                }),
                LineKind::Added => blocks.push(Block {
                    old: None,
                    new: Some((new, new)),
                }),
                LineKind::Same => {}
            }
            old += u32::from(line.kind != LineKind::Added);
            new += u32::from(line.kind != LineKind::Removed);
        }
    }
    Part {
        stamp: diff.stamp.clone().expect("a stamp"),
        ignore_spacing: false,
        blocks,
    }
}

/// git takes a name that begins with a quote for a quoted one on stdin, and drops a CR at a line's end.
#[cfg(unix)]
#[test]
fn a_name_git_would_read_otherwise_breaks_no_diff() {
    let repo = Repo::with(&[("cr\r", "a\n"), ("q", "other\n")]);
    repo.write("cr\r", "b\n");
    repo.write("\"x", "new\n");
    repo.write("\"q\"", "new\n");
    let found = diffs(&repo, &[(Unstaged, "cr\r"), (Unstaged, "\"x"), (Unstaged, "\"q\"")]);
    assert!(found.iter().all(|diff| !diff.hunks.is_empty() && diff.stamp.is_some()));
    // The stamp is of this file, not of `q`: a change of it is noticed.
    let seen = all(&found[2]);
    repo.write("\"q\"", "newer\n");
    assert!(changes::stage_part(&repo.view(), "\"q\"", &seen, true).is_err());
}

#[test]
fn a_final_newline_alone_is_named_shown_and_staged() {
    let repo = Repo::with(&[("gone", "a\nb\n"), ("came", "a\nb")]);
    repo.write("gone", "a\nb");
    repo.write("came", "a\nb\n");
    let files = listed(&repo);
    assert_eq!(files.len(), 2);
    for file in &files {
        assert_eq!(
            (file.only, file.endings, file.added),
            (Some(Only::Newline), None, Some(0)),
            "{file:?}"
        );
    }
    for path in ["gone", "came"] {
        let diff = diffs(&repo, &[(Unstaged, path)]).remove(0);
        assert_eq!(diff.hunks.len(), 1, "{path}");
        changes::stage_part(&repo.view(), path, &all(&diff), true).unwrap();
    }
    assert_eq!(repo.bytes(&["cat-file", "blob", ":gone"]), b"a\nb");
    assert_eq!(repo.bytes(&["cat-file", "blob", ":came"]), b"a\nb\n");
    let diff = diffs(&repo, &[(Staged, "gone")]).remove(0);
    changes::stage_part(&repo.view(), "gone", &all(&diff), false).unwrap();
    assert_eq!(repo.bytes(&["cat-file", "blob", ":gone"]), b"a\nb\n");
}

#[cfg(unix)]
#[test]
fn a_mode_alone_is_named() {
    use std::os::unix::fs::PermissionsExt;
    let repo = Repo::with(&[("run", "a\n")]);
    fs::set_permissions(repo.path("run"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(listed(&repo)[0].only, Some(Only::Mode));
    repo.write("run", "b\n");
    assert_eq!(listed(&repo)[0].only, None, "and a line");
}

#[cfg(unix)]
#[test]
fn a_fifo_in_a_files_place_fails_nothing() {
    let repo = Repo::with(&[("pipe", "a\n"), ("f", "a\n")]);
    repo.write("f", "b\n");
    fs::remove_file(repo.path("pipe")).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(repo.path("pipe"))
        .status()
        .unwrap();
    assert!(made.success());
    let files = listed(&repo);
    let rows: Vec<_> = files.iter().map(|file| (file.path.as_str(), file.kind)).collect();
    assert_eq!(
        rows,
        [
            ("f", zookeepr_proto::files::ChangeKind::Modified),
            ("pipe", zookeepr_proto::files::ChangeKind::Changed)
        ]
    );
    let found = diffs(&repo, &[(Unstaged, "pipe"), (Unstaged, "f")]);
    assert!(found[0].hunks.is_empty() && !found[1].hunks.is_empty());
    changes::stage(&repo.view(), &["f".into()], true).unwrap();
}

#[test]
fn a_file_only_announced_to_the_index_is_one_new_file() {
    let repo = Repo::with(&[("f", "a\n")]);
    repo.write("later", "1\n2\n");
    repo.git(&["add", "-N", "later"]);
    let files = listed(&repo);
    let rows: Vec<_> = files
        .iter()
        .map(|file| (file.group, file.path.as_str(), file.added))
        .collect();
    assert_eq!(rows, [(Unstaged, "later", Some(2))]);
}

/// Staging it would record the markers as the resolution, unstaging it would forget the two sides.
#[test]
fn an_unmerged_file_is_not_staged() {
    let repo = Repo::with(&[("c", "base\n")]);
    repo.git(&["switch", "-qc", "other"]);
    repo.write("c", "theirs\n");
    repo.commit("theirs");
    repo.git(&["switch", "-q", "main"]);
    repo.write("c", "ours\n");
    repo.commit("ours");
    assert!(!repo.try_git(&["merge", "other"]));
    for (stage, path) in [(true, "c"), (false, "c")] {
        let err = changes::stage(&repo.view(), &[path.into()], stage).unwrap_err();
        assert_eq!(err.code, ErrorCode::Conflict, "{}", err.message);
    }
    assert!(!repo.git(&["ls-files", "-u"]).is_empty());
}

/// The temporary index of a new file lies in the repository's own folder, where no other user can put something.
#[test]
fn a_new_files_temporary_index_is_in_the_git_folder() {
    let repo = Repo::with(&[("f", "a\n")]);
    repo.write("new", "1\n2\n");
    let diff = diffs(&repo, &[(Unstaged, "new")]).remove(0);
    let view = repo.view();
    let used = std::sync::Mutex::new(Vec::new());
    let run = |request: zookeepr::exec::ExecRequest| {
        let index = request.env.iter().find(|(name, _)| name == "GIT_INDEX_FILE");
        used.lock().unwrap().extend(index.map(|(_, path)| path.to_string()));
        (view.run)(request)
    };
    let spy = View { run: &run, ..view };
    changes::stage_part(&spy, "new", &all(&diff), true).unwrap();
    let used = used.into_inner().unwrap();
    let git_dir = fs::canonicalize(repo.path(".git")).unwrap();
    assert!(!used.is_empty());
    for index in used {
        let index = std::path::Path::new(&index);
        assert_eq!(fs::canonicalize(index.parent().unwrap()).unwrap(), git_dir, "{index:?}");
        assert!(!index.exists(), "left behind");
    }
}
