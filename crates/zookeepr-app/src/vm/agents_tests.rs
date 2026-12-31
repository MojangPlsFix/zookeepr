use serde_json::{Value, json};
use zookeepr_proto::model::{ProjectView, Shown, StatusView, Worktree};
use zookeepr_proto::msg::TerminalInfo;

use super::*;

#[path = "agents_rest_tests.rs"]
mod rest;

const MIN: u64 = 60_000;
/// 2026-12-13T14:32:00Z, the fixtures' clock.
pub(crate) const NOW: u64 = 1_797_172_320_000;

pub(crate) fn project(env: &str, id: &str, name: &str, order: u32) -> ProjectView {
    serde_json::from_value(
        json!({"env": env, "id": id, "name": name, "root": format!("/src/{name}"),
                                  "kind": "git", "order": order}),
    )
    .unwrap()
}

pub(crate) fn worktree(env: &str, id: &str, project: &str, path: &str, main: bool, extra: Value) -> Worktree {
    let mut value = json!({"id": id, "project": project, "env": env, "name": path.rsplit('/').next(),
                           "path": path, "main": main, "order": 0,
                           "branch": if main { Some("main") } else { path.rsplit('/').next() }});
    value
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::from_value(value).unwrap()
}

/// A terminal in `worktree` (a path); `status` is `(state, minutes ago, msg)`.
pub(crate) fn tab(
    env: &str,
    id: &str,
    worktree: &str,
    title: &str,
    harness: Option<&str>,
    status: Option<(&str, u64, &str)>,
) -> TerminalInfo {
    let mut value = json!({"id": id, "title": title, "env": env, "cwd": worktree, "worktree": worktree,
                           "kind": if harness.is_some() { "command" } else { "shell" }, "running": true,
                           "persistence": "durable"});
    if let Some(h) = harness {
        value["harness"] = json!(h);
    }
    if let Some((state, ago, msg)) = status {
        let (state, error) = match state {
            "error" => ("blocked", true),
            other => (other, false),
        };
        value["status"] = json!({"word": state, "msg": msg, "seq": 1, "since_ms": NOW - ago * MIN,
                                 "state": state, "error": error});
    }
    serde_json::from_value(value).unwrap()
}

struct Env {
    id: &'static str,
    label: &'static str,
    stale: bool,
    projects: Vec<ProjectView>,
    worktrees: Vec<Worktree>,
    terminals: Vec<TerminalInfo>,
}

impl Env {
    fn lists(&self) -> EnvLists<'_> {
        EnvLists {
            id: self.id,
            label: self.label,
            stale: self.stale,
            known_ms: 0,
            projects: &self.projects,
            worktrees: &self.worktrees,
            terminals: &self.terminals,
        }
    }
}

const UB: &str = "wsl:Ubuntu";

/// base-c3's WSL · Ubuntu: zookeepr (main, ui-mockups, login) and herdr-app (main), `t_logincodex` listed first.
fn ubuntu() -> Env {
    Env {
        id: UB,
        label: "WSL · Ubuntu",
        stale: false,
        // Listed out of user order: herdr-app (order 1) arrives first.
        projects: vec![
            project(UB, "p_herdr", "herdr-app", 1),
            project(UB, "p_zk", "zookeepr", 0),
        ],
        worktrees: vec![
            worktree(UB, "w_zkmain", "p_zk", "/src/zookeepr", true, json!({})),
            worktree(UB, "w_ui", "p_zk", "/src/zookeepr.wt/ui-mockups", false, json!({})),
            worktree(
                UB,
                "w_login",
                "p_zk",
                "/src/zookeepr.wt/login",
                false,
                json!({"alias": "Login rework", "name": "Login rework"}),
            ),
            worktree(UB, "w_herdr", "p_herdr", "/src/herdr-app", true, json!({})),
        ],
        terminals: vec![
            tab(
                UB,
                "t_login",
                "/src/zookeepr.wt/login",
                "codex",
                Some("codex"),
                Some(("working", 11, "Updating the token refresh path")),
            ),
            tab(
                UB,
                "t_herdr",
                "/src/herdr-app",
                "omp",
                None,
                Some(("working", 4, "Reading src/layout/tree.rs")),
            ),
            tab(
                UB,
                "t_plan",
                "/src/zookeepr.wt/ui-mockups",
                "Update UI plan",
                Some("claude"),
                Some(("blocked", 2, "Allow edit to docs/PLAN.md?")),
            ),
            tab(UB, "t_zsh", "/src/zookeepr.wt/ui-mockups", "zsh", None, None),
            tab(
                UB,
                "t_zk",
                "/src/zookeepr",
                "codex",
                Some("codex"),
                Some(("done", 38, "Tests pass, ready for review")),
            ),
            tab(UB, "t_home", "/home/u", "bash", None, None),
        ],
    }
}

