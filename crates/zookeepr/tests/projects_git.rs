//! Git projects against real git and a real daemon (M2.G2, M2.G3, M2.P7): `not_a_repo` without `--folder`
//! (AC-PROJ-03), resolution to the main checkout with dedupe (AC-PROJ-05), unique names (AC-PROJ-07), non-ASCII
//! and space paths (AC-PROJ-08, add and list), remove forgets only (AC-PROJ-09), vanished worktrees dropped only
//! on a successful listing (AC-PROJ-30) and selectors scoped to their environment (AC-PROJ-31, unit part).
//!
//! The daemon's `git` is the testkit's `git-shim` (`just e2e-build`).
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use git_fixture::{Repo, s, subcommand, tree_digest};
use serde_json::{Value, json};
use zookeepr_testkit::procs;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

fn instance() -> Instance {
    git_fixture::serve(
        Instance::builder()
            .git_shim()
            .bootstrap_env("SHIM_FAIL", "test/shim-fail"),
    )
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

#[track_caller]
fn err(inst: &Instance, args: &[&str], code: &str) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_err(code).clone()
}

fn add(inst: &Instance, path: &Path) -> Value {
    ok(inst, &["project", "add", &s(path)])
}

fn names(list: &Value) -> Vec<String> {
    list.as_array()
        .expect("list")
        .iter()
        .map(|p| p["name"].as_str().expect("name").to_owned())
        .collect()
}

/// Worktree paths of `worktree list --refresh --project <p>`.
fn listed_paths(inst: &Instance, project: &str) -> Vec<String> {
    ok(inst, &["worktree", "list", "--refresh", "--project", project])
        .as_array()
        .expect("worktrees")
        .iter()
        .map(|w| w["path"].as_str().expect("path").to_owned())
        .collect()
}

/// The `zk-test-block` processes of this instance.
fn blockers(inst: &Instance) -> usize {
    procs::scan(inst.base(), false)
        .iter()
        .filter(|p| p.cmdline.contains("zk-test-block") && procs::alive(p.pid, p.stat.start))
        .count()
}

#[test]
fn non_repo_requires_folder_flag() {
    // AC-PROJ-03.
    let inst = instance();
    let notes = inst.path("t").join("notes");
    let plain = inst.path("t").join("plain");
    fs::create_dir_all(&notes).unwrap();
    fs::create_dir_all(&plain).unwrap();
    ok(&inst, &["project", "add", "--folder", &s(&notes)]);
    let file = inst.state().join("workspace.json");
    let before = fs::read(&file).unwrap();
    let e = err(&inst, &["project", "add", &s(&plain)], "not_a_repo");
    assert!(e["hint"].as_str().unwrap().contains("--folder"), "{e}");
    assert!(e.get("detail").is_none(), "{e}");
    // A bare repository has no work tree: refused with a detail the app never turns into a folder.
    let t = inst.path("t");
    git_fixture::git(&t, &t, &["init", "-q", "--bare", "b.git"]);
    err(&inst, &["project", "add", &s(&t.join("b.git"))], "not_a_repo");
    let mut wire = zookeepr_testkit::wire::RawConn::connect_as(inst.socket(), "cli").unwrap();
    let reply = wire.call("project.add", json!({"path": s(&t.join("b.git"))})).unwrap();
    let zookeepr_proto::msg::Reply::Err(bare) = reply else {
        panic!("a bare repository was added: {reply:?}")
    };
    assert_eq!(
        (bare.code, bare.detail.as_deref()),
        (
            zookeepr_proto::error::ErrorCode::NotARepo,
            Some(zookeepr_proto::error::NO_WORK_TREE)
        )
    );
    assert_eq!(fs::read(&file).unwrap(), before, "workspace.json is byte-identical");
}

#[test]
fn add_resolves_to_main_checkout_and_dedupes() {
    // AC-PROJ-05.
    let inst = instance();
    let repo = Repo::new(&inst.path("t"));
    let elsewhere = inst.path("t").join("elsewhere").join("wt");
    repo.linked(&elsewhere, "feat");
    let sub = repo.root.join("sub").join("dir");
    fs::create_dir_all(&sub).unwrap();
    let p = add(&inst, &repo.root);
    assert_eq!(
        (&p["kind"], &p["root"], &p["default_branch"], &p["name"]),
        (&json!("git"), &json!(s(&repo.root)), &json!("main"), &json!("app"))
    );
    assert!(p["id"].as_str().unwrap().starts_with("p_"));
    let again = [sub, elsewhere];
    #[cfg(unix)]
    let again = {
        let link = inst.path("t").join("link");
        std::os::unix::fs::symlink(&repo.root, &link).unwrap();
        let [sub, elsewhere] = again;
        [sub, elsewhere, link]
    };
    for path in again {
        let same = add(&inst, &path);
        assert_eq!(
            (&same["id"], &same["root"]),
            (&p["id"], &p["root"]),
            "{}",
            path.display()
        );
    }
    assert_eq!(ok(&inst, &["project", "list"]).as_array().unwrap().len(), 1);
}

