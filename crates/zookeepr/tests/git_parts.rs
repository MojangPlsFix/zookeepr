//! Staging and unstaging some lines of a file against real git: what the index holds afterwards, byte for byte, that no
//! file on disk changed, and what is refused: a diff that is out of date, and lines a view told only in part.

mod view_repo;

use std::fs;

use view_repo::Repo;
use zookeepr::changes;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::files::{Against, Block, ChangeGroup, ChangeId, ChangesDiff, FileDiff, LineKind, Part, STALE_DIFF};

use ChangeGroup::{Staged, Unstaged};

/// Of the random walk.
const CASES: usize = 60;

#[track_caller]
fn diff(repo: &Repo, group: ChangeGroup, path: &str, ignore_spacing: bool) -> FileDiff {
    let params = ChangesDiff {
        worktree: String::new(),
        against: Against::Commit,
        ignore_spacing,
        files: vec![ChangeId {
            group,
            path: path.into(),
        }],
        context: None,
    };
    changes::diff(&repo.view(), &params).unwrap().remove(0)
}

/// One block for each changed line of `diff` whose text `take` accepts.
fn lines(diff: &FileDiff, take: impl Fn(&str) -> bool) -> Vec<Block> {
    let mut blocks = Vec::new();
    for hunk in &diff.hunks {
        let (mut old, mut new) = (hunk.old_start, hunk.new_start);
        for line in &hunk.lines {
            if take(&line.text) {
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
            }
            old += u32::from(line.kind != LineKind::Added);
            new += u32::from(line.kind != LineKind::Removed);
        }
    }
    blocks
}

fn part(diff: &FileDiff, ignore_spacing: bool, blocks: Vec<Block>) -> Part {
    Part {
        stamp: diff.stamp.clone().expect("a stamp"),
        ignore_spacing,
        blocks,
    }
}

/// Stages (from the unstaged diff) or unstages (from the staged one) the changed lines `take` accepts.
#[track_caller]
fn moved(repo: &Repo, path: &str, stage: bool, take: impl Fn(&str) -> bool) -> Result<(), ErrorBody> {
    let diff = diff(repo, if stage { Unstaged } else { Staged }, path, false);
    let before = repo.digest();
    let done = changes::stage_part(&repo.view(), path, &part(&diff, false, lines(&diff, take)), stage);
    assert_eq!(repo.digest(), before, "no file on disk changes");
    done
}

/// The bytes the index has for `path`.
fn index(repo: &Repo, path: &str) -> Vec<u8> {
    repo.bytes(&["cat-file", "blob", &format!(":{path}")])
}

#[test]
fn hunks_and_lines_go_in_and_come_out() {
    let text = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n";
    let repo = Repo::with(&[("f", text)]);
    repo.write("f", "one\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\ntwelve\nthirteen\n");
    let all = diff(&repo, Unstaged, "f", false);
    assert_eq!(all.hunks.len(), 2);
    moved(&repo, "f", true, |line| line == "thirteen").unwrap();
    assert_eq!(index(&repo, "f"), b"1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\nthirteen\n");
    moved(&repo, "f", true, |line| line == "1" || line == "one").unwrap();
    assert_eq!(
        index(&repo, "f"),
        b"one\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\nthirteen\n"
    );
    moved(&repo, "f", false, |line| line == "1" || line == "one").unwrap();
    assert_eq!(index(&repo, "f"), b"1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\nthirteen\n");
    let nothing = moved(&repo, "f", true, |line| line == "not there").unwrap_err();
    assert_eq!(nothing.code, ErrorCode::BadRequest);
}

#[test]
fn endings_missing_newlines_and_bytes_stay_as_the_file_has_them() {
    let repo = Repo::with(&[("crlf", "a\r\nb\r\n"), ("bare", "a\nb"), ("latin1", "x\n")]);
    repo.write("crlf", "a\r\nnew\r\nb\r\nlast\r\n");
    moved(&repo, "crlf", true, |line| line == "new").unwrap();
    assert_eq!(index(&repo, "crlf"), b"a\r\nnew\r\nb\r\n");
    // A line after the last one that has no newline: it gets one in the index.
    repo.write("bare", "a\nb\nc\n");
    moved(&repo, "bare", true, |line| line == "c").unwrap();
    assert_eq!(index(&repo, "bare"), b"a\nb\nc\n");
    moved(&repo, "bare", false, |line| line == "c").unwrap();
    assert_eq!(
        index(&repo, "bare"),
        b"a\nb\n",
        "the newline it got stays, as with git add -p"
    );
    repo.write("latin1", b"x\ncaf\xe9\nend\n");
    moved(&repo, "latin1", true, |line| line.starts_with("caf")).unwrap();
    assert_eq!(index(&repo, "latin1"), b"x\ncaf\xe9\n");
}

