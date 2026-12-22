use serde_json::json;
use zookeepr_proto::model::{ProjectView, Worktree};
use zookeepr_proto::msg::TerminalInfo;

use super::*;
use crate::vm::agents::{EnvLists, by_recency, sessions};
use crate::vm::palette::{Mode, Palette, SESSION_PLACEHOLDER};
use crate::vm::tabs::{Harness, TabStatus};

const MIN: u64 = 60_000;
const NOW: u64 = 1_797_172_320_000;

fn project(env: &str, id: &str, name: &str) -> ProjectView {
    serde_json::from_value(
        json!({"env": env, "id": id, "name": name, "root": format!("/src/{name}"),
                                  "kind": "git", "order": 0}),
    )
    .unwrap()
}

fn worktree(env: &str, id: &str, project: &str, path: &str, main: bool) -> Worktree {
    serde_json::from_value(
        json!({"id": id, "project": project, "env": env, "name": path.rsplit('/').next(),
                                  "path": path, "main": main, "order": 0, "branch": "main"}),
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

const UB: &str = "wsl:Ubuntu";
const WIN: &str = "native";

/// The sessions of `f3-go-to-session` (base-f3): Ubuntu's tabs and one Windows agent.
fn f3() -> Vec<crate::vm::agents::Session> {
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
    sessions(&[
        EnvLists {
            id: WIN,
            label: "Windows",
            stale: false,
            projects: &win_projects,
            worktrees: &win_worktrees,
            terminals: &win_tabs,
        },
        EnvLists {
            id: UB,
            label: "WSL · Ubuntu",
            stale: false,
            projects: &ub_projects,
            worktrees: &ub_worktrees,
            terminals: &ub_tabs,
        },
    ])
}

fn palette(query: &str) -> (Palette, GoToSession) {
    let all = f3();
    let jump = GoToSession::new(&by_recency(&all), NOW);
    let mut palette = Palette::open(Mode::GoToSession, jump.items());
    palette.set_query(query);
    (palette, jump)
}

fn titles(p: &Palette) -> Vec<String> {
    p.results()
        .iter()
        .map(|r| p.items()[r.index].title.to_string())
        .collect()
}

/// AC-PAL-15: every terminal of every environment, as two-line rows (glyph · harness icon · title, then
/// `Env › project › worktree · message`), first one selected.
#[test]
fn ac_pal_15_rows_span_environments_and_read_two_lines() {
    let (p, jump) = palette("");
    assert_eq!(p.mode().placeholder(), SESSION_PLACEHOLDER);
    assert_eq!(p.results().len(), 8);
    assert_eq!(p.selected_index(), Some(0));
    let first = &p.items()[0];
    assert_eq!(first.title, "Update PLAN.md");
    assert_eq!(
        first.lead,
        Lead::Agent {
            status: Some(TabStatus::Blocked),
            icon: Harness::Claude.icon()
        }
    );
    let second = first.second.as_ref().unwrap();
    assert_eq!(
        second.text,
        "WSL · Ubuntu › zookeepr › ui-mockups · Allow edit to docs/PLAN.md?"
    );
    assert_eq!(first.end.as_deref(), Some("2m"));
    let windows = p.items().iter().find(|i| i.title == "Upgrade to 1.21.4").unwrap();
    assert_eq!(
        windows.second.as_ref().unwrap().text,
        "Windows › mc-modpack › main · Writing the upgrade plan to NOTES.md"
    );
    // A shell: no glyph, the shell icon, no message; its time is its last activity (AC-COPY-09).
    let shell = p.items().iter().find(|i| i.title == "nvim docs/PLAN.md").unwrap();
    assert_eq!(
        shell.lead,
        Lead::Agent {
            status: None,
            icon: Harness::Shell.icon()
        }
    );
    assert_eq!(
        (shell.second.as_ref().unwrap().text.as_ref(), shell.end.as_deref()),
        ("WSL · Ubuntu › zookeepr › main", Some("1d"))
    );
    // A shell without a recorded activity (a daemon that predates the field) has no time.
    let silent = p.items().iter().find(|i| i.title == "cargo watch").unwrap();
    assert_eq!(silent.end, None);
    // Keys resolve to their environment, project, worktree and tab.
    let target = jump.resolve(&first.id).unwrap();
    assert_eq!(
        target,
        &Target {
            env: UB.into(),
            project: Some("p_zk".into()),
            worktree: Some("w_ui".into()),
            tab: "t_updateplanmd".into()
        }
    );
    assert_eq!(first.id, "session:wsl:Ubuntu/t_updateplanmd");
    assert!(jump.resolve("session:native/t_updateplanmd").is_none());
}

/// AC-PAL-16: `plan` lists, by recency, the rows holding it as a run in the title or second line, highlighted.
#[test]
fn ac_pal_16_plan_matches_titles_and_second_lines_by_recency() {
    let (p, _) = palette("plan");
    assert_eq!(
        titles(&p),
        [
            "Update PLAN.md",
            "Plan split-pane layout",
            "Upgrade to 1.21.4",
            "nvim docs/PLAN.md"
        ]
    );
    let ranked = &p.results()[0];
    assert_eq!(ranked.ranges, vec![7..11]);
    let second = &p.items()[ranked.index].second.as_ref().unwrap().text;
    assert_eq!(&second[ranked.second[0].clone()], "PLAN");
    // A second-line-only match highlights only there.
    let upgrade = &p.results()[2];
    assert!(upgrade.ranges.is_empty());
    let text = &p.items()[upgrade.index].second.as_ref().unwrap().text;
    assert_eq!(&text[upgrade.second[0].clone()], "plan");
}

/// AC-PAL-26: the agent message is searched; `token refresh` lists exactly `t_logincodex`.
#[test]
fn ac_pal_26_message_search() {
    let (p, jump) = palette("token refresh");
    assert_eq!(p.results().len(), 1);
    let item = &p.items()[p.results()[0].index];
    assert_eq!(jump.resolve(&item.id).unwrap().tab, "t_logincodex");
    let text = &item.second.as_ref().unwrap().text;
    assert_eq!(&text[p.results()[0].second[0].clone()], "token refresh");
}

/// D30b: the harness name matches though it is not drawn; a worktree name matches through the second line.
#[test]
fn harness_and_worktree_match() {
    let (p, _) = palette("claude code");
    assert_eq!(titles(&p), ["Update PLAN.md", "Upgrade to 1.21.4"]);
    assert!(p.results().iter().all(|r| r.ranges.is_empty() && r.second.is_empty()));
    let (p, _) = palette("LOGIN");
    assert_eq!(titles(&p), ["codex", "cargo watch"]);
    let (p, _) = palette("zzz");
    assert!(p.results().is_empty());
}

/// AC-COPY-14: the placeholder is `copy.palette_session_placeholder`, short, with no chord.
#[test]
fn ac_copy_14_session_placeholder() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table =
        toml::from_str(&std::fs::read_to_string(path).expect("read ui-spec.toml")).expect("parse ui-spec.toml");
    assert_eq!(
        Some(SESSION_PLACEHOLDER),
        spec["copy"]["palette_session_placeholder"].as_str()
    );
    let max = spec["limits"]["placeholder_max_chars"]
        .as_integer()
        .expect("limits.placeholder_max_chars");
    assert!(SESSION_PLACEHOLDER.chars().count() as i64 <= max);
    assert!(!SESSION_PLACEHOLDER.contains("Ctrl"));
}

fn target(env: &str, tab: &str) -> Target {
    Target {
        env: env.into(),
        project: Some("p_zk".into()),
        worktree: Some("w_ui".into()),
        tab: tab.into(),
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
    jump.wait(t);
    let other = target(WIN, "t_mcclaude");
    jump.ask(other.clone());
    assert_eq!(jump, Jump::Asking(other), "the newest jump wins");
    jump.cancel();
    assert_eq!(jump, Jump::Idle);
}

/// A target is listed once its tab, and its worktree when it names one, are in the environment's lists.
#[test]
fn a_target_is_listed_with_its_tab_and_worktree() {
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
    assert!(listed(&t, &terminals, &worktrees));
    assert!(!listed(&t, &[], &worktrees), "no tab");
    assert!(!listed(&t, &terminals, &[]), "no worktree yet");
    assert!(!listed(&target(UB, "t_other"), &terminals, &worktrees));
    let loose = Target { worktree: None, ..t };
    assert!(
        listed(&loose, &terminals, &[]),
        "a tab outside every worktree needs none"
    );
}

/// AC-KEY-12: a focus request shows the worktree it names, else its terminal's own (in that request's environment).
#[test]
fn ac_key_12_focus_shows_the_terminals_worktree() {
    let all = f3();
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