fn arch() -> Env {
    let a = "wsl:Arch";
    Env {
        id: a,
        label: "WSL · Arch",
        stale: true,
        projects: vec![project(a, "p_pkg", "pkgbuilds", 0)],
        worktrees: vec![worktree(a, "w_pkg", "p_pkg", "/src/pkgbuilds", true, json!({}))],
        terminals: vec![tab(
            a,
            "t_pkg",
            "/src/pkgbuilds",
            "Bump zig to 0.17.1",
            Some("claude"),
            Some(("blocked", 600, "")),
        )],
    }
}

fn tabs(list: &[&Session]) -> Vec<String> {
    list.iter().map(|s| s.tab.clone()).collect()
}

/// AC-PANEL-24: environment → project (user order) → worktree → tab, whatever the statuses; a terminal outside every
/// worktree ends its environment.
#[test]
fn ac_panel_24_stable_order_across_environments() {
    let (ub, arch) = (ubuntu(), arch());
    let all = sessions(&[ub.lists(), arch.lists()]);
    let order: Vec<&str> = all.iter().map(|s| s.tab.as_str()).collect();
    assert_eq!(
        order,
        ["t_zk", "t_plan", "t_zsh", "t_login", "t_herdr", "t_home", "t_pkg"]
    );
    // A status change moves nothing.
    let mut changed = ubuntu();
    changed.terminals[2] = tab(
        UB,
        "t_plan",
        "/src/zookeepr.wt/ui-mockups",
        "Update UI plan",
        Some("claude"),
        Some(("working", 0, "")),
    );
    changed.terminals[4] = tab(UB, "t_zk", "/src/zookeepr", "codex", Some("codex"), None);
    let again: Vec<String> = sessions(&[changed.lists(), arch.lists()])
        .into_iter()
        .map(|s| s.tab)
        .collect();
    assert_eq!(again, order);
    // Agents: the shells drop out; labels read the project for a main checkout and the worktree otherwise.
    let listed = agents(&all);
    assert_eq!(tabs(&listed), ["t_zk", "t_plan", "t_login", "t_herdr", "t_pkg"]);
    let labels: Vec<&str> = listed.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(
        labels,
        ["zookeepr", "ui-mockups", "Login rework", "herdr-app", "pkgbuilds"]
    );
    let first = listed[0];
    assert_eq!(
        (
            first.env.as_str(),
            first.project.as_deref(),
            first.worktree.as_deref(),
            first.worktree_name.as_str()
        ),
        (UB, Some("p_zk"), Some("w_zkmain"), "main")
    );
    assert_eq!(first.place(), "WSL · Ubuntu › zookeepr › main");
    let home = all.iter().find(|s| s.tab == "t_home").unwrap();
    assert_eq!(
        (home.label.as_str(), home.place()),
        ("u", "WSL · Ubuntu › u".to_owned())
    );
    assert_eq!((home.harness, home.agent, home.status), (Harness::Shell, false, None));
}

/// The harness comes from the record, else from the status; a record without either still makes an agent.
#[test]
fn harness_and_status_of_a_session() {
    let ub = ubuntu();
    let all = sessions(&[ub.lists()]);
    let by = |id: &str| all.iter().find(|s| s.tab == id).unwrap();
    assert_eq!(
        (by("t_plan").harness, by("t_plan").status),
        (Harness::Claude, Some(TabStatus::Blocked))
    );
    // `t_herdr` has no harness on its record and no `app`: a status record alone makes it an agent.
    assert_eq!((by("t_herdr").harness, by("t_herdr").agent), (Harness::Shell, true));
    let mut info = tab(UB, "t_x", "/src/herdr-app", "x", None, Some(("working", 1, "")));
    info.status.as_mut().unwrap().status.harness = Some("omp".into());
    let lists = Env {
        terminals: vec![info],
        ..ubuntu()
    };
    assert_eq!(sessions(&[lists.lists()])[0].harness, Harness::Omp);
    assert_eq!(by("t_plan").since_ms, Some(NOW - 2 * MIN));
    assert_eq!(by("t_plan").age(NOW).as_deref(), Some("2m"));
    assert_eq!(by("t_zsh").age(NOW), None);
    assert_eq!(by("t_plan").msg.as_deref(), Some("Allow edit to docs/PLAN.md?"));
    // An empty message is none.
    assert_eq!(sessions(&[arch().lists()])[0].msg, None);
    assert_eq!(by("t_plan").agent_tooltip(), "Claude Code · ui-mockups");
}