/// The last line loses its newline, and others above it read the same: it is the last one that stays, and what is gone in
/// between can be taken.
#[test]
fn the_last_line_without_its_newline_is_no_change_of_another() {
    let repo = Repo::with(&[("f", "top\na {\n1\n}\nb {\n2\n}\n"), ("g", "}\n}\n")]);
    repo.write("f", "top\nc {\n3\n}");
    moved(&repo, "f", true, |line| line == "c {" || line == "3").unwrap();
    assert_eq!(index(&repo, "f"), b"top\na {\n1\n}\nb {\n2\nc {\n3\n}\n");
    moved(&repo, "f", true, |_| true).unwrap();
    assert_eq!(
        index(&repo, "f"),
        b"top\nc {\n3\n}\n",
        "the newline is a change of its own"
    );
    repo.write("g", "}");
    moved(&repo, "g", true, |_| true).unwrap();
    assert_eq!(index(&repo, "g"), b"}\n");
}

/// A line put in before the last one, whose newline changed too, goes in there and comes out from there.
#[test]
fn a_line_before_a_last_one_that_lost_its_newline_keeps_its_place() {
    for (old, new, taken, out) in [
        ("a\nb\n", "a\nx\nb", "a\nx\nb\n", "a\nb"),
        ("a\nb", "a\nx\nb\n", "a\nx\nb", "a\nb\n"),
        ("a\nb\nc\n", "a\nx\nb", "a\nx\nb\nc\n", "a\nb"),
        ("a\nb", "a\nx\nb\nc\n", "a\nx\nb", "a\nb\nc\n"),
    ] {
        let repo = Repo::with(&[("f", old)]);
        let text = |repo: &Repo| String::from_utf8(index(repo, "f")).unwrap();
        repo.write("f", new);
        moved(&repo, "f", true, |line| line == "x").unwrap();
        assert_eq!(text(&repo), taken, "{old:?} to {new:?}");
        repo.git(&["add", "f"]);
        moved(&repo, "f", false, |line| line == "x").unwrap();
        assert_eq!(text(&repo), out, "{old:?} to {new:?}, taken back");
    }
}

/// `text` with the lines that `blocks` name of `diff` taken over, as the view shows them: each of its lines stays or goes
/// where it stands there. `text` is the old side when staging, the new one when unstaging.
fn as_shown(diff: &FileDiff, [old, new]: [&str; 2], blocks: &[Block], stage: bool) -> Vec<String> {
    let [old, new] = [old, new].map(|side| side.split_terminator('\n').collect::<Vec<_>>());
    let from = if stage { &old } else { &new };
    let named =
        |side: fn(&Block) -> Option<(u32, u32)>, number| blocks.iter().any(|b| side(b) == Some((number, number)));
    let (mut result, mut done) = (Vec::new(), 0);
    for hunk in &diff.hunks {
        // A side without a line names the one before.
        let first = |start: u32, other| start + u32::from(hunk.lines.iter().all(|line| line.kind == other));
        let mut at_old = first(hunk.old_start, LineKind::Added);
        let mut at_new = first(hunk.new_start, LineKind::Removed);
        let start = if stage { at_old } else { at_new } as usize - 1;
        result.extend_from_slice(&from[done..start]);
        done = start;
        for line in &hunk.lines {
            let (of_old, of_new) = (line.kind != LineKind::Added, line.kind != LineKind::Removed);
            let chosen = match line.kind {
                LineKind::Same => false,
                LineKind::Removed => named(|b| b.old, at_old),
                LineKind::Added => named(|b| b.new, at_new),
            };
            let there = if stage { of_old } else { of_new };
            if there != chosen {
                let side = if there {
                    from
                } else if of_old {
                    &old
                } else {
                    &new
                };
                result.push(side[if of_old && (stage || !of_new) { at_old } else { at_new } as usize - 1]);
            }
            done += usize::from(there);
            at_old += u32::from(of_old);
            at_new += u32::from(of_new);
        }
    }
    result.extend_from_slice(&from[done..]);
    result.into_iter().map(str::to_owned).collect()
}

