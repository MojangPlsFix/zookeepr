use std::cell::Cell;
use std::time::Duration;

use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::worktree::{BranchKept, WorktreeRemove};

use super::*;
use crate::exec::{ExecError, ExecOutput};
use crate::git::run::tests::{Fake, out};

const ROOT: &str = "/src/app";
const WT: &str = "/src/app.worktrees/x";

fn target() -> Target<'static> {
    Target {
        root: ROOT,
        path: WT,
        style: PathStyle::Posix,
        default_branch: Some("main"),
        caller_inside: false,
    }
}

fn ask(force: bool, delete_branch: bool) -> WorktreeRemove {
    WorktreeRemove {
        id: "w_1".into(),
        force,
        stop_busy: false,
        delete_branch,
    }
}

/// G3 with the main checkout and `WT` on `branch` (`None`: detached), plus `extra` attribute lines for `WT`.
fn listed(branch: Option<&str>, extra: &str) -> Result<ExecOutput, ExecError> {
    let head = match branch {
        Some(b) => format!("branch refs/heads/{b}\n"),
        None => "detached\n".to_owned(),
    };
    let text = format!("worktree {ROOT}\nHEAD 11\nbranch refs/heads/main\n\nworktree {WT}\nHEAD 22\n{head}{extra}\n");
    out(0, &text, "")
}

fn main_only() -> Result<ExecOutput, ExecError> {
    out(0, &format!("worktree {ROOT}\nHEAD 11\nbranch refs/heads/main\n\n"), "")
}

fn ok() -> Result<ExecOutput, ExecError> {
    out(0, "", "")
}

fn count(n: u32) -> Result<ExecOutput, ExecError> {
    out(0, &format!("{n}\n"), "")
}

fn none(_: &str) -> bool {
    false
}

fn exited(_: Duration) -> Result<bool, ErrorBody> {
    Ok(true)
}

#[test]
fn exit_wait_timeout_skips_remove() {
    // AC-WTREE-21: a terminal alive after the 10 s wait → `timeout`, and git never removes anything.
    let mut io = Fake::new([listed(Some("feat/x"), ""), ok(), count(0)]);
    let waited = Cell::new(None);
    let e = remove(&mut io, none, target(), &ask(false, true), |wait| {
        waited.set(Some(wait));
        Ok(false)
    })
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Timeout);
    assert_eq!(waited.get(), Some(Duration::from_secs(10)));
    assert!(
        io.commands()
            .iter()
            .all(|c| !c.starts_with("worktree remove") && !c.starts_with("branch"))
    );
    assert_eq!(io.calls.len(), 3);
}

#[test]
fn busy_refusal_comes_after_the_guards_and_removes_nothing() {
    // The busy check runs only once git's guards passed (a dirty refusal never reaches it, `dirty_needs_force`),
    // and its refusal stops the removal before git removes anything.
    let mut io = Fake::new([listed(Some("feat/x"), ""), ok(), count(0)]);
    let e = remove(&mut io, none, target(), &ask(false, false), |_| {
        Err(ErrorBody::new(ErrorCode::Busy, "an agent works"))
    })
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Busy);
    assert_eq!(
        io.commands(),
        [
            "worktree list --porcelain",
            "--no-optional-locks status --porcelain -z",
            "rev-list --count HEAD --not --remotes",
        ]
    );
}

#[test]
fn clean_removal_keeps_the_branch() {
    // AC-WTREE-22: the branch stays, with a warning about its 2 unpushed commits; no `branch` call.
    let mut io = Fake::new([listed(Some("feat/x"), ""), ok(), count(2), ok(), main_only()]);
    let closed = Cell::new(false);
    let r = remove(&mut io, none, target(), &ask(false, false), |_| {
        closed.set(true);
        Ok(true)
    })
    .unwrap();
    assert!(closed.get());
    assert_eq!(
        io.commands(),
        [
            "worktree list --porcelain",
            "--no-optional-locks status --porcelain -z",
            "rev-list --count HEAD --not --remotes",
            &format!("worktree remove {WT}"),
            "worktree list --porcelain",
        ]
    );
    assert_eq!(io.calls[1].1[4], WT, "G12 and G13 run in the worktree");
    assert_eq!(io.calls[3].1[4], ROOT, "G14 runs at the root");
    let s = Duration::from_secs;
    assert_eq!(io.timeouts, [s(10), s(30), s(10), s(600), s(10)]);
    assert_eq!(r.branch.as_deref(), Some("feat/x"));
    assert!(!r.branch_deleted);
    assert_eq!(r.branch_kept_reason, None);
    assert_eq!(r.warnings, ["feat/x has 2 commits on no remote; the branch is kept"]);
    assert_eq!(r.leftover_path, None);
    assert_eq!(r.listing.map(|l| l.len()), Some(1));
}

