use std::time::Duration;

use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::worktree::WorktreeCreate;

use super::*;
use crate::exec::ExecError;
use crate::git::run::tests::{Fake, out};

const ROOT: &str = "/src/app";
const WT: &str = "/src/app.worktrees";

fn repo() -> Repo<'static> {
    Repo {
        root: ROOT,
        style: PathStyle::Posix,
    }
}

fn ask(name: &str) -> WorktreeCreate {
    WorktreeCreate {
        name: name.into(),
        ..WorktreeCreate::default()
    }
}

fn existing(name: &str, branch: &str) -> WorktreeCreate {
    WorktreeCreate {
        existing: Some(branch.into()),
        ..ask(name)
    }
}

/// G3 output: `(path, Some(branch) | None for detached)`.
fn g3(entries: &[(&str, Option<&str>)]) -> Result<crate::exec::ExecOutput, ExecError> {
    let mut text = String::new();
    for (path, branch) in entries {
        text += &format!("worktree {path}\nHEAD 1111111111111111111111111111111111111111\n");
        text += &match branch {
            Some(b) => format!("branch refs/heads/{b}\n\n"),
            None => "detached\n\n".to_owned(),
        };
    }
    out(0, &text, "")
}

fn main_only() -> Result<crate::exec::ExecOutput, ExecError> {
    g3(&[(ROOT, Some("main"))])
}

/// G4 output for these full refnames.
fn g4(refs: &[&str]) -> Result<crate::exec::ExecOutput, ExecError> {
    out(
        0,
        &refs.iter().map(|r| format!("{r}\0\0\0100\n")).collect::<String>(),
        "",
    )
}

fn std_refs() -> Result<crate::exec::ExecOutput, ExecError> {
    g4(&[
        "refs/heads/main",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
    ])
}

/// G9 accepting `branch`.
fn valid(branch: &str) -> Result<crate::exec::ExecOutput, ExecError> {
    out(0, &format!("{branch}\n"), "")
}

/// G8 output with `origin/HEAD → origin/main`.
fn origin_main() -> Result<crate::exec::ExecOutput, ExecError> {
    out(
        0,
        "refs/remotes/origin/HEAD\0refs/remotes/origin/main\nrefs/remotes/origin/main\0\n",
        "",
    )
}

fn ok() -> Result<crate::exec::ExecOutput, ExecError> {
    out(0, "", "")
}

fn none(_: &str) -> bool {
    false
}

#[test]
fn fetch_timeout_continues() {
    // AC-WTREE-03: a G10 that never returns is killed at the fixed 10 s; creation goes on with `fetched:false`.
    let path = format!("{WT}/feat-off");
    let mut io = Fake::new([
        valid("feat/off"),
        main_only(),
        std_refs(),
        origin_main(),
        Err(ExecError::Timeout),
        ok(),
        g3(&[(ROOT, Some("main")), (&path, Some("feat/off"))]),
    ]);
    let made = create(&mut io, none, repo(), &ask("feat/off")).unwrap();
    assert_eq!(
        (made.created, made.fetched, made.base.as_deref()),
        (true, false, Some("origin/main"))
    );
    let fetch = &io.calls[4];
    assert_eq!(fetch.1[5..], ["fetch", "--quiet", "--no-tags", "origin", "main"]);
    let (g10_at, g11_at) = (fetch.0, io.calls[5].0);
    assert_eq!(g11_at - g10_at, FETCH_TIMEOUT);
    assert!(g11_at - g10_at <= Duration::from_millis(10_100));
    assert_eq!(io.calls[5].1[5..7], ["worktree", "add"]);
}