/// Random small files whose lines repeat, move and differ in spacing and endings: the index is as the view shows it with
/// the lines taken, or it is as it was and the answer says to take the whole file.
#[test]
fn lines_are_taken_as_shown_or_not_at_all() {
    let repo = Repo::with(&[("f", "")]);
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut roll = |sides: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % sides as u64) as usize
    };
    let (mut taken, mut refused) = (0, 0);
    for case in 0..CASES {
        // Every third with lines that a view without spacing holds for the same.
        let odd = case % 3 == 0;
        let words: &[&str] = if odd {
            &["a", "b", "c", " a", "b\r"]
        } else {
            &["a", "b", "c", "d"]
        };
        let mut text = || {
            let lines: Vec<&str> = (0..1 + roll(5)).map(|_| words[roll(words.len())]).collect();
            lines.join("\n") + ["", "\n"][roll(2)]
        };
        let (old, new, stage) = (text(), text(), case % 2 == 0);
        repo.write("f", &old);
        repo.git(&["add", "f"]);
        if !stage {
            repo.git(&["commit", "-qm", "old", "--allow-empty"]);
        }
        repo.write("f", &new);
        if !stage {
            repo.git(&["add", "f"]);
        }
        let shown = diff(&repo, if stage { Unstaged } else { Staged }, "f", odd);
        let all = roll(2) == 0;
        let mut blocks = lines(&shown, |_| true);
        blocks.retain(|_| all || roll(2) == 0);
        if blocks.is_empty() {
            continue;
        }
        let what = format!("case {case}, {old:?} to {new:?}, stage {stage}: {blocks:?}");
        let before = index(&repo, "f");
        let expected = as_shown(&shown, [&old, &new], &blocks, stage);
        match changes::stage_part(&repo.view(), "f", &part(&shown, odd, blocks), stage) {
            Ok(()) => {
                // A newline at the end is a change of its own.
                let now = String::from_utf8(index(&repo, "f")).unwrap();
                assert_eq!(now.split_terminator('\n').collect::<Vec<_>>(), expected, "{what}");
                taken += 1;
            }
            Err(err) => {
                assert!(err.message.contains("take the whole file"), "{what}: {}", err.message);
                assert_eq!(index(&repo, "f"), before, "{what}");
                refused += 1;
            }
        }
    }
    assert!(taken > 2 * refused, "{taken} taken, {refused} refused");
}

#[test]
fn new_deleted_and_renamed_files_in_part() {
    let ten = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";
    let repo = Repo::with(&[("gone", "a\nb\nc\n"), ("old", ten)]);
    repo.git(&["config", "core.autocrlf", "true"]);
    repo.write("new file", "one\r\ntwo\r\nthree\r\n");
    moved(&repo, "new file", true, |line| line != "two").unwrap();
    assert_eq!(index(&repo, "new file"), b"one\nthree\n", "as git add would take it");
    moved(&repo, "new file", false, |line| line == "one").unwrap();
    assert_eq!(index(&repo, "new file"), b"three\n", "still in the index");
    moved(&repo, "new file", false, |line| line == "three").unwrap();
    assert!(
        !repo.try_git(&["cat-file", "-e", ":new file"]),
        "nothing of it left in the index"
    );

    fs::remove_file(repo.path("gone")).unwrap();
    moved(&repo, "gone", true, |line| line == "b").unwrap();
    assert_eq!(index(&repo, "gone"), b"a\nc\n");
    repo.git(&["rm", "-q", "--cached", "gone"]);
    moved(&repo, "gone", false, |line| line == "c").unwrap();
    assert_eq!(index(&repo, "gone"), b"c\n", "back with the one line");

    repo.git(&["mv", "old", "renamed"]);
    repo.write("renamed", format!("top\n{ten}bottom\n"));
    repo.git(&["add", "renamed"]);
    moved(&repo, "renamed", false, |line| line == "top").unwrap();
    assert_eq!(index(&repo, "renamed"), format!("{ten}bottom\n").into_bytes());
    let names = repo.git(&["diff", "--cached", "--name-status", "-M", "--", "old", "renamed"]);
    assert!(names.starts_with('R'), "still renamed: {names}");
}