/// AC-AGENT-48 (panel): a shell tab whose agent is gone keeps a status record the daemon emptied (no word, `app`
/// or `msg`); it lists as the shell it is, aged by its last activity. Any one reported field keeps it an agent.
#[test]
fn a_shell_whose_agent_is_gone_lists_as_a_shell() {
    let gone = |edit: fn(&mut zookeepr_proto::model::AgentStatus)| {
        let mut info = tab(UB, "t_gone", "/src/herdr-app", "zsh", None, Some(("idle", 3, "")));
        info.last_active_ms = Some(NOW - MIN);
        let status = &mut info.status.as_mut().unwrap().status;
        (status.word, status.msg, status.seq) = (None, None, 9);
        edit(status);
        let lists = Env {
            terminals: vec![info],
            ..ubuntu()
        };
        sessions(&[lists.lists()]).remove(0)
    };
    let shell = gone(|_| {});
    assert_eq!(
        (shell.harness, shell.agent, shell.status),
        (Harness::Shell, false, None)
    );
    assert_eq!((shell.since_ms, shell.msg), (Some(NOW - MIN), None));
    let app = gone(|s| (s.app, s.harness) = (Some("claude-code".into()), Some("claude".into())));
    assert_eq!((app.harness, app.agent), (Harness::Claude, true));
    assert!(gone(|s| s.word = Some(zookeepr_proto::model::Word::Idle)).agent);
    assert!(gone(|s| s.msg = Some("left".into())).agent);
}

/// AC-PANEL-23 (lists): messages are sanitized once, for every list.
#[test]
fn ac_panel_23_session_messages_are_sanitized() {
    let msg = format!(
        "Run cargo test\u{202E} -p zookeepr-app?\u{200B}\u{2066}{}",
        "x".repeat(2100)
    );
    let lists = Env {
        terminals: vec![tab(
            UB,
            "t_fix",
            "/src/herdr-app",
            "claude",
            Some("claude"),
            Some(("blocked", 5, &msg)),
        )],
        ..ubuntu()
    };
    let shown = sessions(&[lists.lists()])[0].msg.clone().unwrap();
    assert!(shown.starts_with("Run cargo test -p zookeepr-app?"), "{shown:.40}");
    assert!(!shown.contains(['\u{202E}', '\u{200B}', '\u{2066}']));
    assert!(shown.len() <= 2048 && shown.ends_with('…'));
}

/// What tells the user now (a toast) takes each terminal's latest message, sanitized, over the one its paced row
/// still shows (AC-STAT-13).
#[test]
fn sessions_take_their_terminals_latest_messages() {
    let lists = Env {
        terminals: vec![
            tab(
                UB,
                "t_fix",
                "/src/herdr-app",
                "claude",
                Some("claude"),
                Some(("working", 5, "Reading")),
            ),
            tab(
                UB,
                "t_plan",
                "/src/herdr-app",
                "claude",
                Some("claude"),
                Some(("working", 5, "Planning")),
            ),
        ],
        ..ubuntu()
    };
    let latest = tab(
        UB,
        "t_fix",
        "/src/herdr-app",
        "claude",
        None,
        Some(("blocked", 0, "Allow\u{202E} edit?")),
    );
    let mut listed = sessions(&[lists.lists()]);
    with_latest_msgs(&mut listed, |env, tab| {
        latest.status.as_ref().filter(|_| env == UB && tab == "t_fix")
    });
    let msgs: Vec<(&str, Option<&str>)> = listed.iter().map(|s| (s.tab.as_str(), s.msg.as_deref())).collect();
    assert_eq!(msgs, [("t_fix", Some("Allow edit?")), ("t_plan", None)]);
}

/// AC-PANEL-25: a stopped environment's cached agents are listed; its statuses raise no attention.
#[test]
fn ac_panel_25_cached_agents_of_stopped_environments() {
    let (ub, arch) = (ubuntu(), arch());
    let all = sessions(&[ub.lists(), arch.lists()]);
    let pkg = agents(&all).into_iter().find(|s| s.tab == "t_pkg").unwrap();
    assert!(pkg.stale && pkg.status == Some(TabStatus::Blocked));
    assert!(!attention(&all).iter().any(|s| s.tab == "t_pkg"));
}

