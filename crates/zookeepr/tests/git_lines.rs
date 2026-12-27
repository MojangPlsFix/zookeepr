//! The line count of a status (AC-GIT-28) under the orders and delays that could lose it: a window that selects a
//! worktree while a refresh of it is under way, and a git that is slow for once.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::fs;
use std::time::Duration;

use git_fixture::{Repo, s};
use serde_json::{Value, json};
use zookeepr_testkit::{Hold, Instance, PATIENCE, TestApp, wait_for};

/// A project whose only worktree has one new line, and an app that shows it; the two ids.
fn dirty(repo: &Repo, app: &mut TestApp) -> (Value, Value) {
    fs::write(repo.root.join("new"), "one\n").unwrap();
    let project = app.ok("project.add", json!({"path": s(&repo.root)}))["id"].clone();
    let listed = app.ok("worktree.list", json!({}));
    (project, listed[0]["id"].clone())
}

fn lines(app: &mut TestApp) -> Value {
    app.ok("worktree.list", json!({}))[0]["status"]["lines"].clone()
}

/// The window selects the worktree after a refresh read git and before the core takes that over: the window finds no status
/// to count, so the refresh has to find the window.
#[test]
fn a_window_that_comes_during_a_refresh_gets_the_count() {
    let inst = git_fixture::serve(
        Instance::builder()
            .git_shim()
            .virtual_clock()
            .bootstrap_env("ZOOKEEPR_TEST_HOLD", "git.apply"),
    );
    let repo = Repo::new(&inst.path("t").join("a"));
    let mut app = TestApp::connect_answering(&inst);
    app.ok("app.view", json!({"visible": true, "focused": true}));
    let (_, worktree) = dirty(&repo, &mut app);
    wait_for("the refresh to be held", PATIENCE, || {
        inst.core_log()
            .contains("test hold: git.apply waits for its release")
            .then_some(())
    });
    // As when he goes to another worktree of the project in front: that asks for no refresh of its own.
    app.ok(
        "app.view",
        json!({"visible": true, "focused": true, "selected_worktree": worktree}),
    );
    app.ok("test.release", json!({"point": "git.apply"}));
    wait_for("the count", PATIENCE, || {
        (lines(&mut app) == json!({"added": 1, "removed": 0})).then_some(())
    });
}

/// A count that took longer than a quick one is as right as any: it is shown, and stays through the refreshes of the pause.
#[test]
fn a_slow_count_is_shown_and_stays() {
    let inst = git_fixture::serve(
        Instance::builder()
            .git_shim()
            .virtual_clock()
            .bootstrap_env("SHIM_GATE", "test/gate"),
    );
    let repo = Repo::new(&inst.path("t").join("a"));
    let mut hold = Hold::new(inst.home());
    let gate = inst.path("test").join("gate");
    fs::write(&gate, format!("{}\ndiff-index\n", hold.arg())).unwrap();
    let mut app = TestApp::connect_answering(&inst);
    let (project, worktree) = dirty(&repo, &mut app);
    app.ok(
        "app.view",
        json!({"visible": true, "focused": true, "selected_project": project, "selected_worktree": worktree}),
    );
    hold.wait_reached();
    fs::remove_file(&gate).unwrap();
    // Longer than a quick count, shorter than its limit.
    inst.clock().advance(Duration::from_millis(1700));
    hold.release();
    let one = json!({"added": 1, "removed": 0});
    wait_for("the count", PATIENCE, || (lines(&mut app) == one).then_some(()));
    app.ok("worktree.list", json!({"refresh": true}));
    assert_eq!(lines(&mut app), one, "kept in the pause");
}
