//! `worktree create` against real git and a real daemon (M2.P1, M2.P9): the default new branch from a fetched
//! `origin/<default>` (AC-WTREE-01), best-effort fetch (02), base fallbacks (04), the default-branch probe order
//! (05), invalid names and flags (07), the sibling location (08), path conflicts (09), existing local (10) and
//! remote (11) branches, a taken new-branch name (12), reuse of a checkout anywhere (13) and concurrent creates
//! (14), and a worktree listed midway through a plain `git worktree add` being listed again (M2.P9). The daemon's
//! `git` is the testkit's `git-shim` (`just e2e-build`).
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::fs;
use std::path::{Path, PathBuf};

use git_fixture::{Repo, git_command, output, s, subcommand, tree_digest};
use serde_json::{Value, json};
use zookeepr_proto::frame::{Frame, Kind};
use zookeepr_testkit::{Hold, Instance, PATIENCE, TestApp, wait_for};

fn instance() -> Instance {
    git_fixture::serve(Instance::builder().git_shim())
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

#[track_caller]
fn err(inst: &Instance, args: &[&str], code: &str) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_err(code).clone()
}

/// The fixture at `<inst>/t/<case>/src/app`, added as a project; returns the repo and the project id.
fn project(inst: &Instance, case: &str) -> (Repo, String) {
    let repo = Repo::new(&inst.path("t").join(case));
    let p = ok(inst, &["project", "add", &s(&repo.root)]);
    (repo, p["id"].as_str().unwrap().to_owned())
}

/// `<repo-parent>/app.worktrees/<slug>`.
fn sibling(repo: &Repo, slug: &str) -> PathBuf {
    repo.root.parent().unwrap().join("app.worktrees").join(slug)
}

/// Adds a commit to `origin` that the clone has not fetched; returns its id.
fn push_upstream_commit(repo: &Repo) -> String {
    let pusher = repo.base.join("pusher");
    repo.git(&repo.base, &["clone", "-q", "origin.git", &s(&pusher)]);
    repo.commit(&pusher, "upstream.txt");
    repo.git(&pusher, &["push", "-q", "origin", "main"]);
    repo.git(&pusher, &["rev-parse", "HEAD"]).trim().to_owned()
}

/// The shim lines of git subcommand `sub`.
fn calls(inst: &Instance, sub: &str) -> Vec<Value> {
    inst.git_shim_log()
        .into_iter()
        .filter(|l| subcommand(l) == sub)
        .collect()
}

