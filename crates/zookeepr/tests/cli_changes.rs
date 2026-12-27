//! `zookeepr files` and `zookeepr changes` against a real daemon and a real repository: the caller's worktree, a stage
//! that the status follows, the line count of a status an app looks at, and `open` as the question the app gets.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::fs;
use std::path::Path;
use std::process::Stdio;

use git_fixture::{Repo, output, s, subcommand};
use serde_json::{Value, json};
use zookeepr_testkit::{Instance, PATIENCE, TestApp, procs, wait_for};

#[track_caller]
fn run_in(inst: &Instance, dir: &Path, args: &[&str]) -> Value {
    let out = output(inst.command(inst.zookeepr()).current_dir(dir).args(args));
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{args:?}: stdout is not JSON ({e}): {out:?}"))
}

#[track_caller]
fn ok(inst: &Instance, dir: &Path, args: &[&str]) -> Value {
    let envelope = run_in(inst, dir, args);
    assert_eq!(envelope["ok"], true, "{args:?}: {envelope}");
    envelope["result"].clone()
}

#[track_caller]
fn refused(inst: &Instance, dir: &Path, args: &[&str]) -> String {
    let envelope = run_in(inst, dir, args);
    assert_eq!(envelope["ok"], false, "{args:?}: {envelope}");
    envelope["error"]["code"].as_str().unwrap().to_owned()
}

/// The `status` of the project's main worktree.
fn status(inst: &Instance, dir: &Path) -> Value {
    ok(inst, dir, &["worktree", "current"])["status"].clone()
}

#[test]
fn files_and_changes_of_the_callers_worktree() {
    // By a test's clock no git is slow, so each count is made however busy the PC is.
    let inst = git_fixture::serve(Instance::builder().git_shim().virtual_clock());
    let repo = Repo::new(&inst.path("t").join("a"));
    let project = ok(&inst, &repo.base, &["project", "add", &s(&repo.root)])["id"].clone();
    // An app with this worktree selected. Clean, it has no line count and nothing is asked about one.
    let mut app = TestApp::connect_answering(&inst);
    app.subscribe();
    let worktree = ok(&inst, &repo.root, &["worktree", "current"])["id"].clone();
    app.ok(
        "app.view",
        json!({"visible": true, "focused": true, "selected_project": project, "selected_worktree": worktree}),
    );
    ok(&inst, &repo.root, &["worktree", "list", "--refresh"]);
    assert_eq!(status(&inst, &repo.root).get("lines"), None);
    let counted = inst
        .git_shim_log()
        .iter()
        .map(subcommand)
        .any(|sub| sub.starts_with("diff"));
    assert!(!counted, "a clean worktree is not counted");
    fs::create_dir(repo.root.join("src")).unwrap();
    fs::write(repo.root.join("src/new.rs"), "one\ntwo\n").unwrap();
    fs::write(repo.root.join("f.txt"), "2\nthree\n").unwrap();
    // Run from below the root: the worktree is the one the caller is in, and paths are from its root.
    let here = repo.root.join("src");

    let listed = ok(&inst, &here, &["files", "list"]);
    assert_eq!(listed["entries"][0], json!({"name": "src", "kind": "dir"}));
    assert_eq!(listed["entries"][1], json!({"name": "f.txt", "kind": "file"}));
    assert_eq!(
        ok(&inst, &here, &["files", "find", "new"])["paths"],
        json!(["src/new.rs"])
    );

    let changes = ok(&inst, &here, &["changes", "list"]);
    assert_eq!(
        changes["files"],
        json!([
            {"group": "unstaged", "path": "f.txt", "kind": "modified", "added": 1, "removed": 0},
            {"group": "unstaged", "path": "src/new.rs", "kind": "added", "added": 2, "removed": 0},
        ])
    );
    let shown = ok(&inst, &here, &["changes", "show", "src"]);
    assert_eq!(shown.as_array().unwrap().len(), 1, "{shown}");
    assert_eq!(
        shown[0]["hunks"][0]["lines"][1],
        json!({"kind": "added", "text": "two"})
    );

    // The count of the status is what the list adds up to, staged and not: a line staged and taken out again is one
    // added and one removed, though the file is as the last commit has it.
    ok(&inst, &here, &["changes", "stage", "f.txt"]);
    fs::write(repo.root.join("f.txt"), "2\n").unwrap();
    let both = ok(&inst, &here, &["changes", "list"]);
    let sum = |key: &str| -> u64 {
        both["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|f| f[key].as_u64())
            .sum()
    };
    assert_eq!((sum("added"), sum("removed")), (3, 1), "{both}");
    ok(&inst, &here, &["worktree", "list", "--refresh"]);
    let lines = json!({"added": sum("added"), "removed": sum("removed")});
    wait_for("the line count", PATIENCE, || {
        (status(&inst, &here)["lines"] == lines).then_some(())
    });
    // A window that is only visible (a second monitor) keeps the number through a refresh.
    let looking = |focused: bool| json!({"visible": true, "focused": focused, "selected_project": project, "selected_worktree": worktree});
    app.ok("app.view", looking(false));
    ok(&inst, &here, &["worktree", "list", "--refresh"]);
    assert_eq!(status(&inst, &here)["lines"], lines);
    app.ok("app.view", looking(true));
    ok(&inst, &here, &["changes", "unstage", "f.txt"]);
    fs::write(repo.root.join("f.txt"), "2\nthree\n").unwrap();

    // The stage is in the status when it answers.
    ok(&inst, &here, &["changes", "stage", "f.txt"]);
    let after = status(&inst, &here);
    assert_eq!(
        (&after["staged"], &after["unstaged"]),
        (&json!(1), &json!(0)),
        "{after}"
    );
    ok(&inst, &here, &["changes", "unstage", "f.txt"]);
    assert_eq!(status(&inst, &here)["staged"], 0);
    assert_eq!(fs::read_to_string(repo.root.join("f.txt")).unwrap(), "2\nthree\n");
    assert_eq!(
        ok(&inst, &here, &["changes", "bases"])["branches"],
        json!(["main", "origin/main"])
    );

    // What the app is asked to show names the worktree by its id, and only what is there is asked.
    assert_eq!(refused(&inst, &here, &["files", "open", "new.rs"]), "path_not_found");
    assert_eq!(refused(&inst, &here, &["files", "open", "../f.txt"]), "bad_request");
    let cli = procs::spawn_owned(
        inst.command(inst.zookeepr())
            .current_dir(&here)
            .args(["files", "open", "src/new.rs", "--line", "2"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )
    .unwrap();
    let asked = |a: &TestApp| {
        a.events
            .iter()
            .map(|e| serde_json::to_value(e).unwrap())
            .find(|e| e["ev"] == "app.asked")
    };
    app.until("the question", |a| asked(a).is_some());
    let question = asked(&app).unwrap();
    assert_eq!(
        question["op"],
        json!({"do": "file_open", "worktree": worktree, "path": "src/new.rs", "line": 2, "focus": false})
    );
    app.ok("app.answer", json!({"ask": question["ask"], "ok": {}}));
    let pid = cli.id();
    let answered = cli.wait_with_output().unwrap();
    procs::disown(pid);
    assert!(answered.status.success(), "{answered:?}");

    // A folder without git has files and no changes.
    let folder = inst.path("t").join("plain");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("note"), "x").unwrap();
    ok(&inst, &folder, &["project", "add", &s(&folder), "--folder"]);
    assert_eq!(ok(&inst, &folder, &["files", "list"])["entries"][0]["name"], "note");
    assert_eq!(refused(&inst, &folder, &["changes", "list"]), "not_a_repo");
}