#[test]
fn unique_names_suffix_on_clash() {
    // AC-PROJ-07.
    let inst = instance();
    let repo = |dir: &str| Repo::at(&inst.path(&format!("t/{dir}")), "app");
    let (a, b, c, d) = (repo("a"), repo("b"), repo("c"), repo("d"));
    for r in [&a, &b, &c] {
        add(&inst, &r.root);
    }
    assert_eq!(names(&ok(&inst, &["project", "list"])), ["app", "app-2", "app-3"]);
    ok(&inst, &["project", "remove", "app"]);
    assert_eq!(names(&ok(&inst, &["project", "list"])), ["app-2", "app-3"]);
    assert_eq!(add(&inst, &d.root)["name"], "app-4");
}

#[test]
fn non_ascii_and_space_paths() {
    // AC-PROJ-08.
    let inst = instance();
    let repo = Repo::at(
        &inst.path("t"),
        &Path::new("src").join("Zoo Ä 東京").join("app").to_string_lossy(),
    );
    let root = s(&repo.root);
    let p = add(&inst, &repo.root);
    assert_eq!(p["root"], root);
    assert_eq!(listed_paths(&inst, "app"), std::slice::from_ref(&root));
    let ws = inst.workspace_json().unwrap();
    assert_eq!(ws["projects"][0]["root"], root);

    let made = ok(&inst, &["worktree", "create", "feat/login", "--project", "app"]);
    let wt = repo.root.parent().unwrap().join("app.worktrees").join("feat-login");
    assert_eq!(made["worktree"]["path"], s(&wt));
    assert!(wt.is_dir());
    fs::write(wt.join("staged.txt"), "s").unwrap();
    repo.git(&wt, &["add", "staged.txt"]);
    fs::write(wt.join("loose.txt"), "u").unwrap();
    let list = ok(&inst, &["worktree", "list", "--refresh", "--project", "app"]);
    let row = list
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["path"] == s(&wt))
        .expect("the new worktree is listed")
        .clone();
    assert_eq!(
        (
            &row["status"]["staged"],
            &row["status"]["unstaged"],
            &row["status"]["untracked"]
        ),
        (&json!(1), &json!(0), &json!(1))
    );
}

