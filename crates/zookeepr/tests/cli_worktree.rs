//! The M2 CLI verbs against a real daemon in a temp `ZOOKEEPR_HOME` with real git repos (M2.C1; D43, D44): long
//! operations past the CLI deadline (AC-CLI-07) and after the client is gone (AC-WTREE-15, listed by `status`:
//! AC-WTREE-31), the caller's own
//! environment only (AC-CLI-10), prefixed ids that round-trip (AC-CLI-12), alias ambiguity (AC-CLI-13), git
//! project verbs (AC-CLI-19, git part), the worktree and group verb shapes and error mapping (AC-CLI-20), worktree
//! selectors (AC-WTREE-28) and `worktree current` (AC-WTREE-29). The daemon's `git` is the testkit's `git-shim`
//! (`just e2e-build`).
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use git_fixture::{Repo, output, s};
use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::{Hold, Instance, PATIENCE, TestApp, procs, wait_for};

const CLI_DEADLINE_HOOK: &str = "ZOOKEEPR_TEST_CLI_DEADLINE_MS";

fn instance() -> Instance {
    git_fixture::serve(Instance::builder().git_shim())
}

/// An instance whose shim holds every `git … add …` while `<h>/test/gate` exists.
fn gated(builder: zookeepr_testkit::InstanceBuilder) -> Instance {
    git_fixture::serve(builder.git_shim().bootstrap_env("SHIM_GATE", "test/gate"))
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

#[track_caller]
fn err(inst: &Instance, args: &[&str], code: &str) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_err(code).clone()
}

/// A CLI run with caller cwd `dir` and the extra `env`: its exit code and stdout envelope.
#[track_caller]
fn run_in(inst: &Instance, dir: &Path, env: &[(&str, &str)], args: &[&str]) -> (i32, Value) {
    let out = output(
        inst.command(inst.zookeepr())
            .current_dir(dir)
            .envs(env.iter().copied())
            .args(args),
    );
    let envelope =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{args:?}: stdout is not JSON ({e}): {out:?}"));
    (out.status.code().expect("exit code"), envelope)
}

/// The `result` of a successful [`run_in`].
#[track_caller]
fn ok_in(inst: &Instance, dir: &Path, env: &[(&str, &str)], args: &[&str]) -> Value {
    let (exit, envelope) = run_in(inst, dir, env, args);
    assert_eq!((exit, &envelope["ok"]), (0, &json!(true)), "{args:?}: {envelope}");
    envelope["result"].clone()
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

/// `worktree create <name> --project app [extra…]` → the created worktree record.
fn create(inst: &Instance, name: &str, extra: &[&str]) -> Value {
    let mut args = vec!["worktree", "create", name, "--project", "app"];
    args.extend_from_slice(extra);
    ok(inst, &args)["worktree"].clone()
}

fn id(record: &Value) -> String {
    record["id"].as_str().expect("id").to_owned()
}

/// The op id a CLI `timeout` names: `op op_…: zookeepr status shows the result`.
#[track_caller]
fn hinted_op(error: &Value) -> String {
    let hint = error["hint"].as_str().expect("hint");
    let op = hint
        .strip_prefix("op ")
        .and_then(|rest| rest.strip_suffix(": zookeepr status shows the result"))
        .unwrap_or_else(|| panic!("hint {hint:?}"));
    let digits = op.strip_prefix("op_").unwrap_or_else(|| panic!("op {op:?}"));
    assert!(
        !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase()),
        "{op}"
    );
    op.to_owned()
}

/// Polls `op.result {op}` until the operation is done; returns `{state:"done", result}`.
fn op_done(app: &mut TestApp, op: &str) -> Value {
    wait_for(&format!("{op} done"), PATIENCE, || {
        match app.call("op.result", json!({"op": op})) {
            Reply::Ok(v) if v["state"] == "done" => Some(v),
            Reply::Ok(v) => {
                assert_eq!(v["state"], "pending", "{v}");
                None
            }
            other => panic!("op.result: {other:?}"),
        }
    })
}