/// AC-PANEL-20: blocked (unseen errors included) oldest first, then done-unseen oldest first; working, idle and
/// seen ones stay out. `s-attention-overflow`: `t_fixclaude`, `t_updateuiplan`, `t_zkcodex`, `t_herdromp`.
#[test]
fn ac_panel_20_attention_order() {
    let lists = Env {
        terminals: vec![
            tab(
                UB,
                "t_updateuiplan",
                "/src/zookeepr.wt/ui-mockups",
                "Update UI plan",
                Some("claude"),
                Some(("blocked", 2, "")),
            ),
            tab(
                UB,
                "t_herdromp",
                "/src/herdr-app",
                "omp",
                Some("omp"),
                Some(("done", 1, "")),
            ),
            tab(
                UB,
                "t_zkcodex",
                "/src/zookeepr",
                "codex",
                Some("codex"),
                Some(("done", 38, "")),
            ),
            tab(
                UB,
                "t_login",
                "/src/zookeepr.wt/login",
                "codex",
                Some("codex"),
                Some(("working", 11, "")),
            ),
            tab(
                UB,
                "t_fixclaude",
                "/src/zookeepr.wt/login",
                "claude",
                Some("claude"),
                Some(("blocked", 5, "")),
            ),
            tab(
                UB,
                "t_idle",
                "/src/zookeepr.wt/login",
                "pi",
                Some("pi"),
                Some(("idle", 50, "")),
            ),
        ],
        ..ubuntu()
    };
    let all = sessions(&[lists.lists()]);
    assert_eq!(
        tabs(&attention(&all)),
        ["t_fixclaude", "t_updateuiplan", "t_zkcodex", "t_herdromp"]
    );
    // An unseen error is blocked: it sorts with them by age.
    let errored = Env {
        terminals: vec![
            tab(UB, "t_b", "/src/herdr-app", "a", Some("pi"), Some(("blocked", 3, ""))),
            tab(UB, "t_done", "/src/herdr-app", "c", Some("pi"), Some(("done", 90, ""))),
            tab(UB, "t_e", "/src/herdr-app", "b", Some("pi"), Some(("error", 7, ""))),
        ],
        ..ubuntu()
    };
    let all = sessions(&[errored.lists()]);
    assert_eq!(tabs(&attention(&all)), ["t_e", "t_b", "t_done"]);
    assert!(attention(&[]).is_empty());
}

/// AC-PANEL-26: past the cap the idle agents fold into one `+n idle` row after the others, in order.
#[test]
fn ac_panel_26_idle_agents_fold() {
    let lists = Env {
        terminals: vec![
            tab(UB, "t_1", "/src/zookeepr", "a", Some("pi"), Some(("idle", 3, ""))),
            tab(UB, "t_2", "/src/zookeepr", "b", Some("pi"), Some(("working", 3, ""))),
            tab(UB, "t_3", "/src/zookeepr", "c", Some("claude"), None),
            tab(UB, "t_4", "/src/zookeepr", "d", Some("pi"), Some(("blocked", 3, ""))),
        ],
        ..ubuntu()
    };
    let all = sessions(&[lists.lists()]);
    let listed = agents(&all);
    assert_eq!(
        agent_rows(&listed, false),
        [
            AgentRow::Agent(0),
            AgentRow::Agent(1),
            AgentRow::Agent(2),
            AgentRow::Agent(3)
        ]
    );
    assert_eq!(
        agent_rows(&listed, true),
        [AgentRow::Agent(1), AgentRow::Agent(3), AgentRow::Idle(2)]
    );
    assert_eq!(folded_count(&listed), 3);
    // Nothing to fold: every row stays.
    let busy = vec![listed[1], listed[3]];
    assert_eq!(agent_rows(&busy, true), [AgentRow::Agent(0), AgentRow::Agent(1)]);
    assert_eq!(folded_count(&busy), 2);
    assert_eq!((idle_label(6), more_label(2)), ("+6 idle".to_owned(), "+2".to_owned()));
}