#[test]
fn an_outdated_diff_moves_nothing() {
    let repo = Repo::with(&[("f", "a\n"), ("g", "a\n")]);
    repo.write("f", "a\nb\n");
    let seen = diff(&repo, Unstaged, "f", false);
    let asked = part(&seen, false, lines(&seen, |_| true));
    let view = repo.view();
    repo.write("f", "a\nb\nc\n");
    let stale = |done: Result<(), ErrorBody>| {
        let err = done.unwrap_err();
        assert_eq!(
            (err.code, err.detail.as_deref()),
            (ErrorCode::Conflict, Some(STALE_DIFF))
        );
    };
    stale(changes::stage_part(&view, "f", &asked, true));
    assert_eq!(index(&repo, "f"), b"a\n");
    // Also when the index moved, and for a file that did not change at all.
    repo.write("f", "a\nb\n");
    repo.git(&["add", "f"]);
    stale(changes::stage_part(&view, "f", &asked, true));
    stale(changes::stage_part(&view, "g", &asked, true));
    let staged = diff(&repo, Staged, "f", false);
    let asked = part(&staged, false, lines(&staged, |_| true));
    repo.write("f", "a\nB\n");
    repo.git(&["add", "f"]);
    stale(changes::stage_part(&view, "f", &asked, false));
    assert_eq!(index(&repo, "f"), b"a\nB\n");
    // A new file that grew.
    repo.write("n", "1\n");
    let new = diff(&repo, Unstaged, "n", false);
    let asked = part(&new, false, lines(&new, |_| true));
    repo.write("n", "1\n2\n");
    stale(changes::stage_part(&view, "n", &asked, true));
    // A link in its place, which nobody follows: where it leads, nothing is.
    fs::remove_file(repo.path("n")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("gone", repo.path("n")).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(r"\\localhost\zk-no-share\x", repo.path("n")).unwrap();
    stale(changes::stage_part(&view, "n", &asked, true));
}

/// What a view left out is never moved unseen.
#[test]
fn hidden_spacing_and_endings_are_not_taken_along() {
    let repo = Repo::with(&[("f", "a\nb  c\nd\n1\n2\n3\n4\n5\n6\n7\n8\nz\n"), ("ends", "a\nb\n")]);
    repo.write("f", "a\nb c\nD\n1\n2\n3\n4\n5\n6\n7\n8\nZ\n");
    let seen = diff(&repo, Unstaged, "f", true);
    let take = |wanted: &'static str| part(&seen, true, lines(&seen, |line| line.eq_ignore_ascii_case(wanted)));
    let hidden = changes::stage_part(&repo.view(), "f", &take("d"), true).unwrap_err();
    assert_eq!(hidden.code, ErrorCode::BadRequest, "{}", hidden.message);
    changes::stage_part(&repo.view(), "f", &take("z"), true).unwrap();
    assert_eq!(index(&repo, "f"), b"a\nb  c\nd\n1\n2\n3\n4\n5\n6\n7\n8\nZ\n");

    repo.write("ends", "a\r\nb\r\nc\r\n");
    let hidden = moved(&repo, "ends", true, |line| line == "c").unwrap_err();
    assert_eq!(hidden.code, ErrorCode::BadRequest, "{}", hidden.message);
}

/// A gap of one to three unchanged lines is the lines themselves: between hunks, before the first and after the last,
/// from the files and from the index.
#[test]
fn no_gap_is_shorter_than_four_lines() {
    let twenty: String = (1..=20).map(|n| format!("{n}\n")).collect();
    let repo = Repo::with(&[("f", &twenty)]);
    repo.write("f", twenty.replace("\n6\n", "\nsix\n").replace("\n16\n", "\nsixteen\n"));
    let whole = |group| {
        let diff = diff(&repo, group, "f", false);
        assert_eq!(diff.hunks.len(), 1, "{:?}", diff.hunks);
        let hunk = &diff.hunks[0];
        assert_eq!((hunk.old_start, hunk.new_start, hunk.lines.len()), (1, 1, 22));
        assert_eq!(hunk.lines[0].text, "1");
        assert_eq!(hunk.lines[21].text, "20");
    };
    whole(Unstaged);
    repo.git(&["add", "f"]);
    // The file on disk moves on; the staged diff keeps to the index.
    repo.write("f", "other\n");
    whole(Staged);
    // Four lines stay out.
    repo.git(&["reset", "-q", "--hard"]);
    repo.write("f", twenty.replace("\n8\n", "\neight\n"));
    let apart = diff(&repo, Unstaged, "f", false);
    let hunk = &apart.hunks[0];
    assert_eq!((hunk.new_start, hunk.lines.len()), (5, 8), "{:?}", hunk.lines);
}

#[test]
fn only_text_of_the_index_has_a_stamp() {
    let repo = Repo::with(&[("bin", "\0a"), ("f", "a\n")]);
    repo.write("bin", "\0b");
    repo.write("f", "b\n");
    repo.write("new-bin", "\0");
    assert_eq!(diff(&repo, Unstaged, "bin", false).stamp, None);
    assert_eq!(diff(&repo, Unstaged, "new-bin", false).stamp, None);
    assert!(diff(&repo, Unstaged, "f", false).stamp.is_some());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("f", repo.path("link")).unwrap();
        assert_eq!(diff(&repo, Unstaged, "link", false).stamp, None);
    }
    let branch = ChangesDiff {
        worktree: String::new(),
        against: Against::Branch("main".into()),
        ignore_spacing: false,
        files: vec![ChangeId {
            group: ChangeGroup::Branch,
            path: "f".into(),
        }],
        context: None,
    };
    assert_eq!(changes::diff(&repo.view(), &branch).unwrap()[0].stamp, None);
}