/// A blocking terminal started in `dir`; returns its id.
fn terminal_in(inst: &Instance, app: &mut TestApp, dir: &Path) -> String {
    let block = s(&inst.helper("zk-test-block"));
    app.terminal(&[block.as_str()], Some(dir))
}

#[test]
fn long_op_timeout_reports_op_id() {
    // AC-CLI-07: the CLI deadline (scaled down by the test hook) passes while the shim holds `worktree add`.
    let inst = gated(Instance::builder().virtual_clock());
    project(&inst, "a");
    let gate = inst.path("test").join("gate");
    let mut hold = Hold::new(inst.home());
    fs::write(&gate, format!("{}\nadd\n", hold.arg())).unwrap();
    let out = inst
        .cli()
        .env(CLI_DEADLINE_HOOK, "500")
        .args(["worktree", "create", "feat/slow", "--project", "app"])
        .run();
    let op = hinted_op(out.assert_err("timeout"));
    assert_eq!(out.exit, 1, "a method deadline is a command error");
    hold.wait_reached();
    fs::remove_file(&gate).unwrap();
    hold.release();

    let mut app = TestApp::connect(&inst);
    let done = op_done(&mut app, &op);
    assert_eq!(done["result"]["ok"]["created"], true, "{done}");
    let clock = inst.clock();
    clock.advance(Duration::from_secs(590));
    assert_eq!(app.ok("op.result", json!({"op": op})), done, "kept for 10 min");
    clock.advance(Duration::from_secs(20));
    match app.call("op.result", json!({"op": op})) {
        Reply::Err(e) => assert_eq!(serde_json::to_value(e.code).unwrap(), "bad_request", "{e:?}"),
        other => panic!("expired op: {other:?}"),
    }
}

#[test]
fn create_survives_client_disconnect() {
    // AC-WTREE-15: the CLI dies after the op frame, with `worktree add` held; the create still finishes.
    let inst = gated(Instance::builder());
    let (repo, _) = project(&inst, "a");
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    let gate = inst.path("test").join("gate");
    let mut hold = Hold::new(inst.home());
    fs::write(&gate, format!("{}\nadd\n", hold.arg())).unwrap();
    let mut cli = procs::spawn_owned(
        inst.command(inst.zookeepr())
            .args(["worktree", "create", "feat/c", "--project", "app"])
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .unwrap();
    hold.wait_reached();
    cli.kill().unwrap();
    cli.wait().unwrap();
    procs::disown(cli.id());
    // AC-WTREE-31: `status` lists the op that outlived its client, pending while held, then done.
    let creates = |inst: &Instance| -> Vec<Value> {
        ok(inst, &["status"])["ops"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|o| o["method"] == "worktree.create")
            .cloned()
            .collect()
    };
    let pending = creates(&inst);
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0]["state"], "pending");
    fs::remove_file(&gate).unwrap();
    hold.release();

    app.until("op.done", |a| {
        a.events
            .iter()
            .any(|e| serde_json::to_value(e).unwrap()["ev"] == "op.done")
    });
    let event = app
        .events
        .iter()
        .map(|e| serde_json::to_value(e).unwrap())
        .find(|e| e["ev"] == "op.done")
        .unwrap();
    let op = event["op"].as_str().unwrap().to_owned();
    let done = op_done(&mut app, &op);
    let first = &done["result"]["ok"];
    assert_eq!(first["created"], true, "{done}");
    assert_eq!(first["worktree"]["path"], s(&sibling(&repo, "feat-c")));
    assert!(sibling(&repo, "feat-c").is_dir());
    let listed = creates(&inst);
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!((&listed[0]["op"], &listed[0]["state"]), (&json!(op), &json!("done")));
    assert_eq!(listed[0]["result"]["ok"]["created"], true, "{listed:?}");

    let again = ok(&inst, &["worktree", "create", "feat/c", "--project", "app"]);
    assert_eq!(again["created"], false);
    assert_eq!(again["worktree"]["id"], first["worktree"]["id"]);
}