/// The keyboard cursor walks the rendered rows: past the cap the folded idle agents are skipped and `+n idle` is a
/// stop of its own, so the first row is the first agent shown, Down reaches the fold and stops there, Up goes back.
#[test]
fn the_cursor_walks_the_rendered_rows() {
    let lists = Env {
        terminals: vec![
            tab(UB, "t_1", "/src/zookeepr", "a", Some("pi"), Some(("idle", 3, ""))),
            tab(UB, "t_2", "/src/zookeepr", "b", Some("pi"), Some(("working", 3, ""))),
            tab(UB, "t_3", "/src/zookeepr", "c", Some("claude"), None),
            tab(UB, "t_4", "/src/zookeepr", "d", Some("pi"), Some(("blocked", 3, ""))),
        ],
        ..ubuntu()
    };
    let all = sessions(&[lists.lists()]);
    let listed = agents(&all);
    let agent = |tab: &str| Cursor::Agent(tab.to_owned());
    let folded = cursor_rows(&listed, &agent_rows(&listed, true));
    assert_eq!(folded, [agent("t_2"), agent("t_4"), Cursor::Idle]);
    let open = cursor_rows(&listed, &agent_rows(&listed, false));
    assert_eq!(open, [agent("t_1"), agent("t_2"), agent("t_3"), agent("t_4")]);

    // Nothing selected: the first rendered row, whichever way it goes.
    assert_eq!(cursor_step(&folded, None, true), Some(agent("t_2")));
    assert_eq!(cursor_step(&folded, None, false), Some(agent("t_2")));
    // A cursor on a folded-away agent is not a rendered row either.
    assert_eq!(cursor_step(&folded, Some(&agent("t_1")), true), Some(agent("t_2")));
    assert_eq!(cursor_step(&folded, Some(&agent("t_2")), true), Some(agent("t_4")));
    assert_eq!(cursor_step(&folded, Some(&agent("t_4")), true), Some(Cursor::Idle));
    assert_eq!(
        cursor_step(&folded, Some(&Cursor::Idle), true),
        Some(Cursor::Idle),
        "held at the end"
    );
    assert_eq!(cursor_step(&folded, Some(&Cursor::Idle), false), Some(agent("t_4")));
    assert_eq!(
        cursor_step(&folded, Some(&agent("t_2")), false),
        Some(agent("t_2")),
        "held at the top"
    );
    assert_eq!(cursor_step(&[], None, true), None);
    // Opening `+2 idle` puts the cursor on the first idle agent.
    assert_eq!(first_idle(&listed).map(|s| s.tab.as_str()), Some("t_1"));
    assert!(first_idle(&[listed[1], listed[3]]).is_none());
}

/// Go to session's order: the latest status change first, then the terminals without one in list order.
#[test]
fn recency_order() {
    let ub = ubuntu();
    let all = sessions(&[ub.lists()]);
    assert_eq!(
        tabs(&by_recency(&all)),
        ["t_plan", "t_herdr", "t_login", "t_zk", "t_zsh", "t_home"]
    );
}

#[test]
fn last_part_of_paths() {
    assert_eq!(last_part("/home/u/"), "u");
    assert_eq!(last_part(r"C:\Users\n\src"), "src");
    assert_eq!(last_part("/"), "/");
    assert_eq!(last_part(""), "");
}

/// AC-KEY-18: a result he looked at leaves the list, and the next press goes on behind it, not back to who waits first.
#[test]
fn next_waiting_goes_round_while_results_are_seen() {
    let mut ub = ubuntu();
    ub.terminals.clear();
    let at = |id: &str, ago, state| tab(UB, id, "/src/zookeepr", id, Some("claude"), Some((state, ago, "")));
    ub.terminals.extend([
        at("t_waits", 9, "blocked"),
        at("t_1", 8, "done"),
        at("t_2", 7, "done"),
        at("t_3", 6, "done"),
    ]);
    let (mut current, mut last, mut went) = (None::<String>, None, Vec::new());
    for _ in 0..5 {
        let all = sessions(&[ub.lists()]);
        let (to, jumped) = next_waiting(&all, current.as_deref().map(|t| (UB, t)), last.as_ref()).expect("one waits");
        let to = to.tab.clone();
        went.push(to.clone());
        // He looks at it.
        if to != "t_waits" {
            ub.terminals.retain(|t| t.id.as_str() != to);
            ub.terminals.push(at(&to, 0, "idle"));
        }
        (current, last) = (Some(to), Some(jumped));
    }
    assert_eq!(went, ["t_waits", "t_1", "t_2", "t_3", "t_waits"]);
    // One that finished in the same moment is not passed over.
    ub.terminals.push(at("t_both", 5, "done"));
    ub.terminals.push(at("t_4", 5, "done"));
    let all = sessions(&[ub.lists()]);
    let (_, both) = next_waiting(&all, Some((UB, "t_waits")), last.as_ref()).expect("two are done");
    ub.terminals.retain(|t| t.id.as_str() != "t_both");
    let all = sessions(&[ub.lists()]);
    let then = next_waiting(&all, Some((UB, "t_both")), Some(&both)).map(|(s, _)| s.tab.as_str());
    assert_eq!(then, Some("t_4"));
    // From elsewhere it begins with who waits first again.
    let all = sessions(&[ub.lists()]);
    let from = next_waiting(&all, Some((UB, "t_1")), last.as_ref()).map(|(s, _)| s.tab.as_str());
    assert_eq!(from, Some("t_waits"));
}