#[test]
fn unpushed_warning_is_best_effort() {
    for (g13, want) in [
        (
            count(1),
            vec!["feat/x has 1 commit on no remote; the branch is kept".to_owned()],
        ),
        (count(0), vec![]),
        (out(128, "", "no"), vec![]),
        (out(0, "x\n", ""), vec![]),
        (Err(ExecError::Timeout), vec![]),
    ] {
        let mut io = Fake::new([listed(Some("feat/x"), ""), ok(), g13, ok(), main_only()]);
        let r = remove(&mut io, none, target(), &ask(false, false), exited).unwrap();
        assert_eq!(r.warnings, want);
    }
    let mut io = Fake::new([listed(None, ""), ok(), count(3), ok(), main_only()]);
    let r = remove(&mut io, none, target(), &ask(false, true), exited).unwrap();
    assert_eq!(r.warnings, ["the detached HEAD has 3 commits on no remote"]);
}

#[test]
fn guards_refuse_before_anything_changes() {
    // AC-WTREE-19: main, locked and the caller's own worktree are refused even with `--force`; nothing runs after
    // G3 and no terminal is closed.
    let never = |_: Duration| -> Result<bool, ErrorBody> { panic!("terminals closed before the guards passed") };
    let main = Target { path: ROOT, ..target() };
    let mut io = Fake::new([listed(Some("feat/x"), "")]);
    assert_eq!(
        remove(&mut io, none, main, &ask(true, false), never).unwrap_err().code,
        ErrorCode::IsMainWorktree
    );
    for (lock, reason) in [("locked usb\n", "(usb)"), ("locked\n", "locked")] {
        let mut io = Fake::new([listed(Some("feat/x"), lock)]);
        let e = remove(&mut io, none, target(), &ask(true, false), never).unwrap_err();
        assert_eq!(e.code, ErrorCode::LockedWorktree);
        assert!(e.message.ends_with(reason), "{}", e.message);
        assert_eq!(io.calls.len(), 1);
    }
    let inside = Target {
        caller_inside: true,
        ..target()
    };
    let mut io = Fake::new([listed(Some("feat/x"), "")]);
    assert_eq!(
        remove(&mut io, none, inside, &ask(true, false), never)
            .unwrap_err()
            .code,
        ErrorCode::CallerInside
    );
    let mut io = Fake::new([main_only()]);
    assert_eq!(
        remove(&mut io, none, target(), &ask(true, false), never)
            .unwrap_err()
            .code,
        ErrorCode::WorktreeNotFound
    );
    let mut io = Fake::new([out(128, "", "fatal")]);
    assert_eq!(
        remove(&mut io, none, target(), &ask(true, false), never)
            .unwrap_err()
            .code,
        ErrorCode::GitFailed
    );
}

#[test]
fn dirty_needs_force() {
    // AC-WTREE-19 (dirty) and AC-WTREE-20.
    let never = |_: Duration| -> Result<bool, ErrorBody> { panic!("terminals closed for a dirty worktree") };
    let status = "M  staged.txt\0 M work.txt\0?? new.txt\0UU both.txt\0";
    let mut io = Fake::new([listed(Some("feat/x"), ""), out(0, status, "")]);
    let e = remove(&mut io, none, target(), &ask(false, false), never).unwrap_err();
    assert_eq!(e.code, ErrorCode::DirtyWorktree);
    for part in ["1 staged", "1 unstaged", "1 untracked", "1 conflicted"] {
        assert!(e.message.contains(part), "{}", e.message);
    }
    assert!(e.hint.unwrap().contains("--force"));
    for g12 in [out(128, "", "bad"), Err(ExecError::Timeout)] {
        let mut io = Fake::new([listed(Some("feat/x"), ""), g12]);
        assert_eq!(
            remove(&mut io, none, target(), &ask(false, false), never)
                .unwrap_err()
                .code,
            ErrorCode::GitFailed
        );
    }
    // `--force` skips G12 and passes `--force` to G14.
    let mut io = Fake::new([listed(Some("feat/x"), ""), count(0), ok(), main_only()]);
    remove(&mut io, none, target(), &ask(true, false), exited).unwrap();
    assert_eq!(io.commands()[2], format!("worktree remove --force {WT}"));
}

#[test]
fn dirt_counts_by_the_acceptance_definition() {
    assert_eq!(dirt(b""), Dirt::default());
    assert!(!Dirt::default().is_dirty());
    let d = dirt(
        b"MM both\0R  new\0old\0C  copy\0src\0A  added\0 D gone\0?? u\0!! ignored\0AA c1\0DD c2\0AU c3\0UD c4\0UA c5\0DU c6\0x\0",
    );
    assert_eq!(
        d,
        Dirt {
            staged: 4,
            unstaged: 2,
            untracked: 1,
            conflicted: 6,
        }
    );
    for one in [
        Dirt {
            staged: 1,
            ..Dirt::default()
        },
        Dirt {
            unstaged: 1,
            ..Dirt::default()
        },
        Dirt {
            untracked: 1,
            ..Dirt::default()
        },
        Dirt {
            conflicted: 1,
            ..Dirt::default()
        },
    ] {
        assert!(one.is_dirty(), "{one:?}");
    }
    // A rename's source is skipped even when it looks like a record.
    assert_eq!(dirt(b"R  a\0?? b\0").untracked, 0);
}

