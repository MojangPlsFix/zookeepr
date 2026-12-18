//! Folder projects never call git (AC-PROJ-02, M2.G2; D37): adding one, a terminal in it reporting OSC 133 D and
//! OSC 7, the app focusing it for 3 virtual minutes and `worktree list --refresh` leave `git-shim.log` without a
//! line under the folder, and its `worktree create` is refused with `not_a_repo` (R13) without a directory.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::time::Duration;

use git_fixture::{s, touches};
use serde_json::json;
use zookeepr_testkit::{Instance, TestApp};

#[test]
fn folder_project_never_invokes_git() {
    let inst = git_fixture::serve(Instance::builder().git_shim().virtual_clock());
    let notes = inst.path("t").join("notes");
    std::fs::create_dir_all(&notes).unwrap();
    let p = inst
        .cli()
        .args(["project", "add", "--folder", &s(&notes)])
        .run()
        .assert_ok()
        .clone();
    let list = inst
        .cli()
        .args(["worktree", "list", "--project", "notes"])
        .run()
        .assert_ok()
        .clone();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(
        (
            &list[0]["main"],
            &list[0]["path"],
            &list[0]["branch"],
            &list[0]["status"]
        ),
        (&json!(true), &json!(s(&notes)), &json!(null), &json!(null))
    );

    let mut app = TestApp::connect(&inst);
    app.subscribe();
    app.ok(
        "app.view",
        json!({"visible": true, "focused": true, "selected_project": p["id"]}),
    );
    let emit = s(&inst.helper("zk-emit"));
    // `zk-emit` escapes use `\`, so the path is written with `/` (`/C:/…` on Windows).
    let mut path = s(&notes.join("sub")).replace('\\', "/");
    if !path.starts_with('/') {
        path.insert(0, '/');
    }
    let marks = format!("\\e]133;D;0\\x07\\e]7;file://localhost{path}\\x07");
    let id = app.terminal(&[&emit, "--text", &marks], Some(&notes));
    app.until("the terminal's exit", |app| {
        app.events.iter().any(|e| {
            let e = serde_json::to_value(e).unwrap();
            e["ev"] == "upsert" && e["value"]["id"] == id && e["value"]["running"] == false
        })
    });
    let clock = inst.clock();
    for _ in 0..3 {
        clock.advance(Duration::from_secs(60));
    }
    inst.cli().args(["worktree", "list", "--refresh"]).run().assert_ok();
    inst.cli()
        .args(["worktree", "create", "x", "--project", "notes"])
        .run()
        .assert_err("not_a_repo");
    assert!(!inst.path("t").join("notes.worktrees").exists());
    assert!(!notes.join("x").exists());
    let under: Vec<_> = inst
        .git_shim_log()
        .into_iter()
        .filter(|line| touches(line, &notes))
        .collect();
    assert!(under.is_empty(), "git ran for the folder: {under:?}");
    assert!(
        inst.git_shim_log().is_empty(),
        "no git at all: {:?}",
        inst.git_shim_log()
    );
}
