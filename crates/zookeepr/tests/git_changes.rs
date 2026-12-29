//! `changes.list|diff|bases|stage` against real git: the groups and counts, line endings and spacing, against a branch
//! that moved on, names that look like something else, a repository whose configuration asks for programs and another
//! output, moved lines, bounds, and staging without a file on disk changing.

mod view_repo;

use std::fs::{self, File};
use std::time::{Duration, SystemTime};

use view_repo::Repo;
use zookeepr::changes;
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::files::{
    Against, Behind, Change, ChangeGroup, ChangeId, ChangeKind, Changes, ChangesDiff, EndingChange, FileDiff,
    LineEnding, LineKind,
};

use ChangeGroup::{Branch, Staged, Unstaged};
use ChangeKind::{Added, Conflicted, Deleted, Modified, Renamed};

#[track_caller]
fn list(repo: &Repo, against: &Against) -> Changes {
    changes::list(&repo.view(), against, false, &[]).unwrap()
}

#[track_caller]
fn uncommitted(repo: &Repo) -> Vec<Change> {
    list(repo, &Against::Commit).files
}

type Row<'a> = (ChangeGroup, &'a str, ChangeKind, Option<u32>, Option<u32>);

fn rows(files: &[Change]) -> Vec<Row<'_>> {
    files
        .iter()
        .map(|c| (c.group, c.path.as_str(), c.kind, c.added, c.removed))
        .collect()
}

