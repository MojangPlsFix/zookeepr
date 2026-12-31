use serde_json::json;
use zookeepr_proto::model::{ProjectView, Worktree};
use zookeepr_proto::msg::TerminalInfo;

use super::*;
use crate::vm::agents::{EnvLists, sessions};

const MIN: u64 = 60_000;
pub(crate) const NOW: u64 = 1_797_172_320_000;

pub(crate) fn project(env: &str, id: &str, name: &str) -> ProjectView {
    serde_json::from_value(
        json!({"env": env, "id": id, "name": name, "root": format!("/src/{name}"),
                                  "kind": "git", "order": 0}),
    )
    .unwrap()
}

pub(crate) fn worktree(env: &str, id: &str, project: &str, path: &str, main: bool) -> Worktree {
    serde_json::from_value(
        json!({"id": id, "project": project, "env": env, "name": path.rsplit('/').next(),
                                  "path": path, "main": main, "order": 0,
            "branch": if main { Some("main") } else { path.rsplit('/').next() }}),
    )
    .unwrap()
}

fn tab(env: &str, id: &str, path: &str, title: &str, harness: &str, status: Option<(&str, u64, &str)>) -> TerminalInfo {
    let mut value = json!({"id": id, "title": title, "env": env, "cwd": path, "worktree": path,
                           "kind": if harness == "shell" { "shell" } else { "command" }, "running": true,
                           "persistence": "durable"});
    if harness != "shell" {
        value["harness"] = json!(harness);
    }
    if let Some((state, ago, msg)) = status {
        value["status"] = json!({"word": state, "msg": msg, "seq": 1, "since_ms": NOW - ago * MIN, "state": state});
    }
    serde_json::from_value(value).unwrap()
}

pub(crate) const UB: &str = "wsl:Ubuntu";
pub(crate) const WIN: &str = "native";