fn argv(line: &Value) -> Vec<String> {
    line["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_owned())
        .collect()
}

fn has_run(line: &Value, words: &[&str]) -> bool {
    argv(line).windows(words.len()).any(|w| w == words)
}

fn head(repo: &Repo, dir: &Path) -> String {
    repo.git(dir, &["rev-parse", "HEAD"]).trim().to_owned()
}

fn branches(repo: &Repo) -> String {
    repo.git(&repo.root, &["branch", "--list"])
}

#[test]
fn default_new_branch_from_fetched_origin_default() {
    // AC-WTREE-01.
    let inst = instance();
    let (repo, _) = project(&inst, "a");
    let n = push_upstream_commit(&repo);
    let made = ok(&inst, &["worktree", "create", "feat/login", "--project", "app"]);
    let path = sibling(&repo, "feat-login");
    assert_eq!(
        (
            &made["created"],
            &made["branch_created"],
            &made["base"],
            &made["fetched"],
            &made["focused"]
        ),
        (
            &Value::Bool(true),
            &Value::Bool(true),
            &Value::from("origin/main"),
            &Value::Bool(true),
            &Value::Bool(false)
        )
    );
    assert_eq!(made["worktree"]["path"], s(&path));
    assert_eq!(made["worktree"]["branch"], "feat/login");
    assert_eq!(made["worktree"]["main"], false);
    assert!(made["worktree"]["id"].as_str().unwrap().starts_with("w_"));
    assert_eq!(head(&repo, &path), n);
    let upstream = output(&mut git_command(
        &repo.base,
        &repo.root,
        &["rev-parse", "feat/login@{u}"],
    ));
    assert!(!upstream.status.success(), "feat/login has no upstream");
    let log = inst.git_shim_log();
    let fetch = log
        .iter()
        .position(|l| {
            has_run(
                l,
                &["-C", &s(&repo.root), "fetch", "--quiet", "--no-tags", "origin", "main"],
            )
        })
        .expect("fetch in the shim log");
    let add = log
        .iter()
        .position(|l| has_run(l, &["worktree", "add", "--no-track", "-b", "feat/login"]))
        .expect("worktree add in the shim log");
    assert!(fetch < add);
    // The new worktree is listed.
    let list = ok(&inst, &["worktree", "list", "--project", "app"]);
    assert!(list.as_array().unwrap().iter().any(|w| w["path"] == s(&path)));
}

#[test]
fn offline_fetch_still_creates() {
    // AC-WTREE-02.
    let inst = instance();
    let (repo, _) = project(&inst, "a");
    let stale = head(&repo, &repo.root);
    let missing = repo.base.join("missing.git");
    repo.git(&repo.root, &["remote", "set-url", "origin", &s(&missing)]);
    let made = ok(&inst, &["worktree", "create", "feat/off", "--project", "app"]);
    assert_eq!(
        (&made["fetched"], &made["base"]),
        (&Value::Bool(false), &Value::from("origin/main"))
    );
    assert_eq!(head(&repo, &sibling(&repo, "feat-off")), stale);
}

#[test]
fn base_resolution_without_fetch() {
    // AC-WTREE-04.
    let inst = instance();
    let (repo, _) = project(&inst, "a");
    repo.git(&repo.root, &["tag", "v1.0", "HEAD~1"]);
    let made = ok(
        &inst,
        &["worktree", "create", "t", "--project", "app", "--from", "v1.0"],
    );
    assert_eq!(made["base"], "v1.0");
    let tagged = repo.git(&repo.root, &["rev-parse", "v1.0^{commit}"]);
    assert_eq!(head(&repo, &sibling(&repo, "t")), tagged.trim());
    assert!(calls(&inst, "fetch").is_empty(), "--from never fetches");

    let e = err(
        &inst,
        &[
            "worktree",
            "create",
            "u",
            "--project",
            "app",
            "--from",
            "does-not-exist",
        ],
        "invalid_branch",
    );
    assert!(e["message"].as_str().unwrap().contains("does-not-exist"));
    assert!(!sibling(&repo, "u").exists());
    assert!(!branches(&repo).contains(" u\n"));

    // No origin: the local default, no fetch.
    repo.git(&repo.root, &["remote", "remove", "origin"]);
    let made = ok(&inst, &["worktree", "create", "l", "--project", "app"]);
    assert_eq!(
        (&made["base"], &made["fetched"]),
        (&Value::from("main"), &Value::Bool(false))
    );
    assert!(calls(&inst, "fetch").is_empty());

    // No origin and only `trunk`: the main checkout's branch (R10).
    let trunk = inst.path("t").join("trunk").join("app");
    fs::create_dir_all(&trunk).unwrap();
    repo.git(&trunk, &["init", "-q", "-b", "trunk"]);
    repo.commit(&trunk, "a.txt");
    let p = ok(&inst, &["project", "add", &s(&trunk)]);
    let id = p["id"].as_str().unwrap();
    let made = ok(&inst, &["worktree", "create", "x", "--project", id]);
    assert_eq!(made["base"], "trunk");

    // Unborn: `git_failed`, no directory, no branch.
    let unborn = inst.path("t").join("unborn").join("app");
    fs::create_dir_all(&unborn).unwrap();
    repo.git(&unborn, &["init", "-q", "-b", "main"]);
    let p = ok(&inst, &["project", "add", &s(&unborn)]);
    let id = p["id"].as_str().unwrap();
    let e = err(&inst, &["worktree", "create", "x", "--project", id], "git_failed");
    let said = "app has no commit yet. Commit once, then create the worktree.";
    assert_eq!(e["message"], said);
    assert!(!unborn.parent().unwrap().join("app.worktrees").join("x").exists());
    assert!(repo.git(&unborn, &["branch", "--list"]).is_empty());
}

#[test]
fn default_base_probe_order() {
    // AC-WTREE-05: each case in its own clone.
    let inst = instance();
    let base_of = |case: &str, setup: &dyn Fn(&Repo)| -> Value {
        let repo = Repo::new(&inst.path("t").join(case));
        setup(&repo);
        let p = ok(&inst, &["project", "add", &s(&repo.root)]);
        let made = ok(
            &inst,
            &["worktree", "create", "x", "--project", p["id"].as_str().unwrap()],
        );
        made["base"].clone()
    };
    let develop = |r: &Repo| {
        r.git(&r.root, &["update-ref", "refs/remotes/origin/develop", "HEAD"]);
        r.git(
            &r.root,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/develop",
            ],
        );
    };
    assert_eq!(base_of("develop", &develop), "origin/develop");
    let no_head = |r: &Repo| {
        r.git(&r.root, &["update-ref", "refs/remotes/origin/master", "HEAD"]);
        r.git(&r.root, &["symbolic-ref", "--delete", "refs/remotes/origin/HEAD"]);
    };
    assert_eq!(base_of("nohead", &no_head), "origin/main");
    let master = |r: &Repo| {
        r.git(&r.root, &["update-ref", "refs/remotes/origin/master", "HEAD"]);
        r.git(&r.root, &["symbolic-ref", "--delete", "refs/remotes/origin/HEAD"]);
        r.git(&r.root, &["update-ref", "-d", "refs/remotes/origin/main"]);
    };
    assert_eq!(base_of("master", &master), "origin/master");
    let local_main = |r: &Repo| {
        r.git(&r.root, &["remote", "remove", "origin"]);
    };
    assert_eq!(base_of("localmain", &local_main), "main");
    let local_master = |r: &Repo| {
        r.git(&r.root, &["remote", "remove", "origin"]);
        r.git(&r.root, &["branch", "-m", "main", "master"]);
    };
    assert_eq!(base_of("localmaster", &local_master), "master");
}