#[test]
fn new_branch_from_fetched_origin_default() {
    // AC-WTREE-01: validate, list, refs, probe, fetch, add with `--no-track`, list again.
    let path = format!("{WT}/feat-login");
    let after = g3(&[(ROOT, Some("main")), (&path, Some("feat/login"))]);
    let mut io = Fake::new([
        valid("feat/login"),
        main_only(),
        std_refs(),
        origin_main(),
        ok(),
        ok(),
        after,
    ]);
    let made = create(&mut io, none, repo(), &ask("feat/login")).unwrap();
    assert_eq!(
        io.commands(),
        [
            "check-ref-format --branch feat/login",
            "worktree list --porcelain",
            &format!("for-each-ref {} refs/heads refs/remotes/origin", script::REFS_FORMAT),
            "for-each-ref --format=%(refname)%00%(symref) refs/remotes/origin/HEAD refs/remotes/origin/main \
             refs/remotes/origin/master refs/heads/main refs/heads/master",
            "fetch --quiet --no-tags origin main",
            &format!("worktree add --no-track -b feat/login {path} origin/main"),
            "worktree list --porcelain",
        ]
    );
    assert_eq!(io.calls[0].1.len(), 8);
    assert_eq!(
        (made.created, made.branch_created, made.base.as_deref(), made.fetched),
        (true, true, Some("origin/main"), true)
    );
    assert_eq!(made.path, path);
    assert_eq!(made.listing.len(), 2);
}

#[test]
fn requests_carry_their_table_timeouts() {
    // AC-WTREE-02: a failed fetch is best-effort.
    let mut io = Fake::new([
        valid("x"),
        main_only(),
        std_refs(),
        origin_main(),
        out(1, "", "offline"),
        ok(),
        main_only(),
    ]);
    let made = create(&mut io, none, repo(), &ask("x")).unwrap();
    assert!(!made.fetched);
    let s = Duration::from_secs;
    assert_eq!(io.timeouts, [s(5), s(10), s(10), s(5), s(10), s(600), s(10)]);
}

#[test]
fn fetch_runs_only_for_an_origin_default() {
    // AC-WTREE-04: a local default (no origin) runs no fetch; neither does `--from`.
    let mut io = Fake::new([
        valid("x"),
        main_only(),
        g4(&["refs/heads/main"]),
        out(0, "refs/heads/main\0\n", ""),
        ok(),
        main_only(),
    ]);
    let made = create(&mut io, none, repo(), &ask("x")).unwrap();
    assert_eq!((made.base.as_deref(), made.fetched), (Some("main"), false));
    assert_eq!(io.commands()[4], format!("worktree add --no-track -b x {WT}/x main"));

    let from = WorktreeCreate {
        from: Some("v1.0".into()),
        ..ask("y")
    };
    let mut io = Fake::new([valid("y"), main_only(), std_refs(), ok(), ok(), main_only()]);
    let made = create(&mut io, none, repo(), &from).unwrap();
    assert_eq!((made.base.as_deref(), made.fetched), (Some("v1.0"), false));
    assert_eq!(
        io.commands()[3],
        "rev-parse --verify --quiet --end-of-options v1.0^{commit}"
    );
    assert_eq!(io.commands()[4], format!("worktree add --no-track -b y {WT}/y v1.0"));
}

#[test]
fn head_fallback_names_the_main_branch_or_commit() {
    // R10: no default ref at all → what the main checkout's HEAD names; a failed probe falls back the same way.
    for probe in [ok(), out(1, "", "boom"), Err(ExecError::Timeout)] {
        let mut io = Fake::new([
            valid("x"),
            g3(&[(ROOT, Some("trunk"))]),
            g4(&[]),
            probe,
            ok(),
            main_only(),
        ]);
        let made = create(&mut io, none, repo(), &ask("x")).unwrap();
        assert_eq!(made.base.as_deref(), Some("trunk"));
    }
    let mut io = Fake::new([valid("x"), g3(&[(ROOT, None)]), g4(&[]), ok(), ok(), main_only()]);
    let made = create(&mut io, none, repo(), &ask("x")).unwrap();
    assert_eq!(made.base.as_deref(), Some("1111111111111111111111111111111111111111"));
}