/// AC-KEY-18: `agent.next_blocked` cycles who asks (an unseen error counts), oldest first across the environments, then
/// what finished, wrapping, whatever the list's order; it skips every other state and stale environments.
#[test]
fn next_waiting_cycles_as_attention_lists() {
    let mut ub = ubuntu();
    let blocked_at = |id: &str, ago, state| tab(UB, id, "/src/zookeepr", id, Some("claude"), Some((state, ago, "")));
    ub.terminals.extend([
        blocked_at("t_old", 30, "blocked"),
        blocked_at("t_err", 20, "error"),
        blocked_at("t_done", 40, "done"),
    ]);
    let all = sessions(&[ub.lists()]);
    let tab_of = |current: Option<(&str, &str)>| next_waiting(&all, current, None).map(|(s, _)| s.tab.as_str());
    // Who asks, oldest first: t_old (30 min), t_err (20), t_plan (2); then what finished: t_done (40).
    assert_eq!(tab_of(None), Some("t_old"));
    assert_eq!(tab_of(Some((UB, "t_old"))), Some("t_err"));
    assert_eq!(tab_of(Some((UB, "t_err"))), Some("t_plan"));
    assert_eq!(tab_of(Some((UB, "t_plan"))), Some("t_done"), "finished ones too");
    assert_eq!(
        tab_of(Some((UB, "t_zsh"))),
        Some("t_old"),
        "from a tab that waits for nothing"
    );
    assert_eq!(
        tab_of(Some(("wsl:Other", "t_old"))),
        Some("t_old"),
        "another environment's tab of that id"
    );
    let arch = arch();
    let two = [ub.lists(), arch.lists()];
    let both = sessions(&two);
    assert!(
        next_waiting(&both, None, None).is_some_and(|(s, _)| s.env == UB),
        "the stale environment's agents never count"
    );
    ub.stale = true;
    assert_eq!(next_waiting(&sessions(&[ub.lists()]), None, None), None);
    assert_eq!(next_waiting(&[], None, None), None);
}

/// AC-PANEL-61: what is marked as read is every result nobody looked at, a failed one too, and no question.
#[test]
fn unread_is_every_result_and_no_question() {
    let mut ub = ubuntu();
    let at = |id: &str, state| tab(UB, id, "/src/zookeepr", id, Some("claude"), Some((state, 5, "")));
    ub.terminals = vec![
        at("t_done", "done"),
        at("t_asks", "blocked"),
        at("t_err", "error"),
        at("t_idle", "idle"),
        at("t_works", "working"),
    ];
    let tabs = |all: &[Session]| unread(all).iter().map(|s| s.tab.clone()).collect::<Vec<_>>();
    assert_eq!(tabs(&sessions(&[ub.lists()])), ["t_done", "t_err"]);
    ub.stale = true;
    assert_eq!(tabs(&sessions(&[ub.lists()])), [""; 0], "old news");
}