#[test]
fn own_env_only() {
    // AC-CLI-10: no `--env` anywhere (usage errors), what is another environment's is the app's to tell (AC-CLI-47), and no
    // verb ever runs a `wsl` binary.
    let inst = instance();
    for argv in [
        &["project", "list", "--env", "ubuntu"][..],
        &["worktree", "list", "--env", "ubuntu"],
        &["group", "create", "G", "--env", "ubuntu"],
        &["status", "--env", "ubuntu"],
    ] {
        let out = inst.cli().args(argv.iter().copied()).run();
        assert_eq!(out.exit, 2, "{argv:?}: {out:?}");
        assert_eq!(
            out.envelope.as_ref().unwrap()["error"]["code"],
            "bad_request",
            "{argv:?}"
        );
    }

    for argv in [&["env", "list"][..], &["terminal", "new", "--program", "x"]] {
        inst.cli().args(argv.iter().copied()).run().assert_err("not_available");
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // In the directory that is first on the daemon's `PATH`: the daemon does every verb's work.
        let fakes = inst.path("fakebin");
        let log = inst.path("t").join("wsl.log");
        fs::create_dir_all(inst.path("t")).unwrap();
        for name in ["wsl", "wsl.exe"] {
            let fake = fakes.join(name);
            fs::write(&fake, format!("#!/bin/sh\necho \"$0 $*\" >> '{}'\n", s(&log))).unwrap();
            fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let daemon_path = inst.bootstrap().iter().find(|(k, _)| k == "PATH").unwrap().1.clone();
        // Positive control: with the daemon's environment the stand-ins run and log.
        let control = output(
            inst.command("sh")
                .envs(inst.bootstrap().iter().map(|(k, v)| (k, v)))
                .args(["-c", "wsl control; wsl.exe control"]),
        );
        assert!(control.status.success(), "{control:?}");
        assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 2);
        fs::remove_file(&log).unwrap();
        let repo = Repo::new(&inst.path("t").join("w"));
        let root = s(&repo.root);
        for argv in [
            &["project", "add", root.as_str()][..],
            &["project", "list"],
            &["project", "rename", "app", "App"],
            &["worktree", "list", "--refresh"],
            &["worktree", "create", "feat/w", "--project", "app"],
            &["worktree", "rename", "app/feat-w", "W"],
            &["group", "create", "G", "--project", "app"],
            &["worktree", "move", "app/feat-w", "--group", "G"],
            &["group", "rename", "G", "H", "--project", "app"],
            &["group", "remove", "H", "--project", "app"],
            &["worktree", "remove", "app/feat-w"],
            &["project", "remove", "app"],
        ] {
            inst.cli()
                .env("PATH", daemon_path.clone())
                .args(argv.iter().copied())
                .run()
                .assert_ok();
        }
        assert!(!log.exists(), "a wsl stand-in ran: {:?}", fs::read_to_string(&log));
    }
}