#[track_caller]
fn diff_of(repo: &Repo, against: Against, files: &[(ChangeGroup, &str)]) -> Vec<FileDiff> {
    let params = ChangesDiff {
        worktree: String::new(),
        against,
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

/// `+a`, `-b`, ` c`, with `~` for moved and `$` for a missing line ending.
fn text(diff: &FileDiff) -> Vec<String> {
    diff.hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .map(|line| {
            let sign = match line.kind {
                LineKind::Added => '+',
                LineKind::Removed => '-',
                LineKind::Same => ' ',
            };
            let moved = if line.moved { "~" } else { "" };
            let end = if line.no_newline { "$" } else { "" };
            format!("{sign}{moved}{}{end}", line.text)
        })
        .collect()
}

/// git's porcelain rewrites the index to remember what it read, and takes its lock from an agent's git for that.
#[test]
fn comparing_writes_no_index() {
    let repo = Repo::with(&[("same", "a\n"), ("blob", "\0x"), ("real", "b\n")]);
    // Written again with the same content: the index alone takes them for changed.
    let long_ago = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    for file in ["same", "blob"] {
        let file = File::options().write(true).open(repo.path(file)).unwrap();
        file.set_modified(long_ago).unwrap();
    }
    repo.write("real", "c\n");
    let index = fs::read(repo.path(".git/index")).unwrap();
    for against in [Against::Commit, Against::Branch("main".into())] {
        for ignore_spacing in [false, true] {
            let found = changes::list(&repo.view(), &against, ignore_spacing, &[]).unwrap();
            assert_eq!(rows(&found.files)[0].1, "real", "{against:?}");
            assert_eq!(found.files.len(), 1, "{against:?} {:?}", rows(&found.files));
        }
    }
    let diff = &diff_of(&repo, Against::Commit, &[(Unstaged, "same"), (Unstaged, "real")]);
    assert!(diff[0].hunks.is_empty());
    assert_eq!(text(&diff[1]), ["-b", "+c"]);
    assert_eq!(changes::total(&repo.view()).unwrap().unwrap().added, 1);
    assert_eq!(fs::read(repo.path(".git/index")).unwrap(), index);
}

#[test]
fn the_two_groups_with_new_deleted_renamed_and_binary_files() {
    let ten = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";
    let repo = Repo::with(&[("both", "a\n"), ("gone", "x\ny\n"), ("old", ten), ("pic", "\0\x01")]);
    repo.write("both", "a\nstaged\n");
    repo.git(&["add", "both"]);
    repo.write("both", "a\nstaged\nnot staged\n");
    fs::remove_file(repo.path("gone")).unwrap();
    repo.git(&["mv", "old", "new"]);
    repo.write("new", format!("{ten}11\n"));
    repo.git(&["add", "new"]);
    repo.write("pic", "\0\x02");
    repo.write("fresh/one", "1\n2\n3");
    repo.write("fresh/blob", "a\0b");
    let files = uncommitted(&repo);
    assert_eq!(
        rows(&files),
        [
            (Staged, "both", Modified, Some(1), Some(0)),
            (Staged, "new", Renamed, Some(1), Some(0)),
            (Unstaged, "both", Modified, Some(1), Some(0)),
            (Unstaged, "fresh/blob", Added, None, None),
            (Unstaged, "fresh/one", Added, Some(3), Some(0)),
            (Unstaged, "gone", Deleted, Some(0), Some(2)),
            (Unstaged, "pic", Modified, None, None),
        ]
    );
    assert_eq!(files[1].old_path.as_deref(), Some("old"));
    assert!(files.iter().all(|c| c.endings.is_none()));

    let diffs = diff_of(
        &repo,
        Against::Commit,
        &[
            (Staged, "new"),
            (Unstaged, "fresh/one"),
            (Unstaged, "both"),
            (Unstaged, "pic"),
            (Unstaged, "fresh/blob"),
        ],
    );
    assert_eq!(
        text(&diffs[0]),
        [" 8", " 9", " 10", "+11"],
        "a renamed file is no new one"
    );
    assert_eq!(text(&diffs[1]), ["+1", "+2", "+3$"]);
    assert_eq!((diffs[1].hunks[0].old_start, diffs[1].hunks[0].new_start), (0, 1));
    assert_eq!(text(&diffs[2]), [" a", " staged", "+not staged"], "not what is staged");
    assert!(diffs[3].binary && diffs[4].binary);
    assert!(diffs[3].hunks.is_empty() && diffs[4].hunks.is_empty());
}

#[test]
fn an_unborn_branch_has_everything_new() {
    let repo = Repo::unborn();
    repo.write("in", "a\nb\n");
    repo.git(&["add", "in"]);
    repo.write("in", "a\nb\nc\n");
    repo.write("out", "d\n");
    assert_eq!(
        rows(&uncommitted(&repo)),
        [
            (Staged, "in", Added, Some(2), Some(0)),
            (Unstaged, "in", Modified, Some(1), Some(0)),
            (Unstaged, "out", Added, Some(1), Some(0)),
        ]
    );
    assert_eq!(
        text(&diff_of(&repo, Against::Commit, &[(Staged, "in")])[0]),
        ["+a", "+b"]
    );
    let total = changes::total(&repo.view()).unwrap().expect("whole");
    assert_eq!((total.added, total.removed), (4, 0));
}

#[test]
fn a_stopped_merge_is_one_conflicted_file() {
    let repo = Repo::with(&[("f", "a\nb\n")]);
    repo.git(&["checkout", "-qb", "other"]);
    repo.write("f", "a\nB\n");
    repo.commit("other");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("f", "a\nC\n");
    repo.commit("main");
    assert!(!repo.try_git(&["merge", "-q", "other"]));
    // Four lines of markers and the other side's.
    assert_eq!(
        rows(&uncommitted(&repo)),
        [(Unstaged, "f", Conflicted, Some(4), Some(0))]
    );
    let diff = &diff_of(&repo, Against::Commit, &[(Unstaged, "f")])[0];
    assert!(
        text(diff).iter().any(|line| line == "+<<<<<<< HEAD"),
        "{:?}",
        text(diff)
    );
    let against = list(&repo, &Against::Branch("other".into())).files;
    assert_eq!(against[0].kind, Conflicted);
}

#[test]
fn line_endings_are_named_and_never_counted() {
    let repo = Repo::with(&[("only", "a\nb\nc\n"), ("more", "a\nb\nc\n"), ("same", "a\r\nb\r\n")]);
    repo.write("only", "a\r\nb\r\nc\r\n");
    repo.write("more", "a\r\nb\r\nc\r\nd\r\n");
    repo.write("same", "a\r\nb\r\nc\r\n");
    let files = uncommitted(&repo);
    assert_eq!(
        rows(&files),
        [
            (Unstaged, "more", Modified, Some(1), Some(0)),
            (Unstaged, "only", Modified, Some(0), Some(0)),
            (Unstaged, "same", Modified, Some(1), Some(0)),
        ]
    );
    let changed = Some(EndingChange(LineEnding::Lf, LineEnding::Crlf));
    assert_eq!(
        files.iter().map(|c| c.endings).collect::<Vec<_>>(),
        [changed, changed, None]
    );
    let diffs = diff_of(&repo, Against::Commit, &[(Unstaged, "only"), (Unstaged, "more")]);
    assert!(diffs[0].hunks.is_empty(), "{:?}", text(&diffs[0]));
    assert_eq!(text(&diffs[1]), [" a", " b", " c", "+d"]);
}

#[test]
fn spacing_can_be_left_out() {
    let repo = Repo::with(&[("spaced", "a  b\n"), ("mixed", "a b\nc\n"), ("ends", "x\n")]);
    repo.write("spaced", "a b\n");
    repo.write("mixed", "a    b\nd\n");
    repo.write("ends", "x\r\n");
    let files = changes::list(&repo.view(), &Against::Commit, true, &[]).unwrap().files;
    assert_eq!(
        rows(&files),
        [
            (Unstaged, "ends", Modified, Some(0), Some(0)),
            (Unstaged, "mixed", Modified, Some(1), Some(1)),
        ]
    );
    assert!(files[0].endings.is_some());
    assert_eq!(uncommitted(&repo).len(), 3);
}

/// What others added to `main` since the branch left it is not the branch's.
#[test]
fn against_a_branch_that_moved_on() {
    let repo = Repo::with(&[("shared", "a\n")]);
    repo.git(&["tag", "v1"]);
    repo.git(&["branch", "topic"]);
    repo.write("theirs", "1\n2\n3\n");
    repo.write("shared", "a\nmain's\n");
    repo.commit("main moves on");
    repo.git(&["checkout", "-q", "topic"]);
    repo.write("mine", "committed\n");
    repo.commit("topic");
    repo.write("shared", "a\nuncommitted\n");
    repo.write("new", "n\n");
    let against = Against::Branch("main".into());
    assert_eq!(
        rows(&list(&repo, &against).files),
        [
            (Branch, "mine", Added, Some(1), Some(0)),
            (Branch, "new", Added, Some(1), Some(0)),
            (Branch, "shared", Modified, Some(1), Some(0)),
        ]
    );
    let diffs = diff_of(&repo, against, &[(Branch, "shared"), (Branch, "new")]);
    assert_eq!(text(&diffs[0]), [" a", "+uncommitted"]);
    assert_eq!(text(&diffs[1]), ["+n"]);
    // A tag, and a branch with no history in common, are compared with as they are.
    assert_eq!(list(&repo, &Against::Branch("v1".into())).files.len(), 3);
    repo.git(&["checkout", "-qf", "--orphan", "alone"]);
    repo.commit("alone");
    assert!(
        rows(&list(&repo, &Against::Branch("main".into())).files)
            .iter()
            .any(|row| row.1 == "theirs" && row.2 == Deleted)
    );
    for bad in ["nothing", "--all", "-h"] {
        let err = changes::list(&repo.view(), &Against::Branch(bad.into()), false, &[]).unwrap_err();
        assert_eq!(err.code, ErrorCode::BadRequest, "{bad}: {}", err.message);
    }
}

/// Names that git would read as something else stay names, and one with a newline breaks nothing.
#[cfg(unix)]
#[test]
fn strange_names() {
    use std::os::unix::ffi::OsStrExt;
    let repo = Repo::with(&[("a.rs", "1\n"), ("*.rs", "1\n")]);
    repo.write("a.rs", "2\n");
    repo.write("*.rs", "2\n");
    repo.write("new\nline", "1\n");
    repo.write(":(top)x", "1\n");
    repo.write("-n", "1\n");
    let latin1 = repo.path("").join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
    fs::write(latin1, "1\n").unwrap();
    let files = uncommitted(&repo);
    let names: Vec<&str> = files.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(names, ["*.rs", "-n", ":(top)x", "a.rs", "caf\u{fffd}", "new\nline"]);
    let diffs = diff_of(&repo, Against::Commit, &[(Unstaged, "*.rs"), (Unstaged, "new\nline")]);
    assert_eq!(text(&diffs[0]), ["-1", "+2"]);
    assert_eq!(text(&diffs[1]), ["+1"]);
    changes::stage(&repo.view(), &["*.rs".into(), ":(top)x".into()], true).unwrap();
    let staged: Vec<String> = uncommitted(&repo)
        .into_iter()
        .filter(|c| c.group == Staged)
        .map(|c| c.path)
        .collect();
    assert_eq!(staged, ["*.rs", ":(top)x"], "no pattern took a.rs along");
}

/// Nothing the repository's configuration names is run, and nothing it sets changes what is read.
#[cfg(unix)]
#[test]
fn a_repository_cannot_start_programs_or_change_the_output() {
    use std::os::unix::fs::PermissionsExt;
    let moved = "fn a_function_long_enough_to_count() {}\nfn another_one_of_them_here() {}\n";
    let repo = Repo::with(&[
        ("a.rs", &format!("{moved}keep\n\nend\n")),
        ("b.rs", "other\n"),
        ("z", "z\n"),
    ]);
    let marker = repo.beside("ran");
    let program = repo.beside("program.sh");
    fs::write(&program, format!("#!/bin/sh\necho \"$0 $*\" >> {}\n", marker.display())).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let program = program.to_str().unwrap();
    fs::create_dir_all(repo.path(".git/hooks")).unwrap();
    for hook in ["post-index-change", "pre-commit"] {
        fs::copy(program, repo.path(&format!(".git/hooks/{hook}"))).unwrap();
    }
    repo.write(".git/info/attributes", "* diff=evil\n");
    repo.write(".git/order", "z\nb.rs\n");
    for (key, value) in [
        ("core.fsmonitor", program),
        ("diff.external", program),
        ("diff.evil.command", program),
        ("diff.evil.textconv", program),
        ("diff.noprefix", "true"),
        ("diff.mnemonicprefix", "true"),
        ("diff.renames", "false"),
        ("diff.suppressBlankEmpty", "true"),
        ("diff.relative", "true"),
        ("diff.colorMoved", "dimmed-zebra"),
        ("diff.wsErrorHighlight", "all"),
        ("diff.orderFile", ".git/order"),
        ("diff.context", "0"),
        ("diff.interHunkContext", "9"),
        ("color.ui", "always"),
        ("color.diff", "always"),
        ("color.diff.oldMoved", "green"),
        ("color.diff.meta", "cyan"),
    ] {
        repo.git(&["config", key, value]);
    }
    let _ = fs::remove_file(&marker);
    repo.write("a.rs", "keep\n\nend  \n");
    repo.write("b.rs", format!("other\n{moved}"));
    repo.write("z", "zz\n");

    let files = uncommitted(&repo);
    assert_eq!(
        rows(&files),
        [
            (Unstaged, "a.rs", Modified, Some(1), Some(3)),
            (Unstaged, "b.rs", Modified, Some(2), Some(0)),
            (Unstaged, "z", Modified, Some(1), Some(1)),
        ]
    );
    let diffs = diff_of(&repo, Against::Commit, &[(Unstaged, "a.rs"), (Unstaged, "b.rs")]);
    assert_eq!(
        text(&diffs[0]),
        [
            "-~fn a_function_long_enough_to_count() {}",
            "-~fn another_one_of_them_here() {}",
            " keep",
            " ",
            "-end",
            "+end  ",
        ]
    );
    assert_eq!(
        text(&diffs[1]),
        [
            " other",
            "+~fn a_function_long_enough_to_count() {}",
            "+~fn another_one_of_them_here() {}",
        ]
    );
    changes::stage(&repo.view(), &["a.rs".into()], true).unwrap();
    changes::stage(&repo.view(), &["a.rs".into()], false).unwrap();
    assert!(!marker.exists(), "{}", fs::read_to_string(&marker).unwrap());
}

/// A clean filter (git-lfs) runs, as it does for the status refresh.
#[cfg(unix)]
#[test]
fn a_clean_filter_still_applies() {
    let repo = Repo::with(&[("f", "A\n")]);
    repo.git(&["config", "filter.up.clean", "tr a-z A-Z"]);
    repo.write(".git/info/attributes", "f filter=up\n");
    repo.write("f", "a\nb\n");
    let diff = &diff_of(&repo, Against::Commit, &[(Unstaged, "f")])[0];
    assert_eq!(text(diff), [" A", "+B"]);
}

#[test]
fn a_huge_file_leaves_the_others_their_diff() {
    let repo = Repo::with(&[("big", "x\n"), ("small", "x\n")]);
    repo.write("big", "a line of a generated file\n".repeat(80_000));
    repo.write("small", "y\n");
    repo.write("untracked-big", "another line of the same kind\n".repeat(80_000));
    let diffs = diff_of(
        &repo,
        Against::Commit,
        &[(Unstaged, "big"), (Unstaged, "small"), (Unstaged, "untracked-big")],
    );
    assert_eq!(text(&diffs[1]), ["-x", "+y"]);
    assert!(!diffs[1].more);
    for big in [&diffs[0], &diffs[2]] {
        let lines = text(big).len();
        assert!(big.more && lines > 1000 && lines < 40_000, "{lines}");
    }
}

#[test]
fn a_dirty_submodule_is_one_file() {
    let repo = Repo::with(&[("f", "1\n")]);
    let lib = Repo::with(&[("inner", "1\n")]);
    repo.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        &lib.root,
        "lib",
    ]);
    repo.commit("with a submodule");
    repo.write("lib/inner", "2\n");
    repo.git(&["config", "diff.submodule", "diff"]);
    assert_eq!(rows(&uncommitted(&repo))[0].1, "lib");
    let diff = &diff_of(&repo, Against::Commit, &[(Unstaged, "lib")])[0];
    assert!(text(diff)[1].ends_with("-dirty"), "{:?}", text(diff));
    changes::stage(&repo.view(), &["lib".into()], true).unwrap();
}