/// AC-STAT-14: for one terminal, after every status event the tab glyph, the tree glyph (and the collapsed project's
/// count), the Attention row, the Agents row, the window title count and the rail badge describe the same state.
#[test]
fn ac_stat_14_every_surface_agrees_after_each_status_event() {
    use crate::vm::status::{TreeStatus, badge_count, blocked_count, title_count};
    use crate::vm::tabs::TabStatus::{Blocked, Done, Error, Idle, Working};

    const WT: &str = "/src/zookeepr.wt/login";
    // The daemon's display state → its glyph, whether Attention lists it, the blocked agents it adds up to.
    let events = [
        ("working", Working, false, 0),
        ("blocked", Blocked, true, 1),
        ("working", Working, false, 0),
        ("error", Error, true, 1),
        ("done", Done, true, 0),
        ("idle", Idle, false, 0),
        ("blocked", Blocked, true, 1),
        ("done", Done, true, 0),
    ];
    let mut env = Env {
        id: UB,
        label: "WSL · Ubuntu",
        stale: false,
        projects: vec![project(UB, "p_zk", "zookeepr", 0)],
        worktrees: vec![worktree(UB, "w_login", "p_zk", WT, false, json!({}))],
        terminals: Vec::new(),
    };
    for (n, (state, glyph, attention_row, blocked)) in events.into_iter().enumerate() {
        env.terminals = vec![tab(UB, "t_login", WT, "codex", Some("codex"), Some((state, 1, "msg")))];
        let on_tab = status::shown(env.terminals[0].status.as_ref(), false);
        assert_eq!(on_tab, Some(glyph), "event {n} ({state}): the tab glyph");
        let tree = TreeStatus::new(&env.worktrees, [(WT, on_tab, Some("msg"))]);
        assert_eq!(tree.glyph("w_login"), on_tab, "event {n} ({state}): the tree glyph");
        assert_eq!(
            tree.inside("p_zk").blocked,
            blocked,
            "event {n} ({state}): the collapsed project's count"
        );
        let all = sessions(&[env.lists()]);
        let status_in = |rows: Vec<&Session>| rows.into_iter().find(|s| s.tab == "t_login").map(|s| s.status);
        assert_eq!(
            status_in(agents(&all)),
            Some(on_tab),
            "event {n} ({state}): the Agents row"
        );
        assert_eq!(
            status_in(attention(&all)),
            attention_row.then_some(on_tab),
            "event {n} ({state}): the Attention row"
        );
        let count = blocked_count([on_tab]);
        assert_eq!(count, blocked, "event {n} ({state}): blocked agents");
        assert_eq!(badge_count(true, count), blocked, "event {n} ({state}): the rail badge");
        assert_eq!(
            badge_count(false, count),
            0,
            "event {n} ({state}): a lost connection shows none"
        );
        assert_eq!(
            title_count([(true, count)]),
            blocked,
            "event {n} ({state}): the window title"
        );
    }
}

/// A harness's spinner glyph in the terminal's title never reaches Attention, Agents or Go to session rows.
#[test]
fn session_titles_drop_the_spinner_glyph() {
    let env = Env {
        id: "native",
        label: "Native",
        stale: false,
        projects: Vec::new(),
        worktrees: Vec::new(),
        terminals: vec![tab(
            "native",
            "t_1",
            "/w",
            "✳ Ask tool questions…",
            Some("claude"),
            None,
        )],
    };
    let all = sessions(&[env.lists()]);
    assert_eq!(all[0].title, "Ask tool questions…");
}

/// The minute tick redraws only when a drawn age moves: an agent's `2m` → `3m` or `1h` → `2h`, never a shell's
/// time, which no list draws (AC-BUD-02: a focused window of quiet shells draws nothing).
#[test]
fn ages_move_only_with_an_agent_age() {
    let ages_move = |all: &[Session], from, to| !drawn_alike((all, from), (all, to));
    let ub = ubuntu();
    let all = sessions(&[ub.lists()]);
    assert!(ages_move(&all, NOW, NOW + MIN), "t_plan, blocked 2 min ago, reads 3m");
    assert!(!ages_move(&all, NOW, NOW + MIN - 1), "every age still reads the same");

    let mut shell = tab("native", "t_sh", "/w", "zsh", None, None);
    shell.last_active_ms = Some(NOW - 5 * MIN);
    let agent = tab("native", "t_a", "/w", "claude", Some("claude"), Some(("idle", 90, "")));
    let env = |terminals| Env {
        id: "native",
        label: "Native",
        stale: false,
        projects: Vec::new(),
        worktrees: Vec::new(),
        terminals,
    };
    let shells = env(vec![shell.clone()]);
    let shells = sessions(&[shells.lists()]);
    assert_eq!(shells[0].age(NOW + MIN).as_deref(), Some("6m"), "a shell has a time");
    assert!(!ages_move(&shells, NOW, NOW + MIN), "no list draws it");

    let both = env(vec![shell, agent]);
    let both = sessions(&[both.lists()]);
    assert!(!ages_move(&both, NOW, NOW + MIN), "the agent reads 1h before and after");
    assert!(ages_move(&both, NOW + 29 * MIN, NOW + 30 * MIN), "1h → 2h");
}