#[test]
fn ids_prefixed_and_round_trip() {
    // AC-CLI-12: every printed id is accepted verbatim by the verbs taking that selector.
    let inst = instance();
    let (_repo, p) = project(&inst, "a");
    assert!(p.starts_with("p_"), "{p}");
    let w = id(&create(&inst, "feat-x", &[]));
    assert!(w.starts_with("w_"), "{w}");
    for listed in ok(&inst, &["worktree", "list"]).as_array().unwrap() {
        assert!(listed["id"].as_str().unwrap().starts_with("w_"), "{listed}");
        assert_eq!(listed["project"], p.as_str());
    }
    assert_eq!(
        ok(&inst, &["worktree", "list", "--project", &p])
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(ok(&inst, &["project", "rename", &p, "Renamed"])["id"], p.as_str());
    ok(&inst, &["group", "create", "G", "--project", &p]);
    assert_eq!(
        ok(&inst, &["group", "rename", "G", "--project", &p, "--color", "sage"])["color"],
        "sage"
    );
    assert_eq!(id(&ok(&inst, &["worktree", "rename", &w, "X"])), w);
    assert_eq!(ok(&inst, &["worktree", "move", &w, "--group", "G"])["group"], "G");
    ok(&inst, &["group", "remove", "G", "--project", &p]);
    let removed = ok(&inst, &["worktree", "remove", &w]);
    assert_eq!(removed["removed"], true);
    assert_eq!(ok(&inst, &["project", "remove", &p])["removed"], true);
}

#[test]
fn selector_resolution_and_ambiguity() {
    // AC-CLI-13 (M2 part): relative `--cwd`, and two projects aliased `app` are ambiguous.
    let inst = instance();
    let (a, pa) = project(&inst, "a");
    let other = Repo::at(
        &inst.path("t").join("b"),
        &Path::new("src").join("other").to_string_lossy(),
    );
    let pb = id(&ok(&inst, &["project", "add", &s(&other.root)]));
    ok(&inst, &["project", "rename", &pa, "app"]);
    ok(&inst, &["project", "rename", &pb, "app"]);
    let amb = err(&inst, &["worktree", "list", "--project", "app"], "ambiguous");
    let hint = amb["hint"].as_str().unwrap();
    assert!(hint.contains(&pa) && hint.contains(&pb), "{hint}");

    let sub = a.root.join("sub");
    fs::create_dir_all(&sub).unwrap();
    let rel = Path::new(".").join("sub");
    let made = ok_in(
        &inst,
        &a.root,
        &[],
        &[
            "terminal",
            "new",
            "--cwd",
            &s(&rel),
            "--",
            &s(&inst.helper("zk-test-block")),
        ],
    );
    assert_eq!(made["cwd"], s(&sub), "{made}");
}

#[test]
fn project_verbs_git() {
    // AC-CLI-19, git part: a git project's shape; a path inside a linked worktree adds the main checkout.
    let inst = instance();
    let repo = Repo::new(&inst.path("t").join("a"));
    let added = ok_in(&inst, &repo.base.join("src"), &[], &["project", "add", "app"]);
    assert!(added["id"].as_str().unwrap().starts_with("p_"), "{added}");
    assert_eq!(added["kind"], "git");
    assert_eq!(added["root"], s(&repo.root));
    assert_eq!(added["default_branch"], "main");
    let linked = sibling(&repo, "l");
    repo.linked(&linked, "l");
    let again = ok(&inst, &["project", "add", &s(&linked)]);
    assert_eq!(again["id"], added["id"]);
    let renamed = ok(&inst, &["project", "rename", "app", "My app"]);
    assert_eq!((&renamed["name"], &renamed["alias"]), (&json!("app"), &json!("My app")));
}

#[test]
fn worktree_group_verbs_shapes_and_error_mapping() {
    // AC-CLI-20.
    let inst = instance();
    let (repo, p) = project(&inst, "a");
    let list = ok(&inst, &["worktree", "list", "--project", "app"]);
    let main = &list[0];
    for key in [
        "id",
        "project",
        "env",
        "name",
        "path",
        "main",
        "branch",
        "status",
        "terminals",
    ] {
        assert!(main.get(key).is_some(), "worktree list lacks {key}: {main}");
    }
    assert_eq!(main["main"], true);
    assert_eq!(main["project"], p.as_str());

    let made = ok(
        &inst,
        &[
            "worktree",
            "create",
            "feat-a",
            "--project",
            "app",
            "--branch",
            "feat/a",
            "--from",
            "main",
        ],
    );
    for key in [
        "created",
        "branch_created",
        "base",
        "fetched",
        "worktree",
        "persistence",
        "focused",
    ] {
        assert!(made.get(key).is_some(), "create lacks {key}: {made}");
    }
    assert_eq!(
        (&made["created"], &made["branch_created"], &made["focused"]),
        (&json!(true), &json!(true), &json!(false))
    );
    assert_eq!(made["worktree"]["branch"], "feat/a");
    let w = id(&made["worktree"]);
    repo.git(&repo.root, &["branch", "-q", "kept"]);
    let existing = ok(
        &inst,
        &["worktree", "create", "kept", "--project", "app", "--existing", "kept"],
    );
    assert_eq!(
        (&existing["created"], &existing["branch_created"]),
        (&json!(true), &json!(false))
    );
    // An `--agent` that is not installed creates nothing (R8); `--existing` takes no `--branch` (usage error).
    err(
        &inst,
        &["worktree", "create", "ag", "--project", "app", "--agent", "claude"],
        "harness_not_found",
    );
    let out = inst
        .cli()
        .args(["worktree", "create", "x", "--existing", "a", "--branch", "b"])
        .run();
    assert_eq!(out.exit, 2, "{out:?}");
    let out = inst.cli().args(["worktree", "create", "x", "--prompt", "hi"]).run();
    assert_eq!(out.exit, 2, "{out:?}");

    let renamed = ok(&inst, &["worktree", "rename", &w, "Login"]);
    assert_eq!(
        (renamed["id"].as_str(), &renamed["alias"]),
        (Some(w.as_str()), &json!("Login"))
    );
    let group = ok(
        &inst,
        &["group", "create", "Features", "--project", "app", "--color", "sage"],
    );
    assert_eq!((&group["name"], &group["color"]), (&json!("Features"), &json!("sage")));
    assert_eq!(
        ok(&inst, &["worktree", "move", &w, "--group", "Features"])["group"],
        "Features"
    );
    assert_eq!(
        ok(&inst, &["group", "rename", "Features", "Feats", "--project", "app"])["name"],
        "Feats"
    );
    ok(&inst, &["group", "remove", "Feats", "--project", "app"]);
    assert_eq!(ok(&inst, &["worktree", "list"])[1]["group"], Value::Null);

    // Error codes, each exit 1.
    err(&inst, &["worktree", "remove", "app/main"], "is_main_worktree");
    let locked = create(&inst, "lk", &[]);
    repo.git(
        &repo.root,
        &["worktree", "lock", "--reason", "usb", locked["path"].as_str().unwrap()],
    );
    err(
        &inst,
        &["worktree", "remove", &id(&locked), "--force"],
        "locked_worktree",
    );
    let dirty = create(&inst, "dt", &[]);
    fs::write(Path::new(dirty["path"].as_str().unwrap()).join("new.txt"), "x").unwrap();
    err(&inst, &["worktree", "remove", &id(&dirty)], "dirty_worktree");
    err(&inst, &["worktree", "rename", &w, "a\nb"], "invalid_name");
    err(
        &inst,
        &["worktree", "create", "bad", "--project", "app", "--branch", "bad..name"],
        "invalid_branch",
    );
    let taken = sibling(&repo, "taken");
    fs::create_dir_all(&taken).unwrap();
    fs::write(taken.join("f"), "x").unwrap();
    err(
        &inst,
        &["worktree", "create", "taken", "--project", "app"],
        "path_exists",
    );
    err(&inst, &["worktree", "move", &w, "--group", "Nope"], "group_not_found");
    err(&inst, &["worktree", "rename", "app/nope", "X"], "worktree_not_found");

    let removed = ok(&inst, &["worktree", "remove", &id(&dirty), "--force"]);
    for key in ["removed", "terminals_closed", "branch", "branch_deleted", "warnings"] {
        assert!(removed.get(key).is_some(), "remove lacks {key}: {removed}");
    }
    assert_eq!(removed["removed"], true);
}

#[test]
fn selector_forms() {
    // AC-WTREE-28: rename and remove resolve one worktree from each selector form.
    let inst = instance();
    let (repo, _) = project(&inst, "a");
    let made = create(&inst, "feat-login", &["--branch", "feat/login"]);
    let w = id(&made);
    let path = made["path"].as_str().unwrap().to_owned();
    for (n, sel) in [w.as_str(), "app/feat-login", "app/feat/login", path.as_str()]
        .into_iter()
        .enumerate()
    {
        let alias = format!("A{n}");
        let renamed = ok(&inst, &["worktree", "rename", sel, &alias]);
        assert_eq!((id(&renamed), &renamed["alias"]), (w.clone(), &json!(alias)), "{sel}");
    }
    let src = repo.base.join("src");
    let rel = s(&Path::new("app.worktrees").join("feat-login"));
    assert_eq!(id(&ok_in(&inst, &src, &[], &["worktree", "rename", &rel, "R"])), w);
    let mut app = TestApp::connect(&inst);
    let t = terminal_in(&inst, &mut app, Path::new(&path));
    let current = ok_in(
        &inst,
        &repo.base,
        &[("ZOOKEEPR_TERMINAL_ID", &t)],
        &["worktree", "rename", "current", "C"],
    );
    assert_eq!((id(&current), &current["alias"]), (w, &json!("C")));
    ok(&inst, &["group", "create", "G", "--project", "app"]);
    assert_eq!(
        ok(&inst, &["worktree", "move", "app/feat-login", "--group", "G"])["group"],
        "G"
    );
    err(&inst, &["worktree", "rename", "app/nope", "X"], "worktree_not_found");
    err(
        &inst,
        &["worktree", "move", "app/nope", "--group", "G"],
        "worktree_not_found",
    );

    // `app/y` is one worktree's slug and another's branch.
    let x = id(&create(&inst, "x", &["--branch", "y"]));
    let y = id(&create(&inst, "y", &["--branch", "z"]));
    let amb = err(&inst, &["worktree", "rename", "app/y", "X"], "ambiguous");
    let hint = amb["hint"].as_str().unwrap();
    assert!(hint.contains(&x) && hint.contains(&y), "{hint}");
    err(&inst, &["worktree", "remove", "app/y"], "ambiguous");

    let gone = s(&Path::new("app.worktrees").join("x"));
    assert_eq!(ok_in(&inst, &src, &[], &["worktree", "remove", &gone])["removed"], true);
    let removed = ok(&inst, &["worktree", "remove", "app/feat/login"]);
    assert_eq!(
        (&removed["removed"], &removed["branch"]),
        (&json!(true), &json!("feat/login"))
    );
    assert_eq!(removed["terminals_closed"], json!([t]));
}

#[test]
fn worktree_current_by_terminal_and_cwd() {
    // AC-WTREE-29.
    let inst = instance();
    let (repo, _) = project(&inst, "a");
    let made = create(&inst, "feat-login", &["--branch", "feat/login"]);
    let w = id(&made);
    let path = PathBuf::from(made["path"].as_str().unwrap());
    let mut app = TestApp::connect(&inst);
    let t = terminal_in(&inst, &mut app, &path);
    let by_terminal = ok_in(
        &inst,
        &repo.base,
        &[("ZOOKEEPR_TERMINAL_ID", &t)],
        &["worktree", "current"],
    );
    assert_eq!(id(&by_terminal), w);
    assert_eq!(by_terminal["branch"], "feat/login");
    assert_eq!(by_terminal["terminals"], json!([{"id": t, "kind": "command"}]));
    let src = path.join("src");
    fs::create_dir_all(&src).unwrap();
    assert_eq!(id(&ok_in(&inst, &src, &[], &["worktree", "current"])), w);
    let (exit, envelope) = run_in(&inst, &repo.base, &[], &["worktree", "current"]);
    assert_eq!(
        (exit, &envelope["error"]["code"]),
        (1, &json!("not_in_worktree")),
        "{envelope}"
    );
}

/// AC-CLI-47: an app that does not say that it answers questions is one of before them: the command does not wait for it.
#[test]
fn an_app_that_answers_no_question_is_not_waited_for() {
    let inst = instance();
    let _app = TestApp::connect(&inst);
    let refused = err(&inst, &["env", "list"], "not_available");
    assert!(refused["message"].as_str().unwrap().contains("too old"), "{refused}");
}

/// AC-CLI-51: projects and worktrees take the place an agent gives them, whichever way it names them.
#[test]
fn projects_and_worktrees_are_moved() {
    let inst = instance();
    let (_repo, _) = project(&inst, "a");
    let second = inst.path("src").join("second");
    fs::create_dir_all(&second).unwrap();
    ok(&inst, &["project", "add", &s(&second), "--folder"]);
    let names = |args: &[&str]| -> Vec<String> {
        let list = ok(&inst, args);
        let name = |record: &Value| record["name"].as_str().unwrap().to_owned();
        list.as_array().unwrap().iter().map(name).collect()
    };
    let projects = || names(&["project", "list"]);
    assert_eq!(projects(), ["app", "second"]);
    ok(&inst, &["project", "move", "second", "0"]);
    assert_eq!(projects(), ["second", "app"]);

    let one = create(&inst, "one", &["--branch", "feat/one"]);
    create(&inst, "two", &["--branch", "feat/two"]);
    let linked = || names(&["worktree", "list", "--project", "app"]).split_off(1);
    assert_eq!(linked(), ["one", "two"]);
    ok(&inst, &["worktree", "move", "app/feat/two", "--order", "1"]);
    assert_eq!(linked(), ["two", "one"]);
    // 0 is the main checkout's, which keeps it.
    let dir = PathBuf::from(one["path"].as_str().unwrap());
    ok_in(&inst, &dir, &[], &["worktree", "move", "current", "--order", "0"]);
    assert_eq!(linked(), ["one", "two"]);
    let main = id(&ok(&inst, &["worktree", "list", "--project", "app"])[0]);
    err(&inst, &["worktree", "move", &main, "--order", "1"], "is_main_worktree");
}

#[test]
fn project_remove_needs_force_for_a_working_agent_and_keeps_every_file() {
    // AC-PROJ-10, AC-CLI-42; `project remove` forgets, it never deletes.
    let inst = instance();
    let (repo, p) = project(&inst, "a");
    let linked = PathBuf::from(create(&inst, "feat-x", &[])["path"].as_str().unwrap());
    let mine = [repo.root.join("mine.txt"), linked.join("mine.txt")];
    for file in &mine {
        fs::write(file, "uncommitted").unwrap();
    }
    let report = inst.path("t/working.bin");
    fs::write(&report, "\x1b]7501;state=working\x1b\\").unwrap();
    let (emit, report) = (s(&inst.helper("zk-emit")), s(&report));
    let agent = id(&ok(
        &inst,
        &[
            "terminal",
            "new",
            "--worktree",
            &s(&linked),
            "--",
            &emit,
            "--screen",
            &report,
        ],
    ));
    wait_for("the agent working", PATIENCE, || {
        ok(&inst, &["terminal", "list"])
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == agent.as_str() && t["status"]["state"] == "working")
            .then_some(())
    });
    let pid = procs::scan(inst.base(), false)
        .into_iter()
        .find(|q| q.cmdline.contains("--screen"))
        .expect("the agent's process");
    let worktrees = repo.git(&repo.root, &["worktree", "list", "--porcelain"]);

    err(&inst, &["project", "remove", "app"], "busy");
    assert!(procs::alive(pid.pid, pid.stat.start), "the agent keeps running");
    assert_eq!(ok(&inst, &["project", "list"])[0]["id"], p.as_str());
    let tabs = ok(&inst, &["terminal", "list"]);
    assert!(
        tabs.as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == agent.as_str() && t["running"] == true),
        "{tabs}"
    );

    let removed = ok(&inst, &["project", "remove", "app", "--force"]);
    assert_eq!(removed["terminals_closed"], json!([agent]));
    wait_for("the agent's end", PATIENCE, || {
        (!procs::alive(pid.pid, pid.stat.start)).then_some(())
    });
    assert_eq!(ok(&inst, &["project", "list"]), json!([]));
    assert_eq!(ok(&inst, &["terminal", "list"]), json!([]));
    for file in &mine {
        assert_eq!(fs::read_to_string(file).unwrap(), "uncommitted", "{}", file.display());
    }
    assert_eq!(repo.git(&repo.root, &["worktree", "list", "--porcelain"]), worktrees);
}

