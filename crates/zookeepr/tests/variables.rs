//! The user's own variables in new terminals (AC-CONFIG-24), pushed by an app to a real core.
#![cfg(all(feature = "test-hooks", unix))]

use std::fs;
use std::path::Path;

use serde_json::{Value, json};
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// What a program in a new terminal in `cwd` has in `A`, `B` and `ZOOKEEPR_ENV`.
#[track_caller]
fn seen(inst: &Instance, cwd: &str) -> String {
    let script = "printf '<%s|%s|%s>' \"$A\" \"$B\" \"$ZOOKEEPR_ENV\"; exec cat";
    let made = ok(inst, &["terminal", "new", "--cwd", cwd, "--", "sh", "-c", script]);
    let id = made["id"].as_str().expect("an id").to_owned();
    wait_for("what the program printed", PATIENCE, || {
        let read = ok(inst, &["terminal", "read", &id]);
        let text = read["text"].as_str()?.trim().to_owned();
        text.ends_with('>').then_some(text)
    })
}

/// The nearest one wins, zookeepr's own are not the user's, one that is taken away is gone from the core's file, and a value is
/// in none of the core's logs.
#[test]
fn a_new_terminal_has_the_variables_of_its_worktree_its_project_and_all() {
    let inst = Instance::builder().build();
    inst.start_daemon_direct();
    let [shop, web] = ["shop", "web"].map(|name| {
        let dir = inst.path("src").join(name);
        fs::create_dir_all(dir.join("sub")).unwrap();
        ok(&inst, &["project", "add", &text(&dir), "--folder"]);
        text(&dir)
    });
    let mut app = TestApp::connect(&inst);
    let set = json!({"variables": {
        "everywhere": {"A": "hunter2", "B": "all", "ZOOKEEPR_ENV": "mine"},
        "projects": {shop.clone(): {"A": "project", "B": "project"}},
        "worktrees": {shop.clone(): {"A": "worktree"}},
    }});
    app.ok("core.settings", set);
    let sub = format!("{shop}/sub");
    assert_eq!(seen(&inst, &sub), "<worktree|project|native>");
    assert_eq!(seen(&inst, &web), "<hunter2|all|native>");

    // A core without an app has them too, also after it was started anew.
    drop(app);
    ok(&inst, &["core", "restart"]);
    assert_eq!(seen(&inst, &sub), "<worktree|project|native>");

    // `~` is the home of the one who runs the core, as a shell reads it; in quotes it is what was typed.
    let mut app = TestApp::connect(&inst);
    let home = inst
        .env()
        .iter()
        .find(|(name, _)| name == "HOME")
        .expect("a home")
        .1
        .clone();
    app.ok(
        "core.settings",
        json!({"variables": {"everywhere": {"A": "~/.claude-work", "B": "'~/x'"}}}),
    );
    assert_eq!(seen(&inst, &sub), format!("<{home}/.claude-work|'~/x'|native>"));
    app.ok("core.settings", json!({"variables": {"everywhere": {"B": "all"}}}));
    assert_eq!(seen(&inst, &sub), "<|all|native>");
    // The file before the last write stays beside it, as private as the file itself, until the next one.
    for name in ["core.json", "core.log", "workspace.json"] {
        let text = fs::read_to_string(inst.state().join(name)).expect(name);
        assert!(!text.is_empty() && !text.contains("hunter2"), "{name}");
    }
}