/// What the panel lists draw: a shell or a title is not in it, whatever a row shows and the order of the Attention strip
/// is.
#[test]
fn the_lists_are_drawn_again_only_for_what_they_draw() {
    let ub = ubuntu();
    let before = sessions(&[ub.lists()]);
    let same = |change: &dyn Fn(&mut Env)| {
        let mut env = ubuntu();
        change(&mut env);
        drawn_alike((&before, NOW), (&sessions(&[env.lists()]), NOW))
    };
    let status = |env: &mut Env, at: usize, change: &dyn Fn(&mut StatusView)| {
        change(env.terminals[at].status.as_mut().expect("a status"));
    };
    let plan = 2;
    assert!(same(&|_| {}));
    assert!(same(&|env| env.terminals[plan].title = "Another title".into()));
    assert!(same(&|env| env.terminals[plan].last_active_ms = Some(NOW)));
    assert!(same(&|env| env.terminals[3].title = "vim".into()), "a shell");
    assert!(same(&|env| drop(env.terminals.remove(3))), "a shell closed");
    assert!(
        same(&|env| status(env, plan, &|v| v.status.seq = 9)),
        "the same status told again"
    );
    assert!(
        same(&|env| status(env, plan, &|v| v.status.since_ms -= 1)),
        "no age moves"
    );

    assert!(!same(&|env| drop(env.terminals.remove(plan))), "an agent closed");
    assert!(!same(&|env| status(env, plan, &|v| v.state = Some(Shown::Working))));
    assert!(!same(&|env| status(env, plan, &|v| v.error = true)));
    assert!(!same(
        &|env| status(env, plan, &|v| v.status.msg = Some("Allow?".into()))
    ));
    assert!(!same(&|env| status(env, plan, &|v| v.status.since_ms -= MIN)), "an age");
    assert!(!same(&|env| env.terminals[plan].harness = Some("codex".into())));
    let tinted = |env: &mut Env| env.terminals[plan].style.color = Some("clay".into());
    assert!(same(&tinted), "its row has the agent's own logo");
    let mut env = ubuntu();
    env.terminals[plan].pinned = true;
    let pinned = sessions(&[env.lists()]);
    tinted(&mut env);
    let changed = sessions(&[env.lists()]);
    assert!(
        !drawn_alike((&pinned, NOW), (&changed, NOW)),
        "a pinned row has the user's"
    );
    assert!(!same(&|env| env.worktrees[1].name = "Mockups".into()), "a label");
    assert!(!same(&|env| env.stale = true));
    assert!(!same(&|env| env.label = "Ubuntu"));

    // Two blocked in the same minute: only the Attention strip, oldest first, tells them apart.
    let two = |first: u64, second: u64| {
        let mut env = ubuntu();
        let blocked = Some(("blocked", 2, ""));
        env.terminals = vec![
            tab(UB, "t_a", "/src/zookeepr", "a", Some("claude"), blocked),
            tab(UB, "t_b", "/src/zookeepr", "b", Some("claude"), blocked),
        ];
        for (t, later) in env.terminals.iter_mut().zip([first, second]) {
            t.status.as_mut().expect("a status").status.since_ms -= later;
        }
        sessions(&[env.lists()])
    };
    assert!(!drawn_alike((&two(1, 2), NOW), (&two(2, 1), NOW)));
}

/// AC-SSH-67: an agent of a server that says it waits since 1970 stands behind this computer's that waited before the app
/// started, keeps its place among its server's, and the user reads the time it gives.
#[test]
fn a_server_is_not_first_by_claiming_an_old_time() {
    const BUILD: &str = "ssh:build";
    let blocked = |env, id, ago| tab(env, id, "/src", "claude", Some("claude"), Some(("blocked", ago, "")));
    let server = [
        blocked(BUILD, "t_later", 180),
        blocked(BUILD, "t_forever", NOW / MIN),
        blocked(BUILD, "t_since", 5),
    ];
    let own = [blocked(UB, "t_before", 60), blocked(UB, "t_after", 7)];
    let lists = |id, known_ms, terminals| EnvLists {
        id,
        label: id,
        stale: false,
        known_ms,
        projects: &[],
        worktrees: &[],
        terminals,
    };
    let all = sessions(&[lists(BUILD, NOW - 10 * MIN, &server), lists(UB, 0, &own)]);
    let order: Vec<&str> = attention(&all).iter().map(|s| s.tab.as_str()).collect();
    assert_eq!(order, ["t_before", "t_forever", "t_later", "t_after", "t_since"]);
    assert_eq!(
        next_waiting(&all, None, None).map(|(s, _)| s.tab.as_str()),
        Some("t_before")
    );
    assert_eq!(all[0].age(NOW).as_deref(), Some("3h"));
}