#[test]
fn staging_moves_between_the_index_and_nothing_else() {
    let ten = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";
    let repo = Repo::with(&[("changed", "a\n"), ("gone", "b\n"), ("old", ten)]);
    repo.write("changed", "A\n");
    fs::remove_file(repo.path("gone")).unwrap();
    fs::rename(repo.path("old"), repo.path("new")).unwrap();
    repo.write("folder/x", "x\n");
    repo.write("folder/y", "y\n");
    let before = repo.digest();
    let paths = |paths: &[&str]| paths.iter().map(|&p| p.to_owned()).collect::<Vec<_>>();
    let all = paths(&["changed", "gone", "old", "new", "folder/"]);
    changes::stage(&repo.view(), &all, true).unwrap();
    let groups = |repo: &Repo| {
        uncommitted(repo)
            .into_iter()
            .map(|c| (c.group, c.path))
            .collect::<Vec<_>>()
    };
    assert!(groups(&repo).iter().all(|(group, _)| *group == Staged));
    assert_eq!(groups(&repo).len(), 5, "{:?}", groups(&repo));
    // Again is nothing to do, and no mistake.
    changes::stage(&repo.view(), &all[..2], true).unwrap();
    // The new name alone takes the old one back with it.
    changes::stage(&repo.view(), &paths(&["new", "gone"]), false).unwrap();
    assert_eq!(
        repo.git(&["diff", "--cached", "--name-status"]),
        "M\tchanged\nA\tfolder/x\nA\tfolder/y\n"
    );
    changes::stage(&repo.view(), &paths(&["changed", "folder"]), false).unwrap();
    assert_eq!(repo.git(&["diff", "--cached", "--name-status"]), "");
    assert_eq!(repo.digest(), before, "no file on disk changed");
    for bad in ["nothing", "../out", "/etc/passwd"] {
        let err = changes::stage(&repo.view(), &paths(&[bad]), true).unwrap_err();
        assert_eq!(err.code, ErrorCode::BadRequest, "{bad}");
    }
}