/// AC-WTREE-28: a core that just started knows no branches, so the first `<project>/<branch>` lists the project, once: a
/// wrong name asks git no second time, also where git cannot list.
#[test]
fn a_branch_names_its_worktree_right_after_the_core_started() {
    let inst = instance();
    let (repo, _) = project(&inst, "a");
    let made = create(&inst, "feat-login", &["--branch", "feat/login"]);
    let fresh = || {
        ok(&inst, &["core", "restart"]);
        inst.git_shim_log().len()
    };
    let lists = |since: usize| {
        let log = inst.git_shim_log();
        let list = |l: &&Value| l["argv"].as_array().unwrap().iter().any(|a| a == "list");
        log[since..].iter().filter(list).count()
    };

    let started = fresh();
    assert_eq!(
        ok(&inst, &["terminal", "list", "--worktree", "app/feat/login"]),
        json!([])
    );
    for _ in 0..3 {
        err(
            &inst,
            &["terminal", "list", "--worktree", "app/nope"],
            "worktree_not_found",
        );
    }
    assert_eq!(lists(started), 1);
    fresh();
    let renamed = ok(&inst, &["worktree", "rename", "app/feat/login", "R"]);
    assert_eq!(id(&renamed), id(&made));

    let started = fresh();
    std::fs::rename(repo.root.join(".git"), repo.root.join("git-away")).unwrap();
    for _ in 0..3 {
        err(
            &inst,
            &["agent", "list", "--worktree", "app/feat/login"],
            "worktree_not_found",
        );
    }
    assert_eq!(lists(started), 1);
}