#[test]
fn invalid_names_and_flag_combinations() {
    // AC-WTREE-07.
    let inst = instance();
    let (repo, _) = project(&inst, "a");
    err(
        &inst,
        &["worktree", "create", "///", "--project", "app"],
        "invalid_name",
    );
    let before = branches(&repo);
    for bad in ["bad..name", "-x", "x.lock", "a b", "a~b"] {
        let flag = format!("--branch={bad}");
        err(
            &inst,
            &["worktree", "create", "ok", "--project", "app", &flag],
            "invalid_branch",
        );
    }
    assert!(!sibling(&repo, "ok").exists());
    assert_eq!(branches(&repo), before);
    assert!(
        calls(&inst, "worktree")
            .iter()
            .all(|l| !has_run(l, &["worktree", "add"]))
    );
    for argv in [
        ["worktree", "create", "ok", "--branch", "x", "--existing", "y"],
        ["worktree", "create", "ok", "--existing", "y", "--from", "z"],
    ] {
        let out = inst.cli().args(argv).run();
        assert_eq!(out.exit, 2, "{argv:?}: {out:?}");
    }
}

#[test]
fn sibling_location_only() {
    // AC-WTREE-08 (on Windows the root is `C:\…`, so the same assertions cover `C:\src\app.worktrees\…`).
    let inst = instance();
    let (repo, _) = project(&inst, "a");
    let made = ok(&inst, &["worktree", "create", "feat/login", "--project", "app"]);
    let want = sibling(&repo, "feat-login");
    assert_eq!(made["worktree"]["path"], s(&want));
    assert!(want.is_dir());
    if cfg!(windows) {
        assert!(
            made["worktree"]["path"]
                .as_str()
                .unwrap()
                .contains(r"\app.worktrees\feat-login")
        );
    }
}

#[test]
fn path_exists_rolls_back_nothing_created() {
    // AC-WTREE-09.
    let inst = instance();
    let (repo, _) = project(&inst, "a");
    let taken = sibling(&repo, "feat-login");
    fs::create_dir_all(&taken).unwrap();
    fs::write(taken.join("mine.txt"), "mine").unwrap();
    let digest = tree_digest(&taken);
    let listed = repo.git(&repo.root, &["worktree", "list", "--porcelain"]);
    err(
        &inst,
        &["worktree", "create", "feat/login", "--project", "app"],
        "path_exists",
    );
    assert!(repo.git(&repo.root, &["branch", "--list", "feat/login"]).is_empty());
    assert_eq!(tree_digest(&taken), digest);
    assert_eq!(repo.git(&repo.root, &["worktree", "list", "--porcelain"]), listed);
}

#[test]
fn existing_local_branch() {
    // AC-WTREE-10.
    let inst = instance();
    let (repo, _) = project(&inst, "a");
    repo.git(&repo.root, &["branch", "feat/x", "HEAD~1"]);
    let tip = repo.git(&repo.root, &["rev-parse", "feat/x"]);
    let made = ok(
        &inst,
        &["worktree", "create", "x", "--project", "app", "--existing", "feat/x"],
    );
    assert_eq!(
        (&made["created"], &made["branch_created"]),
        (&Value::Bool(true), &Value::Bool(false))
    );
    let path = sibling(&repo, "x");
    assert_eq!(head(&repo, &path), tip.trim());
    let log = inst.git_shim_log();
    assert!(
        log.iter()
            .any(|l| has_run(l, &["worktree", "add", &s(&path), "feat/x"]))
    );
    assert!(
        log.iter()
            .all(|l| !has_run(l, &["worktree", "add", "-b"]) && !has_run(l, &["--no-track"]))
    );
    assert!(calls(&inst, "fetch").is_empty());
    assert!(calls(&inst, "config").is_empty(), "nothing is written to git config");
}