/// A tick in the app stands for the content a file had: the diff and the list tell the same one, staging changes nothing of
/// it, and every edit does.
#[test]
fn a_content_is_the_same_until_the_file_is_edited() {
    let repo = Repo::with(&[("m", "a\n"), ("gone", "a\n"), ("run", "a\n"), ("other", "a\n")]);
    repo.git(&["branch", "base"]);
    repo.write("m", "b\n");
    repo.write("new", "n\n");
    repo.write("other", "c\n");
    fs::remove_file(repo.path("gone")).unwrap();
    let paths = ["gone", "m", "new"];
    let told: Vec<String> = paths.map(str::to_owned).to_vec();
    let listed = |against: Against| {
        let files = changes::list(&repo.view(), &against, false, &told).unwrap().files;
        let other = files.iter().find(|c| c.path == "other").expect("listed");
        assert_eq!(other.content, None, "nobody asked for it");
        let contents = files.into_iter().filter(|c| c.path != "other");
        contents
            .map(|c| (c.path, c.content.expect("a content")))
            .collect::<Vec<_>>()
    };
    let shown = |against: Against, group| {
        let files = diff_of(&repo, against, &paths.map(|path| (group, path)));
        let contents = files.into_iter().map(|d| (d.id.path, d.content.expect("a content")));
        contents.collect::<Vec<_>>()
    };
    let seen = listed(Against::Commit);
    assert_eq!(seen.len(), 3);
    assert_eq!(shown(Against::Commit, Unstaged), seen);
    let base = || Against::Branch("base".into());
    assert_eq!(listed(base()), seen, "from the same commit it is the same change");
    assert_eq!(shown(base(), Branch), seen);

    repo.git(&["add", "-A", "--", "m", "new", "gone"]);
    assert_eq!(listed(Against::Commit), seen, "staged");
    assert_eq!(shown(Against::Commit, Staged), seen);

    repo.write("m", "B\n");
    repo.write("new", "N\n");
    let edited = listed(base());
    assert_eq!(edited[0], seen[0]);
    assert!(
        edited[1] != seen[1] && edited[2] != seen[2],
        "as many lines, others: {edited:?}"
    );
    repo.write("m", "b\n");
    assert_eq!(listed(base())[1], seen[1], "as he saw it");
}