#[test]
fn from_must_name_a_commit() {
    let from = WorktreeCreate {
        from: Some("does-not-exist".into()),
        ..ask("y")
    };
    let mut io = Fake::new([valid("y"), main_only(), std_refs(), out(1, "", "")]);
    assert_eq!(
        create(&mut io, none, repo(), &from).unwrap_err().code,
        ErrorCode::InvalidBranch
    );
    assert_eq!(io.calls.len(), 4, "nothing is added");
    let mut io = Fake::new([valid("y"), main_only(), std_refs(), Err(ExecError::Timeout)]);
    assert_eq!(
        create(&mut io, none, repo(), &from).unwrap_err().code,
        ErrorCode::GitFailed
    );
}

/// G8's probe as the create flow runs it.
const PROBE: &str = "for-each-ref --format=%(refname)%00%(symref) refs/remotes/origin/HEAD refs/remotes/origin/main \
                     refs/remotes/origin/master refs/heads/main refs/heads/master";

#[test]
fn from_the_remote_default_is_fetched_first() {
    // D33 (E2E-01): `--from origin/main` (the app's Create row) gets the default's fresh base: probe, a
    // best-effort fetch, then the ref resolved; another origin branch, or `origin/main` when the default is
    // local, is used as given.
    let from = |r: &str| WorktreeCreate {
        from: Some(r.into()),
        ..ask("y")
    };
    for (fetch, fetched) in [(ok(), true), (out(1, "", "offline"), false)] {
        let mut io = Fake::new([
            valid("y"),
            main_only(),
            std_refs(),
            origin_main(),
            fetch,
            ok(),
            ok(),
            main_only(),
        ]);
        let made = create(&mut io, none, repo(), &from("origin/main")).unwrap();
        assert_eq!((made.base.as_deref(), made.fetched), (Some("origin/main"), fetched));
        assert_eq!(
            io.commands()[3..7],
            [
                PROBE,
                "fetch --quiet --no-tags origin main",
                "rev-parse --verify --quiet --end-of-options origin/main^{commit}",
                &format!("worktree add --no-track -b y {WT}/y origin/main"),
            ]
        );
    }

    let mut io = Fake::new([
        valid("y"),
        main_only(),
        std_refs(),
        origin_main(),
        ok(),
        ok(),
        main_only(),
    ]);
    let made = create(&mut io, none, repo(), &from("origin/dev")).unwrap();
    assert_eq!((made.base.as_deref(), made.fetched), (Some("origin/dev"), false));
    assert_eq!(
        io.commands()[3..5],
        [PROBE, "rev-parse --verify --quiet --end-of-options origin/dev^{commit}"]
    );

    let local_default = out(0, "refs/heads/main\0\n", "");
    let mut io = Fake::new([
        valid("y"),
        main_only(),
        std_refs(),
        local_default,
        ok(),
        ok(),
        main_only(),
    ]);
    let made = create(&mut io, none, repo(), &from("origin/main")).unwrap();
    assert!(!made.fetched);
    assert_eq!(
        io.commands()[4],
        "rev-parse --verify --quiet --end-of-options origin/main^{commit}"
    );
}

#[test]
fn invalid_branches_stop_before_git_changes_anything() {
    // AC-WTREE-07: G9 refuses, or rewrites the name (`@{-1}`).
    for answer in [
        out(128, "", "fatal: 'a b' is not a valid branch name"),
        out(0, "main\n", ""),
    ] {
        let bad = WorktreeCreate {
            branch: Some("@{-1}".into()),
            ..ask("ok")
        };
        let mut io = Fake::new([answer]);
        assert_eq!(
            create(&mut io, none, repo(), &bad).unwrap_err().code,
            ErrorCode::InvalidBranch
        );
        assert_eq!(io.calls.len(), 1);
    }
    let mut io = Fake::new([Err(ExecError::Spawn("gone".into()))]);
    assert_eq!(
        create(&mut io, none, repo(), &ask("x")).unwrap_err().code,
        ErrorCode::GitMissing
    );
    // `///` is refused before any git.
    let mut io = Fake::new([]);
    assert_eq!(
        create(&mut io, none, repo(), &ask("///")).unwrap_err().code,
        ErrorCode::InvalidName
    );
}