#[test]
fn delete_branch_safe_d_only() {
    // AC-WTREE-23.
    // On no remote, yet merged: nothing is said to be kept when git deletes it.
    let mut io = Fake::new([listed(Some("feat/m"), ""), ok(), count(1), ok(), main_only(), ok()]);
    let r = remove(&mut io, none, target(), &ask(false, true), exited).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(io.commands()[5], "branch -d feat/m");
    assert_eq!(io.calls[5].1[4], ROOT);
    assert_eq!(io.timeouts[5], Duration::from_secs(10));
    assert_eq!((r.branch_deleted, r.branch_kept_reason), (true, None));

    for refused in [
        out(1, "", "error: the branch 'feat/m' is not fully merged"),
        Err(ExecError::Timeout),
    ] {
        let mut io = Fake::new([listed(Some("feat/m"), ""), ok(), count(1), ok(), main_only(), refused]);
        let r = remove(&mut io, none, target(), &ask(false, true), exited).unwrap();
        assert_eq!(
            (r.branch_deleted, r.branch_kept_reason),
            (false, Some(BranchKept::NotMerged))
        );
    }
    // R11: the default branch is never deleted, and git is not asked.
    let mut io = Fake::new([listed(Some("main"), ""), ok(), count(0), ok(), main_only()]);
    let r = remove(&mut io, none, target(), &ask(false, true), exited).unwrap();
    assert_eq!(
        (r.branch_deleted, r.branch_kept_reason),
        (false, Some(BranchKept::DefaultBranch))
    );
    assert_eq!(io.calls.len(), 5);
    // Detached: no branch, nothing to delete.
    let mut io = Fake::new([listed(None, ""), ok(), count(0), ok(), main_only()]);
    let r = remove(&mut io, none, target(), &ask(false, true), exited).unwrap();
    assert_eq!((r.branch, r.branch_deleted, r.branch_kept_reason), (None, false, None));
    assert_eq!(io.calls.len(), 5);
}

#[test]
fn leftover_path_reported_once() {
    // AC-WTREE-24: git fails to delete the directory but forgets the worktree → removed, with the leftover.
    let mut io = Fake::new([
        listed(Some("feat/x"), ""),
        ok(),
        count(0),
        out(1, "", "error: failed to delete '/src/app.worktrees/x'"),
        main_only(),
    ]);
    let r = remove(&mut io, |p| p == WT, target(), &ask(false, false), exited).unwrap();
    assert_eq!(r.leftover_path.as_deref(), Some(WT));
    assert_eq!(
        io.commands()
            .iter()
            .filter(|c| c.starts_with("worktree remove"))
            .count(),
        1
    );
    // Git still lists it: `git_failed` with git's stderr.
    let mut io = Fake::new([
        listed(Some("feat/x"), ""),
        ok(),
        count(0),
        out(128, "", "fatal: busy"),
        listed(Some("feat/x"), ""),
    ]);
    let e = remove(&mut io, none, target(), &ask(false, false), exited).unwrap_err();
    assert_eq!(e.code, ErrorCode::GitFailed);
    assert!(e.message.contains("fatal: busy"));
    // G14 could not run, or the listing after it failed: `git_failed`.
    let mut io = Fake::new([
        listed(Some("feat/x"), ""),
        ok(),
        count(0),
        Err(ExecError::Timeout),
        listed(Some("feat/x"), ""),
    ]);
    assert_eq!(
        remove(&mut io, none, target(), &ask(false, false), exited)
            .unwrap_err()
            .code,
        ErrorCode::GitFailed
    );
    let mut io = Fake::new([
        listed(Some("feat/x"), ""),
        ok(),
        count(0),
        out(1, "", "x"),
        out(128, "", ""),
    ]);
    assert_eq!(
        remove(&mut io, none, target(), &ask(false, false), exited)
            .unwrap_err()
            .code,
        ErrorCode::GitFailed
    );
    // G14 succeeded but the listing after it failed: removed, the model refreshes later.
    let mut io = Fake::new([listed(Some("feat/x"), ""), ok(), count(0), ok(), out(128, "", "")]);
    let r = remove(&mut io, none, target(), &ask(false, false), exited).unwrap();
    assert_eq!(r.listing, None);
}

#[test]
fn windows_paths_match_in_any_spelling() {
    let t = Target {
        root: r"C:\src\app",
        path: r"C:\src\app.worktrees\x",
        style: PathStyle::Windows,
        default_branch: None,
        caller_inside: false,
    };
    let g3 = "worktree C:/src/app\nHEAD 1\nbranch refs/heads/main\n\nworktree C:/src/app.worktrees/x\nHEAD 2\nbranch refs/heads/x\n\n";
    let mut io = Fake::new([
        out(0, g3, ""),
        ok(),
        count(0),
        ok(),
        out(0, "worktree C:/src/app\nHEAD 1\n\n", ""),
    ]);
    let r = remove(&mut io, none, t, &ask(false, false), exited).unwrap();
    assert_eq!(io.commands()[3], "worktree remove C:/src/app.worktrees/x");
    assert_eq!(r.branch.as_deref(), Some("x"));
}