/// An unmerged file has one content in the list and in its diff, for all the sides git names.
#[test]
fn an_unmerged_file_has_one_content() {
    let repo = Repo::with(&[("f", "a\n")]);
    repo.git(&["checkout", "-qb", "other"]);
    repo.write("f", "theirs\n");
    repo.git(&["commit", "-qam", "theirs"]);
    repo.git(&["checkout", "-q", "-"]);
    repo.write("f", "ours\n");
    repo.git(&["commit", "-qam", "ours"]);
    assert!(!repo.try_git(&["merge", "-q", "other"]));
    let files = changes::list(&repo.view(), &Against::Commit, false, &["f".into()])
        .unwrap()
        .files;
    assert_eq!(files[0].kind, Conflicted);
    assert!(files[0].content.is_some());
    assert_eq!(
        diff_of(&repo, Against::Commit, &[(Unstaged, "f")])[0].content,
        files[0].content
    );
}

#[test]
fn staging_and_unstaging_on_an_unborn_branch() {
    let repo = Repo::unborn();
    repo.write("a", "1\n");
    changes::stage(&repo.view(), &["a".into()], true).unwrap();
    assert_eq!(rows(&uncommitted(&repo))[0].0, Staged);
    repo.write("a", "1\n2\n");
    changes::stage(&repo.view(), &["a".into()], false).unwrap();
    assert_eq!(rows(&uncommitted(&repo)), [(Unstaged, "a", Added, Some(2), Some(0))]);
}

