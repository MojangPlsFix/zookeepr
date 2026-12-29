//! What `terminal list` and the events tell of a tab, and moving one to another worktree, against a real daemon.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use std::fs;
use std::path::Path;

use serde_json::{Value, json};
#[cfg(unix)]
use zookeepr_proto::msg::EventBody;
use zookeepr_testkit::Instance;
#[cfg(unix)]
use zookeepr_testkit::{PATIENCE, TestApp, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

#[track_caller]
fn err(inst: &Instance, args: &[&str], code: &str) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_err(code).clone()
}

fn s(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn id_of(v: &Value) -> String {
    v["id"].as_str().unwrap().to_owned()
}

fn ids(list: &Value) -> Vec<String> {
    list.as_array().unwrap().iter().map(id_of).collect()
}

/// AC-CLI-67: a tab goes to another worktree with its program running on, in the folder it is in, and is still there after
/// the core was started anew.
#[test]
fn a_tab_moves_to_another_worktree_while_its_program_runs_on() {
    let inst = Instance::builder().build();
    inst.start_daemon_direct();
    let dirs = ["app", "web"].map(|name| {
        let dir = inst.path("src").join(name);
        fs::create_dir_all(&dir).unwrap();
        ok(&inst, &["project", "add", &s(&dir), "--folder"]);
        s(&dir)
    });
    let new = |dir: &str| id_of(&ok(&inst, &["terminal", "new", "--cwd", dir]));
    let (moved, stays, there) = (new(&dirs[0]), new(&dirs[0]), new(&dirs[1]));
    let of = |dir: &str| ok(&inst, &["terminal", "list", "--worktree", dir]);
    ok(&inst, &["terminal", "move", &moved, "--worktree", &dirs[1]]);
    assert_eq!(ids(&of(&dirs[0])), [stays.as_str()]);
    let now = of(&dirs[1]);
    assert_eq!(ids(&now), [&there, &moved].map(String::as_str));
    assert_eq!((&now[1]["running"], &now[1]["cwd"]), (&json!(true), &json!(dirs[0])));

    ok(&inst, &["core", "restart"]);
    let after = of(&dirs[1]);
    assert_eq!(ids(&after), [&there, &moved].map(String::as_str));
    assert_eq!(after[1]["running"], true);
    // To a place there at once.
    ok(&inst, &["terminal", "move", &moved, "0", "--worktree", &dirs[0]]);
    assert_eq!(ids(&of(&dirs[0])), [&moved, &stays].map(String::as_str));
    err(
        &inst,
        &["terminal", "move", &moved, "--worktree", "nope"],
        "worktree_not_found",
    );
}

/// AC-TABS-41: the list tells how a shell's last command went, that one runs, and that also after the core was replaced.
#[cfg(unix)]
#[test]
fn the_list_tells_how_the_last_command_went() {
    let inst = Instance::builder().build();
    inst.start_daemon_direct();
    let dir = inst.path("src").join("app");
    fs::create_dir_all(&dir).unwrap();
    ok(&inst, &["project", "add", &s(&dir), "--folder"]);
    let t = id_of(&ok(&inst, &["terminal", "new", "--cwd", &s(&dir)]));
    let told = || ok(&inst, &["terminal", "list"])[0]["command"].clone();
    let until = |want: Value| wait_for("the command's state", PATIENCE, || (told() == want).then_some(()));
    ok(&inst, &["terminal", "wait", &t]);
    assert_eq!(told(), Value::Null, "nothing was run yet");
    ok(&inst, &["terminal", "send", &t, "(exit 7)"]);
    until(json!({"state": "ended", "code": 7}));
    ok(&inst, &["terminal", "send", &t, "true"]);
    until(json!({"state": "ended", "code": 0}));
    ok(&inst, &["terminal", "send", &t, "cat"]);
    until(json!({"state": "running"}));
    ok(&inst, &["core", "restart"]);
    until(json!({"state": "running"}));
    ok(&inst, &["terminal", "send-key", &t, "ctrl+d"]);
    until(json!({"state": "ended", "code": 0}));
}

/// AC-TABS-42: what a program prints last is told too, though it comes within the second in which output was told already.
#[cfg(unix)]
#[test]
fn the_last_output_is_told() {
    let inst = Instance::builder().build();
    inst.start_daemon_direct();
    let dir = inst.path("src").join("app");
    fs::create_dir_all(&dir).unwrap();
    ok(&inst, &["project", "add", &s(&dir), "--folder"]);
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    let run = "printf a; sleep 0.1; printf b; sleep 1000";
    ok(&inst, &["terminal", "new", "--cwd", &s(&dir), "--", "sh", "-c", run]);
    app.until("a word for each second with output", |app| {
        let told = app
            .events
            .iter()
            .filter(|e| matches!(&e.body, EventBody::Activity { .. }));
        told.count() == 2
    });
}