#[test]
fn checked_out_anywhere_is_reused() {
    // AC-WTREE-13: the branch is checked out outside `app.worktrees/` → that worktree, nothing added or fetched.
    let listed = || g3(&[(ROOT, Some("main")), ("/elsewhere/y", Some("feat/y"))]);
    let refs = || g4(&["refs/heads/main", "refs/heads/feat/y"]);
    for asked in [
        existing("y", "feat/y"),
        WorktreeCreate {
            branch: Some("feat/y".into()),
            ..ask("y")
        },
    ] {
        let new = asked.existing.is_none();
        let mut answers = Vec::new();
        if new {
            answers.push(valid("feat/y"));
        }
        answers.extend([listed(), refs()]);
        let mut io = Fake::new(answers);
        let made = create(&mut io, |_| true, repo(), &asked).unwrap();
        assert_eq!(
            (
                made.created,
                made.branch_created,
                made.path.as_str(),
                made.base,
                made.fetched
            ),
            (false, false, "/elsewhere/y", None, false)
        );
        assert_eq!(made.listing.len(), 2);
    }
    // `--existing main` while main is the main checkout's: the main worktree.
    let mut io = Fake::new([main_only(), std_refs()]);
    let made = create(&mut io, none, repo(), &existing("m", "main")).unwrap();
    assert_eq!((made.created, made.path.as_str()), (false, ROOT));
}

#[test]
fn new_branch_name_taken() {
    // AC-WTREE-12, R7: a local branch with no checkout is not a new branch.
    let mut io = Fake::new([
        valid("feat/z"),
        main_only(),
        g4(&["refs/heads/main", "refs/heads/feat/z"]),
    ]);
    let e = create(&mut io, none, repo(), &ask("feat/z")).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidBranch);
    assert_eq!(e.hint.as_deref(), Some("--existing feat/z"));
    assert_eq!(io.calls.len(), 3);
}

#[test]
fn existing_local_branch() {
    // AC-WTREE-10.
    let path = format!("{WT}/x");
    let mut io = Fake::new([
        main_only(),
        g4(&["refs/heads/main", "refs/heads/feat/x"]),
        ok(),
        main_only(),
    ]);
    let made = create(&mut io, none, repo(), &existing("x", "feat/x")).unwrap();
    assert_eq!(io.commands()[2], format!("worktree add {path} feat/x"));
    assert_eq!(
        (made.created, made.branch_created, made.base, made.fetched, made.path),
        (true, false, None, false, path)
    );
}

#[test]
fn remote_branch_makes_a_tracking_branch() {
    // AC-WTREE-11.
    let path = format!("{WT}/topic");
    let refs = || g4(&["refs/heads/main", "refs/remotes/origin/topic"]);
    for name in ["origin/topic", "topic"] {
        let mut io = Fake::new([main_only(), refs(), valid("topic"), ok(), main_only()]);
        let made = create(&mut io, none, repo(), &existing("topic", name)).unwrap();
        assert_eq!(io.commands()[2], "check-ref-format --branch topic");
        assert_eq!(
            io.commands()[3],
            format!("worktree add --track -b topic {path} origin/topic")
        );
        assert_eq!((made.created, made.branch_created, made.base), (true, true, None));
    }
    // R9: a local `topic` is used as it is.
    let mut io = Fake::new([
        main_only(),
        g4(&["refs/heads/topic", "refs/remotes/origin/topic"]),
        ok(),
        main_only(),
    ]);
    let made = create(&mut io, none, repo(), &existing("topic", "origin/topic")).unwrap();
    assert_eq!(io.commands()[2], format!("worktree add {path} topic"));
    assert!(!made.branch_created);
    // A remote name git refuses as a local branch (`origin/HEAD` → `HEAD`).
    let mut io = Fake::new([main_only(), g4(&["refs/remotes/origin/HEAD"]), out(128, "", "bad")]);
    assert_eq!(
        create(&mut io, none, repo(), &existing("h", "origin/HEAD"))
            .unwrap_err()
            .code,
        ErrorCode::InvalidBranch
    );
    for missing in ["origin/nope", "nope"] {
        let mut io = Fake::new([main_only(), refs()]);
        let e = create(&mut io, none, repo(), &existing("n", missing)).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidBranch, "{missing}");
    }
}