#[test]
fn what_it_can_be_compared_with() {
    let repo = Repo::with(&[("f", "1\n")]);
    repo.git(&["branch", "topic"]);
    repo.git(&["update-ref", "refs/remotes/origin/trunk", "HEAD"]);
    repo.git(&["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk"]);
    let bases = changes::bases(&repo.view(), None).unwrap();
    assert_eq!(bases.usual.as_deref(), Some("origin/trunk"));
    assert_eq!(bases.branches, ["main", "topic", "origin/trunk"]);
    assert_eq!(bases.behind, None);
    // A local branch of that name that nobody pulled.
    repo.git(&["branch", "trunk"]);
    repo.write("f", "2\n");
    repo.git(&["commit", "-qam", "two"]);
    repo.git(&["update-ref", "refs/remotes/origin/trunk", "HEAD"]);
    let behind = |of: Option<Behind>| of.map(|b| (b.branch, b.of, b.count));
    let trunk = Some(("trunk".to_owned(), "origin/trunk".to_owned(), 1));
    let bases = changes::bases(&repo.view(), Some("trunk")).unwrap();
    assert_eq!((behind(bases.behind), behind(bases.compared)), (trunk.clone(), trunk));
}

/// AC-FILES-76: how old the branch is that is compared with, beside the usual one: by its upstream, whatever that is
/// called, else by the remote branch of its name. A remote's branch, one that follows a local one and one that is up to
/// date have no age.
#[test]
fn how_old_the_branch_is_that_is_compared_with() {
    let repo = Repo::with(&[("f", "0\n")]);
    for old in ["next", "release", "even", "stacked", "alone"] {
        repo.git(&["branch", old]);
    }
    for at in 1..=3 {
        repo.write("f", format!("{at}\n"));
        repo.git(&["commit", "-qam", "more"]);
        repo.git(&["update-ref", &format!("refs/remotes/origin/at-{at}"), "HEAD"]);
    }
    repo.git(&["update-ref", "refs/remotes/origin/next", "origin/at-2"]);
    repo.git(&["update-ref", "refs/remotes/origin/even", "next"]);
    repo.git(&["config", "remote.origin.url", "nowhere"]);
    repo.git(&["config", "remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"]);
    repo.git(&["branch", "-q", "--set-upstream-to=origin/at-3", "release"]);
    repo.git(&["branch", "-q", "--set-upstream-to=main", "stacked"]);
    let age = |name: &str| {
        let compared = changes::bases(&repo.view(), Some(name)).unwrap().compared;
        compared.map(|b| (b.branch, b.of, b.count))
    };
    let told = |name: &str, of: &str, count| Some((name.to_owned(), of.to_owned(), count));
    assert_eq!(age("next"), told("next", "origin/next", 2));
    assert_eq!(age("release"), told("release", "origin/at-3", 3));
    for none in ["even", "stacked", "alone", "origin/next", "nothing", "--all"] {
        assert_eq!(age(none), None, "{none}");
    }
}

/// More files than the list takes have no sum: a part of it would be a wrong number.
#[test]
fn a_cut_list_has_no_total() {
    let repo = Repo::with(&[("f", "1\n")]);
    for at in 0..5_001 {
        repo.write(&format!("n{at}"), "");
    }
    assert!(list(&repo, &Against::Commit).more);
    assert_eq!(changes::total(&repo.view()).unwrap(), None);
}
