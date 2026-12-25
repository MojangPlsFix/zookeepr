//! `worktree create --agent` against a real daemon with real git repos and the fake harnesses (M3.A12; D34, D44):
//! the agent starts at once in its own tab of the new or reused worktree with the prompt as one argv element, a
//! missing harness creates nothing, and focus is asked for only with `--focus` (AC-WTREE-16). The daemon's `git` is
//! the testkit's `git-shim` (`just e2e-build`).
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::time::Duration;

use git_fixture::{Repo, s};
use serde_json::{Value, json};
use zookeepr_proto::msg::EventBody;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// The fake's launch record of terminal `t`.
fn launch_of(inst: &Instance, t: &str) -> Value {
    wait_for(&format!("the fake launch of {t}"), PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
    })
}

fn focus_events(app: &TestApp) -> Vec<zookeepr_proto::msg::FocusRequested> {
    app.events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::FocusRequested(f) => Some(f.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn create_with_agent_starts_immediately() {
    let inst = git_fixture::serve(Instance::builder().git_shim().fake_harnesses(&["claude"]));
    let repo = Repo::new(&inst.path("t"));
    ok(&inst, &["project", "add", &s(&repo.root)]);
    // The agents keep running.
    inst.fake().script("idle.zkfake", "wait ctl\n");
    inst.fake().plan("[default]\nscript = \"idle.zkfake\"\n");
    let mut app = TestApp::connect(&inst);
    app.subscribe();

    let create = [
        "worktree",
        "create",
        "feat/a",
        "--project",
        "app",
        "--agent",
        "claude",
        "--prompt",
        "hi there",
    ];
    let r = ok(&inst, &create);
    assert_eq!(r["created"], true, "{r}");
    let t = r["agent_terminal"].as_str().unwrap().to_owned();
    assert!(t.starts_with("t_"), "{r}");
    let path = r["worktree"]["path"].as_str().unwrap().to_owned();
    let launch = launch_of(&inst, &t);
    let argv = zookeepr_testkit::fake_harness::launch_argv(&launch);
    assert_eq!(
        (launch["name"].as_str(), argv.last().map(String::as_str)),
        (Some("claude"), Some("hi there"))
    );
    assert_eq!(argv.iter().filter(|a| a.contains("hi")).count(), 1, "{argv:?}");
    assert_eq!(launch["cwd"], path.as_str());
    let list = ok(&inst, &["terminal", "list"]);
    let tab = list
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == t.as_str())
        .unwrap()
        .clone();
    assert_eq!(
        (tab["running"].as_bool(), tab["worktree"].as_str()),
        (Some(true), Some(path.as_str()))
    );
    let workspace = inst.workspace_json().unwrap().to_string();
    for word in ["pending", "approval"] {
        assert!(
            !r.to_string().contains(word) && !workspace.contains(word),
            "{word}: {r} {workspace}"
        );
    }
    // Focus: not asked for without `--focus`.
    assert_eq!(r["focused"], false);
    app.drain_for(Duration::from_millis(100));
    assert!(focus_events(&app).is_empty(), "{:?}", focus_events(&app));

    // Reuse: the same command on the existing checkout starts another agent there, focused when asked.
    app.ok("app.view", json!({"visible": true, "focused": true}));
    let mut again = create.to_vec();
    again.push("--focus");
    let r = ok(&inst, &again);
    assert_eq!(
        (r["created"].as_bool(), r["focused"].as_bool()),
        (Some(false), Some(true)),
        "{r}"
    );
    let second = r["agent_terminal"].as_str().unwrap().to_owned();
    assert_ne!(second, t);
    let launch = launch_of(&inst, &second);
    assert_eq!(launch["cwd"], path.as_str());
    assert_eq!(launch["argv"].as_array().unwrap().last().unwrap(), "hi there");
    app.until("focus_requested", |app| !focus_events(app).is_empty());
    let focus = focus_events(&app);
    assert_eq!(focus.len(), 1, "{focus:?}");
    assert_eq!(focus[0].terminal.as_ref().map(ToString::to_string), Some(second));
    assert_eq!(
        focus[0].worktree.as_ref().map(ToString::to_string).as_deref(),
        r["worktree"]["id"].as_str()
    );

    // A missing harness creates nothing: no directory, no branch (R8).
    inst.cli()
        .args([
            "worktree",
            "create",
            "feat/b",
            "--project",
            "app",
            "--agent",
            "pi",
            "--prompt",
            "x",
        ])
        .run()
        .assert_err("harness_not_found");
    let dirs = std::fs::read_dir(repo.root.parent().unwrap().join("app.worktrees"))
        .unwrap()
        .count();
    assert_eq!(dirs, 1, "only feat/a's directory");
    let listed = repo.git(&repo.root, &["worktree", "list", "--porcelain"]);
    assert_eq!(
        listed.lines().filter(|l| l.starts_with("worktree ")).count(),
        2,
        "{listed}"
    );
    assert_eq!(repo.git(&repo.root, &["branch", "--list", "feat/b"]).trim(), "");
}