#[test]
fn path_exists_creates_nothing() {
    // AC-WTREE-09.
    let path = format!("{WT}/feat-login");
    let mut io = Fake::new([valid("feat/login"), main_only(), std_refs()]);
    let e = create(&mut io, |p| p == path, repo(), &ask("feat/login")).unwrap_err();
    assert_eq!(e.code, ErrorCode::PathExists);
    assert!(e.message.contains(&path));
    assert_eq!(io.calls.len(), 3, "no fetch, no add");
}

#[test]
fn git_failures_are_git_failed() {
    let add_fails = [valid("x"), main_only(), std_refs(), origin_main(), ok()];
    let mut io = Fake::new(
        add_fails
            .clone()
            .into_iter()
            .chain([out(128, "", "fatal: invalid reference: main")]),
    );
    let e = create(&mut io, none, repo(), &ask("x")).unwrap_err();
    assert_eq!(e.code, ErrorCode::GitFailed);
    assert!(e.message.contains("invalid reference"), "{}", e.message);
    let mut io = Fake::new(add_fails.clone().into_iter().chain([Err(ExecError::Timeout)]));
    assert_eq!(
        create(&mut io, none, repo(), &ask("x")).unwrap_err().code,
        ErrorCode::GitFailed
    );
    let mut io = Fake::new(add_fails.into_iter().chain([ok(), out(128, "", "")]));
    assert_eq!(
        create(&mut io, none, repo(), &ask("x")).unwrap_err().code,
        ErrorCode::GitFailed
    );
    for refs in [
        out(128, "", "bad"),
        out(0, "only-one-field\n", ""),
        Err(ExecError::Timeout),
    ] {
        let mut io = Fake::new([valid("x"), main_only(), refs]);
        assert_eq!(
            create(&mut io, none, repo(), &ask("x")).unwrap_err().code,
            ErrorCode::GitFailed
        );
    }
    // A main checkout that names nothing at all.
    let mut io = Fake::new([valid("x"), out(0, "worktree /src/app\n\n", ""), g4(&[]), ok()]);
    assert_eq!(
        create(&mut io, none, repo(), &ask("x")).unwrap_err().code,
        ErrorCode::GitFailed
    );
}

#[test]
fn requested_sources_and_flag_combinations() {
    assert_eq!(
        requested(&ask("feat/a")).unwrap(),
        Source::New {
            branch: "feat/a".into(),
            from: None
        }
    );
    let named = WorktreeCreate {
        branch: Some("b".into()),
        from: Some("v1".into()),
        ..ask("a")
    };
    assert_eq!(
        requested(&named).unwrap(),
        Source::New {
            branch: "b".into(),
            from: Some("v1".into())
        }
    );
    assert_eq!(requested(&existing("a", "x")).unwrap(), Source::Local("x".into()));
    for bad in [
        WorktreeCreate {
            branch: Some("b".into()),
            ..existing("a", "x")
        },
        WorktreeCreate {
            from: Some("z".into()),
            ..existing("a", "x")
        },
        WorktreeCreate {
            prompt: Some("hi".into()),
            ..ask("a")
        },
    ] {
        assert_eq!(requested(&bad).unwrap_err().code, ErrorCode::BadRequest, "{bad:?}");
    }
    let with_agent = |prompt: Option<&str>| WorktreeCreate {
        agent: Some("claude".into()),
        prompt: prompt.map(Into::into),
        ..ask("a")
    };
    for agent in [with_agent(None), with_agent(Some("hi"))] {
        assert_eq!(requested(&agent).unwrap(), requested(&ask("a")).unwrap());
    }
}