/// The environments of `f3-go-to-session` (base-f3): Windows with one agent, Ubuntu with its tabs.
pub(crate) fn with_f3<T>(read: impl FnOnce(&[EnvLists<'_>]) -> T) -> T {
    let ub_projects = vec![project(UB, "p_zk", "zookeepr"), project(UB, "p_herdr", "herdr-app")];
    let ub_worktrees = vec![
        worktree(UB, "w_zkmain", "p_zk", "/src/zookeepr", true),
        worktree(UB, "w_ui", "p_zk", "/src/zookeepr.wt/ui-mockups", false),
        worktree(UB, "w_login", "p_zk", "/src/zookeepr.wt/login", false),
        worktree(UB, "w_herdr", "p_herdr", "/src/herdr-app", true),
    ];
    let ub_tabs = vec![
        tab(
            UB,
            "t_updateplanmd",
            "/src/zookeepr.wt/ui-mockups",
            "Update PLAN.md",
            "claude",
            Some(("blocked", 2, "Allow edit to docs/PLAN.md?")),
        ),
        tab(UB, "t_uishell", "/src/zookeepr.wt/ui-mockups", "shell", "shell", None),
        tab(
            UB,
            "t_logincodex",
            "/src/zookeepr.wt/login",
            "codex",
            "codex",
            Some(("working", 12, "Updating the token refresh path")),
        ),
        tab(
            UB,
            "t_cargowatch",
            "/src/zookeepr.wt/login",
            "cargo watch",
            "shell",
            None,
        ),
        tab(
            UB,
            "t_zkcodex",
            "/src/zookeepr",
            "codex",
            "codex",
            Some(("done", 4, "Tests pass, ready for review")),
        ),
        TerminalInfo {
            // base-f3 `last_active` 2026-12-12T14:32: a day before the clock.
            last_active_ms: Some(NOW - 24 * 60 * MIN),
            ..tab(UB, "t_zknvim", "/src/zookeepr", "nvim docs/PLAN.md", "shell", None)
        },
        tab(
            UB,
            "t_herdromp",
            "/src/herdr-app",
            "Plan split-pane layout",
            "omp",
            Some(("working", 6, "Reading src/layout/tree.rs")),
        ),
    ];
    let win_projects = vec![project(WIN, "p_mc", "mc-modpack")];
    let win_worktrees = vec![worktree(WIN, "w_mc", "p_mc", "C:/src/mc-modpack", true)];
    let win_tabs = vec![tab(
        WIN,
        "t_mcclaude",
        "C:/src/mc-modpack",
        "Upgrade to 1.21.4",
        "claude",
        Some(("working", 25, "Writing the upgrade plan to NOTES.md")),
    )];
    read(&[
        EnvLists {
            id: WIN,
            label: "Windows",
            stale: false,
            known_ms: 0,
            projects: &win_projects,
            worktrees: &win_worktrees,
            terminals: &win_tabs,
        },
        EnvLists {
            id: UB,
            label: "WSL · Ubuntu",
            stale: false,
            known_ms: 0,
            projects: &ub_projects,
            worktrees: &ub_worktrees,
            terminals: &ub_tabs,
        },
    ])
}

fn target(env: &str, tab: &str) -> Target {
    Target {
        env: env.into(),
        project: Some("p_zk".into()),
        worktree: Some("w_ui".into()),
        tab: Some(tab.into()),
    }
}

/// AC-PAL-18: a jump into a stopped distro is kept through the start confirmation: confirming the start of its
/// environment makes it wait, and it is due once that environment lists the tab and worktree, once.
#[test]
fn a_jump_survives_the_start_confirmation_and_is_due_once_listed() {
    let t = target(UB, "t_uishell");
    let mut jump = Jump::default();
    assert_eq!(jump.due(UB, |_| true), None, "nothing to do");
    jump.ask(t.clone());
    assert_eq!(jump.due(UB, |_| true), None, "still asking: nothing started");
    jump.confirm(WIN);
    assert_eq!(
        jump,
        Jump::Asking(t.clone()),
        "another environment's start is not this jump's"
    );
    jump.confirm(UB);
    assert_eq!(jump, Jump::Waiting(t.clone()));
    assert_eq!(jump.due(WIN, |_| true), None, "another environment's lists");
    assert_eq!(jump.due(UB, |_| false), None, "the tab is not listed yet");
    assert_eq!(jump, Jump::Waiting(t.clone()), "it waits");
    assert_eq!(jump.due(UB, |_| true), Some(t));
    assert_eq!(jump, Jump::Idle);
    assert_eq!(jump.due(UB, |_| true), None, "made once");
}

/// A dismissed confirmation drops the jump; one waiting on a started environment is dropped by going to another
/// environment (not by going to its own), a new jump replaces the old one, and `cancel` drops any.
#[test]
fn a_jump_is_dropped_when_the_user_moves_on() {
    let t = target(UB, "t_uishell");
    let mut jump = Jump::default();
    jump.ask(t.clone());
    jump.dismiss();
    assert_eq!(jump, Jump::Idle);
    jump.wait(t.clone());
    jump.dismiss();
    assert_eq!(jump, Jump::Waiting(t.clone()), "a started environment keeps waiting");
    jump.moved_to(UB);
    assert_eq!(jump, Jump::Waiting(t.clone()));
    jump.moved_to(WIN);
    assert_eq!(jump, Jump::Idle);
    jump.ask(t.clone());
    jump.moved_to(WIN);
    assert_eq!(
        jump,
        Jump::Idle,
        "a confirmation for another environment is dropped too"
    );
    jump.wait(t.clone());
    jump.given_up(WIN);
    assert_eq!(jump, Jump::Waiting(t.clone()));
    jump.given_up(UB);
    assert_eq!(jump, Jump::Idle, "its core will not come");
    jump.ask(t.clone());
    jump.given_up(UB);
    assert_eq!(jump, Jump::Asking(t.clone()), "its start is still asked");
    jump.wait(t);
    let other = target(WIN, "t_mcclaude");
    jump.ask(other.clone());
    assert_eq!(jump, Jump::Asking(other), "the newest jump wins");
    jump.cancel();
    assert_eq!(jump, Jump::Idle);
}

/// A target is listed once everything it names is in the environment's lists: its tab, worktree and project.
#[test]
fn a_target_is_listed_with_all_it_names() {
    let projects = vec![project(UB, "p_zk", "zookeepr")];
    let worktrees = vec![worktree(UB, "w_ui", "p_zk", "/src/zookeepr.wt/ui-mockups", false)];
    let terminals = vec![tab(
        UB,
        "t_uishell",
        "/src/zookeepr.wt/ui-mockups",
        "shell",
        "shell",
        None,
    )];
    let t = target(UB, "t_uishell");
    assert!(listed(&t, &terminals, &projects, &worktrees));
    assert!(!listed(&t, &[], &projects, &worktrees), "no tab");
    assert!(!listed(&t, &terminals, &projects, &[]), "no worktree yet");
    assert!(!listed(&t, &terminals, &[], &worktrees), "no project yet");
    assert!(!listed(&target(UB, "t_other"), &terminals, &projects, &worktrees));
    let loose = Target {
        project: None,
        worktree: None,
        ..t.clone()
    };
    assert!(
        listed(&loose, &terminals, &[], &[]),
        "a tab outside every worktree needs none"
    );
    let main = Target {
        worktree: None,
        tab: None,
        ..t
    };
    assert!(listed(&main, &[], &projects, &[]), "a project needs no tab");
}

/// AC-KEY-12: a focus request shows the worktree it names, else its terminal's own (in that request's environment).
#[test]
fn ac_key_12_focus_shows_the_terminals_worktree() {
    let all = with_f3(sessions);
    let named = Some("w_login".to_owned());
    assert_eq!(
        focus_worktree(named, Some("t_uishell"), UB, &all).as_deref(),
        Some("w_login")
    );
    assert_eq!(
        focus_worktree(None, Some("t_uishell"), UB, &all).as_deref(),
        Some("w_ui")
    );
    assert_eq!(
        focus_worktree(None, Some("t_mcclaude"), WIN, &all).as_deref(),
        Some("w_mc")
    );
    assert_eq!(
        focus_worktree(None, Some("t_mcclaude"), UB, &all),
        None,
        "another environment's terminal"
    );
    assert_eq!(focus_worktree(None, Some("t_gone"), UB, &all), None);
    assert_eq!(focus_worktree(None, None, UB, &all), None);
}