#[test]
fn remote_branch_creates_tracking_branch() {
    // AC-WTREE-11.
    let inst = instance();
    let (repo, _) = project(&inst, "a");
    repo.git(&repo.root, &["push", "-q", "origin", "HEAD:refs/heads/topic"]);
    repo.git(&repo.root, &["fetch", "-q", "origin"]);
    let made = ok(
        &inst,
        &[
            "worktree",
            "create",
            "topic",
            "--project",
            "app",
            "--existing",
            "origin/topic",
        ],
    );
    assert_eq!(made["branch_created"], true);
    assert_eq!(
        repo.git(&repo.root, &["rev-parse", "--abbrev-ref", "topic@{u}"]).trim(),
        "origin/topic"
    );
    let path = sibling(&repo, "topic");
    assert!(inst.git_shim_log().iter().any(|l| has_run(
        l,
        &["worktree", "add", "--track", "-b", "topic", &s(&path), "origin/topic"]
    )));

    // A local branch of that name is used as it is (R9).
    repo.git(&repo.root, &["push", "-q", "origin", "HEAD:refs/heads/side"]);
    repo.git(&repo.root, &["fetch", "-q", "origin"]);
    repo.git(&repo.root, &["branch", "--no-track", "side", "HEAD~1"]);
    let made = ok(
        &inst,
        &[
            "worktree",
            "create",
            "side",
            "--project",
            "app",
            "--existing",
            "origin/side",
        ],
    );
    assert_eq!(made["branch_created"], false);
    let upstream = output(&mut git_command(&repo.base, &repo.root, &["rev-parse", "side@{u}"]));
    assert!(!upstream.status.success(), "the local side keeps having no upstream");

    err(
        &inst,
        &[
            "worktree",
            "create",
            "nope",
            "--project",
            "app",
            "--existing",
            "origin/nope",
        ],
        "invalid_branch",
    );
}

#[test]
fn new_branch_name_taken() {
    // AC-WTREE-12.
    let inst = instance();
    let (repo, _) = project(&inst, "a");
    repo.git(&repo.root, &["branch", "feat/z", "HEAD~1"]);
    let tip = repo.git(&repo.root, &["rev-parse", "feat/z"]);
    let e = err(
        &inst,
        &["worktree", "create", "feat/z", "--project", "app"],
        "invalid_branch",
    );
    assert!(e["hint"].as_str().unwrap().contains("--existing feat/z"));
    assert!(!sibling(&repo, "feat-z").exists());
    assert_eq!(repo.git(&repo.root, &["rev-parse", "feat/z"]), tip);
}

#[test]
fn reuse_checkout_anywhere() {
    // AC-WTREE-13.
    let inst = instance();
    let (repo, _) = project(&inst, "a");
    let elsewhere = repo.base.join("elsewhere").join("y");
    repo.linked(&elsewhere, "feat/y");
    let shim_before = inst.git_shim_log().len();
    let made = ok(
        &inst,
        &["worktree", "create", "y", "--project", "app", "--existing", "feat/y"],
    );
    assert_eq!(
        (&made["created"], &made["branch_created"]),
        (&Value::Bool(false), &Value::Bool(false))
    );
    assert_eq!(made["worktree"]["path"], s(&elsewhere));
    let list = ok(&inst, &["worktree", "list", "--project", "app"]);
    assert!(list.as_array().unwrap().iter().any(|w| w["path"] == s(&elsewhere)));
    assert!(!repo.root.parent().unwrap().join("app.worktrees").exists());
    let after: Vec<Value> = inst.git_shim_log().into_iter().skip(shim_before).collect();
    assert!(
        after
            .iter()
            .all(|l| subcommand(l) != "fetch" && !has_run(l, &["worktree", "add"]))
    );

    let first = ok(&inst, &["worktree", "create", "feat/login", "--project", "app"]);
    let again = ok(&inst, &["worktree", "create", "feat/login", "--project", "app"]);
    assert_eq!(
        (&first["created"], &again["created"]),
        (&Value::Bool(true), &Value::Bool(false))
    );
    assert_eq!(first["worktree"]["id"], again["worktree"]["id"]);

    let main = ok(
        &inst,
        &["worktree", "create", "m", "--project", "app", "--existing", "main"],
    );
    assert_eq!(
        (&main["created"], &main["worktree"]["main"]),
        (&Value::Bool(false), &Value::Bool(true))
    );
}