#[test]
fn default_base_order() {
    // AC-WTREE-05 (the probe's order is `resolve::default_ref`'s) and R10.
    let main = [Worktree {
        path: ROOT.into(),
        head: Some("abc".into()),
        branch: Some("refs/heads/trunk".into()),
        ..Worktree::default()
    }];
    let origin = default_base(Some("refs/remotes/origin/develop"), &main).unwrap();
    assert_eq!(
        (origin.clone(), origin.name()),
        (Base::Origin("develop".into()), "origin/develop".to_owned())
    );
    let local = default_base(Some("refs/heads/master"), &main).unwrap();
    assert_eq!(
        (local.clone(), local.name()),
        (Base::Named("master".into()), "master".to_owned())
    );
    assert_eq!(default_base(None, &main), Some(Base::Named("trunk".into())));
    let detached = [Worktree {
        branch: None,
        ..main[0].clone()
    }];
    assert_eq!(default_base(None, &detached), Some(Base::Named("abc".into())));
    assert_eq!(default_base(None, &[]), None);
}

#[test]
fn sibling_location_only() {
    // AC-WTREE-08.
    assert_eq!(
        sibling("/src/app", "feat-login", PathStyle::Posix),
        "/src/app.worktrees/feat-login"
    );
    assert_eq!(sibling("/src/app/", "x", PathStyle::Posix), "/src/app.worktrees/x");
    assert_eq!(sibling("/app", "x", PathStyle::Posix), "/app.worktrees/x");
    assert_eq!(
        sibling(r"C:\src\app", "feat-login", PathStyle::Windows),
        r"C:\src\app.worktrees\feat-login"
    );
    // A Windows root slugs device names.
    let windows = Repo {
        root: r"C:\src\app",
        style: PathStyle::Windows,
    };
    let mut io = Fake::new([valid("CON"), g3(&[(r"C:/src/app", Some("main"))]), std_refs()]);
    let e = create(&mut io, |p| p == r"C:\src\app.worktrees\CON_", windows, &ask("CON")).unwrap_err();
    assert_eq!(e.code, ErrorCode::PathExists);
}

/// After `git init` there is no commit a branch could start from, and git's own words for it say nothing to a user.
#[test]
fn a_repository_without_a_commit_says_so() {
    let unborn = || {
        let zeros = "0".repeat(40);
        out(
            0,
            &format!("worktree {ROOT}\nHEAD {zeros}\nbranch refs/heads/main\n\n"),
            "",
        )
    };
    let from = |from: &str| WorktreeCreate {
        from: Some(from.into()),
        ..ask("x")
    };
    let missing = || out(1, "", "");
    for (ask, refs, answers) in [
        (ask("x"), g4(&[]), vec![ok()]),
        (from("main"), g4(&[]), vec![missing()]),
        (from("HEAD"), g4(&[]), vec![missing()]),
        (ask("x"), g4(&["refs/heads/other"]), vec![ok()]),
    ] {
        let others = refs.as_ref().is_ok_and(|refs| !refs.stdout.is_empty());
        let mut io = Fake::new([valid("x"), unborn(), refs].into_iter().chain(answers));
        let err = create(&mut io, none, repo(), &ask).unwrap_err();
        assert_eq!(err.code, ErrorCode::GitFailed);
        let want = if others {
            "app is on a branch that has no commit yet. Commit once, or choose the branch to start from."
        } else {
            "app has no commit yet. Commit once, then create the worktree."
        };
        assert_eq!(err.message, want);
    }
    // A name that is none stays one.
    let mut io = Fake::new([valid("x"), unborn(), g4(&[]), missing()]);
    let err = create(&mut io, none, repo(), &from("nope")).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidBranch);
}