/// `busy` (the table of AC-WTREE-19): the folder of an agent at work is not deleted because its tab was moved to another worktree.
#[cfg(unix)]
#[test]
fn a_worktree_stays_while_an_agent_works_in_it_from_another_tab() {
    let inst = instance();
    project(&inst, "a");
    let (left, other) = (create(&inst, "left", &[]), create(&inst, "other", &[]));
    let (from, to) = (left["path"].as_str().unwrap(), other["path"].as_str().unwrap());
    let script = r"printf '\033]7501;state=working\033\\'; exec cat";
    let made = ok(&inst, &["terminal", "new", "--cwd", from, "--", "sh", "-c", script]);
    let t = id(&made);
    let works = || {
        let list = ok(&inst, &["terminal", "list", "--worktree", to]);
        (list[0]["status"]["word"] == "working").then_some(())
    };
    ok(&inst, &["terminal", "move", &t, "--worktree", to]);
    wait_for("the agent at work", PATIENCE, works);
    err(&inst, &["worktree", "remove", &id(&left)], "busy");
    assert!(Path::new(from).is_dir());
    // The other one goes with the tab, and a folder that stays asks nothing of it.
    ok(&inst, &["worktree", "remove", &id(&left), "--force"]);
    assert!(!Path::new(from).exists());
    works().expect("it goes on");
}