#[test]
fn remove_forgets_only() {
    // AC-PROJ-09.
    let inst = instance();
    let repo = Repo::new(&inst.path("t"));
    let wts = repo.root.parent().unwrap().join("app.worktrees");
    let (a, b) = (wts.join("a"), wts.join("b"));
    repo.linked(&a, "feat-a");
    repo.linked(&b, "feat-b");
    add(&inst, &repo.root);
    assert_eq!(listed_paths(&inst, "app").len(), 3);
    let block = s(&inst.helper("zk-test-block"));
    let mut app = TestApp::connect(&inst);
    let opened: BTreeSet<String> = [&repo.root, &a, &b]
        .iter()
        .map(|dir| app.terminal(&[&block], Some(dir.as_path())))
        .collect();
    wait_for("3 running programs", PATIENCE, || (blockers(&inst) == 3).then_some(()));
    let digests = || [&repo.root, &a, &b].map(|d| tree_digest(d));
    let before = (
        digests(),
        repo.git(&repo.root, &["branch", "--list"]),
        repo.git(&repo.root, &["worktree", "list", "--porcelain"]),
    );

    let removed = ok(&inst, &["project", "remove", "app"]);
    assert_eq!(removed["removed"], true);
    let closed: BTreeSet<String> = removed["terminals_closed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(closed, opened);
    assert_eq!(blockers(&inst), 0, "the programs have exited when the call returns");
    let after = (
        digests(),
        repo.git(&repo.root, &["branch", "--list"]),
        repo.git(&repo.root, &["worktree", "list", "--porcelain"]),
    );
    assert!(before == after, "nothing on disk changed");
    assert_eq!(ok(&inst, &["project", "list"]), json!([]));
    assert_eq!(inst.workspace_json().unwrap()["projects"], json!([]));
    for line in inst.git_shim_log() {
        let sub = subcommand(&line);
        let argv = line["argv"].to_string();
        assert!(
            sub != "branch" && !(sub == "worktree" && (argv.contains("\"remove\"") || argv.contains("\"prune\""))),
            "{line}"
        );
    }
    drop(app);
}

#[test]
fn vanished_worktree_dropped_only_on_successful_listing() {
    // AC-PROJ-30.
    let inst = instance();
    let repo = Repo::new(&inst.path("t"));
    let a = repo.root.parent().unwrap().join("app.worktrees").join("a");
    repo.linked(&a, "feat");
    add(&inst, &repo.root);
    let list = ok(&inst, &["worktree", "list", "--refresh", "--project", "app"]);
    let id = list[1]["id"].as_str().unwrap().to_owned();
    assert_eq!(list[1]["path"], s(&a));
    ok(&inst, &["group", "create", "G", "--project", "app"]);
    ok(&inst, &["worktree", "rename", &id, "Login"]);
    ok(&inst, &["worktree", "move", &id, "--group", "G"]);
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    let block = s(&inst.helper("zk-test-block"));
    let shell = app.terminal(&[&block], Some(&a));
    wait_for("the program", PATIENCE, || (blockers(&inst) == 1).then_some(()));
    let meta = |inst: &Instance| -> Vec<Value> {
        inst.workspace_json().unwrap()["projects"][0]["worktrees"]
            .as_array()
            .unwrap()
            .clone()
    };
    let removes = |app: &TestApp| {
        app.events
            .iter()
            .filter(|e| {
                let e = serde_json::to_value(e).unwrap();
                e["ev"] == "remove" && e["kind"] == "worktree"
            })
            .count()
    };
    if cfg!(windows) {
        // Windows cannot delete the running shell's cwd: git forgets the worktree through its admin directory.
        fs::remove_dir_all(repo.root.join(".git").join("worktrees").join("a")).unwrap();
    } else {
        repo.git(&repo.root, &["worktree", "remove", "--force", &s(&a)]);
    }

    // Failure path: G3 fails, nothing changes.
    fs::write(inst.path("test/shim-fail"), "worktree\n").unwrap();
    let held = meta(&inst);
    assert_eq!(held.len(), 2);
    assert_eq!((&held[1]["alias"], &held[1]["group"]), (&json!("Login"), &json!("G")));
    assert_eq!(listed_paths(&inst, "app"), [s(&repo.root), s(&a)]);
    assert!(
        inst.git_shim_log().iter().any(|l| l["exit"] == 128),
        "the listing failed"
    );
    assert_eq!(meta(&inst), held);
    assert_eq!(blockers(&inst), 1, "its terminal keeps running");
    let terminals = app.ok("terminal.list", json!({}));
    assert!(terminals.as_array().unwrap().iter().any(|t| t["id"] == shell));
    app.drain_for(std::time::Duration::from_millis(50));
    assert_eq!(removes(&app), 0, "no remove event");

    // Success path: the next good listing drops it.
    fs::remove_file(inst.path("test/shim-fail")).unwrap();
    assert_eq!(listed_paths(&inst, "app"), [s(&repo.root)]);
    let kept = meta(&inst);
    assert_eq!(kept.len(), 1);
    assert!(kept.iter().all(|w| w["alias"].is_null() && w["group"].is_null()));
    app.until("the worktree's remove event", |app| removes(app) == 1);
    wait_for("the terminal's program to end", PATIENCE, || {
        (blockers(&inst) == 0).then_some(())
    });
    let terminals = app.ok("terminal.list", json!({}));
    assert!(terminals.as_array().unwrap().iter().all(|t| t["id"] != shell));
}

#[test]
fn selectors_resolve_in_own_env_only() {
    // AC-PROJ-31 (unit part): one environment's workspace never resolves another's records.
    use zookeepr::model::Workspace;
    use zookeepr_proto::model::{EnvId, EnvPath, worktree_id};
    let mut native = Workspace::new(EnvId::Native, false);
    let mut wsl = Workspace::new(EnvId::Wsl("Ubuntu".into()), false);
    let mut n = 0;
    let mut ids = || {
        n += 1;
        n
    };
    let a = native
        .add_folder("/home/u/app", None, &mut ids, |_| None)
        .unwrap()
        .project;
    let b = wsl.add_folder("/home/u/app", None, &mut ids, |_| None).unwrap().project;
    assert_ne!(a.project.id, b.project.id);
    assert_eq!(
        wsl.resolve(a.project.id.as_str()).unwrap_err().code,
        zookeepr_proto::error::ErrorCode::ProjectNotFound
    );
    let path = EnvPath("/home/u/app".into());
    let native_wt = worktree_id(&EnvId::Native, &path);
    assert_ne!(native_wt, worktree_id(&EnvId::Wsl("Ubuntu".into()), &path));
    assert!(wsl.resolve_worktree(native_wt.as_str()).is_err());
    assert!(native.resolve_worktree(native_wt.as_str()).is_ok());
}