#[test]
fn listing_midway_through_an_add_is_listed_again() {
    // A refresh whose G3 lands while a plain `git worktree add` holds its `initializing` lock records a transient
    // entry; the core lists the project again (debounced while focused), so the entry does not stay stale. The
    // shim holds the daemon's G3 while the test puts the worktree in that state.
    let inst = git_fixture::serve(
        Instance::builder()
            .git_shim()
            .virtual_clock()
            .bootstrap_env("SHIM_GATE", "test/gate"),
    );
    let (repo, project) = project(&inst, "a");
    let listings = |inst: &Instance| {
        inst.git_shim_log()
            .iter()
            .filter(|l| has_run(l, &["worktree", "list"]))
            .count()
    };
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    app.ok(
        "app.view",
        json!({"visible": true, "focused": true, "selected_project": project}),
    );
    // The add's and the focus refresh's listings, settled.
    wait_for("the startup listings", PATIENCE, || {
        (listings(&inst) >= 3).then_some(())
    });
    let quiet = listings(&inst);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(listings(&inst), quiet, "a refresh still ran");

    let mut hold = Hold::new(inst.home());
    let gate = inst.path("test").join("gate");
    fs::write(&gate, format!("{}\nlist\n", hold.arg())).unwrap();
    let request = json!({"id": 9_000, "m": "worktree.list", "p": {"refresh": true}});
    app.send(&Frame::new(0, Kind::Msg, serde_json::to_vec(&request).unwrap()).unwrap());
    hold.wait_reached();
    fs::remove_file(&gate).unwrap();
    // Midway through the add: git's own `initializing` lock is on the new worktree (`worktree lock --reason`
    // works on every supported git; `add --reason` is newer than 2.31). The daemon's G3 is held meanwhile, so it only
    // ever sees the locked state.
    let path = sibling(&repo, "midway");
    repo.git(&repo.root, &["worktree", "add", "-q", "-b", "feat/m", &s(&path)]);
    repo.git(&repo.root, &["worktree", "lock", "--reason", "initializing", &s(&path)]);
    hold.release();
    let seen = ok(&inst, &["worktree", "list", "--refresh", "--project", "app"]);
    let row = |list: &Value| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|w| w["path"] == s(&path))
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(
        row(&seen)["locked"],
        "initializing",
        "the listing landed midway: {seen}"
    );

    // The add finishes; nothing else asks for git, yet the debounced re-list picks the worktree up.
    repo.git(&repo.root, &["worktree", "unlock", &s(&path)]);
    inst.clock().advance(std::time::Duration::from_millis(300));
    wait_for("the worktree listed again", PATIENCE, || {
        let now = ok(&inst, &["worktree", "list", "--project", "app"]);
        let w = row(&now);
        (w["branch"] == "feat/m" && w.get("locked").is_none()).then_some(())
    });
}

#[test]
fn concurrent_creates_serialized_and_idempotent() {
    // AC-WTREE-14.
    let inst = instance();
    let (repo, _) = project(&inst, "a");
    let run = |name: &'static str| {
        let cli = inst.cli().args(["worktree", "create", name, "--project", "app"]);
        std::thread::spawn(move || cli.run().assert_ok().clone())
    };
    let (a, b) = (run("feat/c"), run("feat/c"));
    let (a, b) = (a.join().unwrap(), b.join().unwrap());
    let mut created = [a["created"].as_bool().unwrap(), b["created"].as_bool().unwrap()];
    created.sort_unstable();
    assert_eq!(created, [false, true]);
    assert_eq!(a["worktree"]["id"], b["worktree"]["id"]);
    let adds = |inst: &Instance| -> Vec<Value> {
        inst.git_shim_log()
            .into_iter()
            .filter(|l| has_run(l, &["worktree", "add"]))
            .collect()
    };
    assert_eq!(adds(&inst).len(), 1);

    let (d, e) = (run("feat/d"), run("feat/e"));
    d.join().unwrap();
    e.join().unwrap();
    assert!(sibling(&repo, "feat-d").is_dir() && sibling(&repo, "feat-e").is_dir());
    let spans: Vec<(u128, u128)> = adds(&inst)
        .iter()
        .skip(1)
        .map(|l| {
            let ns = |k: &str| l[k].as_str().unwrap().parse::<u128>().unwrap();
            (ns("start_ns"), ns("end_ns"))
        })
        .collect();
    assert_eq!(spans.len(), 2);
    let ((s1, e1), (s2, e2)) = (spans[0], spans[1]);
    assert!(e1 <= s2 || e2 <= s1, "worktree add intervals overlap: {spans:?}");
}
