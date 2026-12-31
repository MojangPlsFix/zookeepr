use super::*;
use crate::vm::rail::{EnvIcon, Tooltip};

fn facts<'a>(harness: Harness, status: Option<TabStatus>, child: Option<&'a str>) -> TabFacts<'a> {
    TabFacts {
        id: "t_1",
        harness,
        status,
        running: true,
        foreground_child: child,
        worktree: "Login rework",
    }
}

fn confirm(decision: TabClose) -> Dialog {
    match decision {
        TabClose::Confirm(d) => d,
        other => panic!("expected a confirmation, got {other:?}"),
    }
}

/// The question before a shell with a program closes.
fn ask_nvim() -> Dialog {
    confirm(tab_close(&facts(Harness::Shell, None, Some("nvim"))))
}

/// Sent without asking, and so without force.
fn close_now() -> TabClose {
    TabClose::Now(Action::CloseTab {
        id: "t_1".into(),
        force: false,
    })
}

/// An ended program has nothing the core's busy guard should keep.
fn close_ended() -> TabClose {
    TabClose::Now(Action::CloseTab {
        id: "t_1".into(),
        force: true,
    })
}

#[test]
fn idle_shell_closes_at_once_and_shell_child_asks() {
    assert_eq!(tab_close(&facts(Harness::Shell, None, None)), close_now());
    let d = confirm(tab_close(&facts(Harness::Shell, None, Some("nvim"))));
    assert_eq!(d.title, "Close a running program?");
    assert_eq!(
        d.body,
        "nvim is still running in Login rework. Closing the tab stops it."
    );
    assert_eq!(d.confirm, "Close tab");
    assert_eq!(
        d.action,
        Action::CloseTab {
            id: "t_1".into(),
            force: true
        }
    );
}

#[test]
fn working_and_blocked_agents_ask_with_the_mockup_copy() {
    let d = confirm(tab_close(&facts(Harness::Codex, Some(TabStatus::Working), None)));
    assert_eq!(d.title, "Close a working agent?");
    assert_eq!(
        d.body,
        "Codex is still working in Login rework. Closing the tab stops it."
    );
    assert_eq!(d.confirm, "Close tab");
    let d = confirm(tab_close(&facts(Harness::Claude, Some(TabStatus::Blocked), None)));
    assert_eq!(d.title, "Close an agent that waits for you?");
    assert_eq!(
        d.body,
        "Claude Code waits for you in Login rework. Closing the tab stops it."
    );
    for status in [
        None,
        Some(TabStatus::Idle),
        Some(TabStatus::Done),
        Some(TabStatus::Error),
        Some(TabStatus::Resuming),
    ] {
        assert_eq!(tab_close(&facts(Harness::Omp, status, None)), close_now(), "{status:?}");
    }
}

#[test]
fn an_exited_tab_never_asks() {
    let mut shell = facts(Harness::Shell, None, Some("nvim"));
    shell.running = false;
    assert_eq!(tab_close(&shell), close_ended());
    let mut agent = facts(Harness::Codex, Some(TabStatus::Working), None);
    agent.running = false;
    assert_eq!(tab_close(&agent), close_ended());
}

#[test]
fn a_refused_close_asks_and_its_confirm_forces() {
    let forced = Action::CloseTab {
        id: "t_1".into(),
        force: true,
    };
    for status in [None, Some(TabStatus::Idle), Some(TabStatus::Working)] {
        let d = close_refused(&facts(Harness::Omp, status, None));
        assert_eq!((d.title.as_str(), &d.action), (TITLE_WORKING, &forced), "{status:?}");
    }
    for status in [TabStatus::Blocked, TabStatus::Error] {
        let d = close_refused(&facts(Harness::Claude, Some(status), None));
        assert_eq!((d.title.as_str(), &d.action), (TITLE_BLOCKED, &forced), "{status:?}");
    }
}

/// AC-RESUME-47
#[test]
fn a_refused_restart_says_why_it_asks() {
    let asked = |status| {
        restart_refused(
            &facts(Harness::Claude, status, None),
            "npm runs in the background of its shell",
        )
    };
    let restart = Action::RestartAgent { id: "t_1".into() };
    for (status, title, says) in [
        (
            Some(TabStatus::Working),
            "Restart a working agent?",
            "is still working in",
        ),
        (
            Some(TabStatus::Blocked),
            "Restart an agent that waits for you?",
            "waits for you in",
        ),
        (
            Some(TabStatus::Error),
            "Restart an agent that waits for you?",
            "waits for you in",
        ),
        (
            Some(TabStatus::Idle),
            "Restart the agent?",
            "npm runs in the background of its shell. ",
        ),
    ] {
        let d = asked(status);
        assert_eq!((d.title.as_str(), &d.action), (title, &restart), "{status:?}");
        assert!(
            d.body.contains(says) && d.body.ends_with("comes back in the same conversation."),
            "{}",
            d.body
        );
    }
}

#[test]
fn dialog_focus_and_keys() {
    let mut s = DialogState::default();
    assert_eq!(s.focus(), Button::Cancel);
    // Enter on the default keeps the tab (AC-MODAL-28).
    assert_eq!(s.clone().handle(DialogKey::Enter), Some(Resolution::Cancelled));
    assert_eq!(s.handle(DialogKey::Escape), Some(Resolution::Cancelled));
    // Tab moves to the action, Enter confirms.
    assert_eq!(s.handle(DialogKey::Next), None);
    assert_eq!(s.focus(), Button::Confirm);
    assert_eq!(s.clone().handle(DialogKey::Enter), Some(Resolution::Confirmed));
    assert_eq!(s.handle(DialogKey::Escape), Some(Resolution::Cancelled));
    // Tab and Shift+Tab wrap; the arrows stop at the ends.
    s.handle(DialogKey::Next);
    assert_eq!(s.focus(), Button::Cancel);
    s.handle(DialogKey::Prev);
    assert_eq!(s.focus(), Button::Confirm);
    s.handle(DialogKey::Prev);
    assert_eq!(s.focus(), Button::Cancel);
    s.handle(DialogKey::Left);
    assert_eq!(s.focus(), Button::Cancel);
    s.handle(DialogKey::Right);
    assert_eq!(s.focus(), Button::Confirm);
    s.handle(DialogKey::Right);
    assert_eq!(s.focus(), Button::Confirm);
    s.handle(DialogKey::Left);
    assert_eq!(s.focus(), Button::Cancel);
    // Clicks.
    assert_eq!(s.activate(Button::Confirm), Resolution::Confirmed);
    assert_eq!(s.focus(), Button::Confirm);
    assert_eq!(s.activate(Button::Cancel), Resolution::Cancelled);
    assert_eq!(s.focus(), Button::Cancel);
    // Without an alternate action the state has two buttons.
    assert_eq!(DialogState::of(&ask_nvim()), DialogState::default());
}

#[test]
fn three_button_dialog_walks_cancel_alternate_confirm() {
    let mut dialog = ask_nvim();
    dialog.alternate = Some(Box::new(Alternate {
        label: "Other".into(),
        action: Action::Quit,
    }));
    let mut s = DialogState::of(&dialog);
    assert_eq!(s.focus(), Button::Cancel);
    let walk = |s: &mut DialogState, key| {
        assert_eq!(s.handle(key), None);
        s.focus()
    };
    assert_eq!(walk(&mut s, DialogKey::Next), Button::Alternate);
    assert_eq!(walk(&mut s, DialogKey::Next), Button::Confirm);
    assert_eq!(walk(&mut s, DialogKey::Next), Button::Cancel);
    assert_eq!(walk(&mut s, DialogKey::Prev), Button::Confirm);
    assert_eq!(walk(&mut s, DialogKey::Prev), Button::Alternate);
    assert_eq!(walk(&mut s, DialogKey::Left), Button::Cancel);
    assert_eq!(walk(&mut s, DialogKey::Left), Button::Cancel);
    assert_eq!(walk(&mut s, DialogKey::Right), Button::Alternate);
    assert_eq!(s.clone().handle(DialogKey::Enter), Some(Resolution::Alternate));
    assert_eq!(walk(&mut s, DialogKey::Right), Button::Confirm);
    assert_eq!(walk(&mut s, DialogKey::Right), Button::Confirm);
    assert_eq!(s.activate(Button::Alternate), Resolution::Alternate);
    assert_eq!(s.focus(), Button::Alternate);
}

#[test]
fn checkbox_follows_the_buttons_and_toggles() {
    let mut dialog = ask_nvim();
    dialog.option = Some(Choice {
        label: "Also".into(),
        body: None,
    });
    let mut s = DialogState::of(&dialog);
    assert!(!s.checked());
    let walk = |s: &mut DialogState, key| {
        assert_eq!(s.handle(key), None);
        s.focus()
    };
    assert_eq!(walk(&mut s, DialogKey::Next), Button::Confirm);
    assert_eq!(walk(&mut s, DialogKey::Next), Button::Option);
    // The arrows stay on the checkbox; Space and Enter toggle it.
    assert_eq!(walk(&mut s, DialogKey::Left), Button::Option);
    assert_eq!(walk(&mut s, DialogKey::Right), Button::Option);
    assert_eq!(walk(&mut s, DialogKey::Space), Button::Option);
    assert!(s.checked());
    assert_eq!(walk(&mut s, DialogKey::Enter), Button::Option);
    assert!(!s.checked());
    assert_eq!(walk(&mut s, DialogKey::Next), Button::Cancel);
    assert_eq!(walk(&mut s, DialogKey::Prev), Button::Option);
    assert_eq!(s.handle(DialogKey::Escape), Some(Resolution::Cancelled));
    // Space on a button activates it.
    assert_eq!(walk(&mut s, DialogKey::Prev), Button::Confirm);
    assert_eq!(s.handle(DialogKey::Space), Some(Resolution::Confirmed));
    s.toggle();
    assert_eq!((s.focus(), s.checked()), (Button::Option, true));
    assert_eq!(s.activate(Button::Option), Resolution::Cancelled);
    // With an alternate: Cancel, alternate, action, checkbox.
    dialog.alternate = Some(Box::new(Alternate {
        label: "Other".into(),
        action: Action::Quit,
    }));
    let mut s = DialogState::of(&dialog);
    assert_eq!(walk(&mut s, DialogKey::Prev), Button::Option);
    assert_eq!(walk(&mut s, DialogKey::Prev), Button::Confirm);
    assert_eq!(walk(&mut s, DialogKey::Prev), Button::Alternate);
    // Other dialogs' actions ignore the checkbox.
    assert_eq!(dialog.action_for(Resolution::Confirmed, true), Some(dialog.action));
}

#[test]
fn dialog_key_from_chord_is_exact() {
    let c = |t: &str| Chord::parse(t).unwrap_or_else(|| panic!("chord {t}"));
    assert_eq!(DialogKey::from_chord(c("Enter")), Some(DialogKey::Enter));
    assert_eq!(DialogKey::from_chord(c("Escape")), Some(DialogKey::Escape));
    assert_eq!(DialogKey::from_chord(c("Tab")), Some(DialogKey::Next));
    assert_eq!(DialogKey::from_chord(c("Shift+Tab")), Some(DialogKey::Prev));
    assert_eq!(DialogKey::from_chord(c("Left")), Some(DialogKey::Left));
    assert_eq!(DialogKey::from_chord(c("Right")), Some(DialogKey::Right));
    assert_eq!(DialogKey::from_chord(c("Space")), Some(DialogKey::Space));
    assert_eq!(DialogKey::from_chord(c("Ctrl+Space")), None);
    for other in [
        "Ctrl+Enter",
        "Shift+Enter",
        "Alt+Escape",
        "Ctrl+Tab",
        "Ctrl+Shift+Tab",
        "Alt+Shift+Tab",
        "Ctrl+Shift+W",
        "Ctrl+Left",
        "Shift+Right",
        "Up",
        "Down",
        "A",
    ] {
        assert_eq!(DialogKey::from_chord(c(other)), None, "{other}");
    }
}

#[test]
fn exit_zero_closes_other_exits_stay() {
    assert_eq!(on_exit(Some(0)), ExitOutcome::CloseTab);
    for (code, text) in [
        (Some(1), "Exited with code 1."),
        (Some(-1), "Exited with code -1."),
        (None, "Exited."),
    ] {
        assert_eq!(
            on_exit(code),
            ExitOutcome::Keep(ExitedBanner {
                text: text.into(),
                actions: ["Restart", "Close tab"],
            })
        );
    }
}

#[test]
fn window_close_destroys_and_keeps_the_tray_client() {
    let with_tray = on_window_close(TrayHost::Present);
    assert!(with_tray.destroy_window && with_tray.release_gpu);
    assert!(with_tray.keep_events && !with_tray.exit_app && !with_tray.stop_cores);
    let without = on_window_close(TrayHost::Absent);
    assert!(without.destroy_window && without.release_gpu);
    assert!(!without.keep_events && without.exit_app && !without.stop_cores);
}

#[test]
fn tray_items() {
    assert_eq!(on_tray(TrayCommand::Open), TrayStep::ShowWindow);
    assert_eq!(on_tray(TrayCommand::Quit), TrayStep::Quit);
}

fn env(id: &str, state: EnvState) -> EnvButton {
    EnvButton {
        look: Default::default(),
        id: id.into(),
        name: id.into(),
        icon: EnvIcon::Linux,
        state,
        selected: false,
        blocked: 0,
        done: 0,
        tooltip: Tooltip {
            title: id.into(),
            note: None,
        },
    }
}

#[test]
fn quit_stop_targets_connected_cores_and_waits_for_every_answer() {
    let envs = [
        env("wsl:Ubuntu", EnvState::Connected),
        env("wsl:Arch", EnvState::Stopped),
        env("native", EnvState::Connected),
        env("wsl:Debian", EnvState::Starting),
        // What runs on a server goes on (AC-SSH-56).
        env("ssh:build", EnvState::Connected),
    ];
    let mut sent = Vec::new();
    let mut q = QuitStop::start(&envs, |env| {
        sent.push(env.to_owned());
        true
    });
    assert_eq!(sent, ["wsl:Ubuntu", "native"]);
    assert_eq!(q.progress(), QuitProgress::Waiting);
    // Answers for other environments change nothing.
    assert_eq!(q.record("wsl:Arch", StopResult::Stopped), QuitProgress::Waiting);
    assert_eq!(q.waiting().collect::<Vec<_>>(), ["native", "wsl:Ubuntu"]);
    assert_eq!(q.record("native", StopResult::Stopped), QuitProgress::Waiting);
    assert_eq!(q.record("wsl:Ubuntu", StopResult::Unreachable), QuitProgress::Exit);
}

#[test]
fn quit_stop_reports_failures_only_after_everyone_answered() {
    let envs = [
        env("native", EnvState::Connected),
        env("wsl:Ubuntu", EnvState::Connected),
    ];
    let mut q = QuitStop::start(&envs, |_| true);
    assert_eq!(
        q.record("native", StopResult::Failed("busy".into())),
        QuitProgress::Waiting
    );
    assert_eq!(
        q.record("wsl:Ubuntu", StopResult::Stopped),
        QuitProgress::Failed(vec![("native".into(), StopResult::Failed("busy".into()))])
    );
    // No connected core: nothing to wait for.
    assert_eq!(
        QuitStop::start(&[env("wsl:Arch", EnvState::Stopped)], |_| false).progress(),
        QuitProgress::Exit
    );
    assert_eq!(QuitStop::start(&[], |_| true).progress(), QuitProgress::Exit);
}

/// A core without an answer may not have stopped, and the user is asked about it once.
#[test]
fn quit_stop_asks_once_about_a_silent_core() {
    let envs = [
        env("native", EnvState::Connected),
        env("wsl:Ubuntu", EnvState::Connected),
    ];
    let mut q = QuitStop::start(&envs, |_| true);
    q.record("native", StopResult::Stopped);
    assert_eq!(
        q.record("wsl:Ubuntu", StopResult::Unconfirmed),
        QuitProgress::Failed(vec![("wsl:Ubuntu".into(), StopResult::Unconfirmed)])
    );
    assert!(!q.ask(), "not asked before");
    assert!(q.ask());
    // It answers after all.
    assert_eq!(q.record("wsl:Ubuntu", StopResult::Stopped), QuitProgress::Exit);
}

/// A `core.stop` that could not be sent has no answer to wait for: that environment did not stop.
#[test]
fn quit_stop_never_waits_for_a_request_that_was_not_sent() {
    let envs = [
        env("native", EnvState::Connected),
        env("wsl:Ubuntu", EnvState::Connected),
    ];
    let unsent = |env: &str| (env.to_owned(), StopResult::Failed(NOT_SENT.to_owned()));
    let mut q = QuitStop::start(&envs, |env| env == "native");
    assert_eq!(q.progress(), QuitProgress::Waiting, "native was asked");
    assert_eq!(
        q.record("native", StopResult::Stopped),
        QuitProgress::Failed(vec![unsent("wsl:Ubuntu")])
    );
    assert_eq!(
        QuitStop::start(&envs, |_| false).progress(),
        QuitProgress::Failed(vec![unsent("native"), unsent("wsl:Ubuntu")])
    );
}

/// The dialog copy is the spec's `[copy]` (accepted by the user on 2026-12-14).
#[test]
fn copy_matches_the_spec() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table =
        toml::from_str(&std::fs::read_to_string(path).expect("read ui-spec.toml")).expect("parse ui-spec.toml");
    let copy = spec["copy"].as_table().expect("[copy]");
    for (key, ours) in [
        ("confirm_title_working", TITLE_WORKING),
        ("confirm_action_close_tab", ACTION_CLOSE_TAB),
        ("confirm_title_running", TITLE_RUNNING),
        ("confirm_title_blocked", TITLE_BLOCKED),
    ] {
        assert_eq!(copy[key].as_str(), Some(ours), "copy.{key}");
    }
}

#[test]
fn a_dialog_is_moot_once_its_subject_is_gone() {
    let tab = confirm(tab_close(&facts(Harness::Shell, None, Some("nvim"))));
    assert_eq!(tab.subject(), Subject::Tab("t_1"));
    let project = crate::vm::remove::project_dialog("p_1", "zookeepr", 0);
    assert_eq!(project.subject(), Subject::Project("p_1"));
    let remove = crate::vm::remove::RemoveWorktree {
        id: "w_1".into(),
        name: "fix-pty".into(),
        ..Default::default()
    };
    let hide = crate::vm::remove::HideWorktree {
        id: "w_2".into(),
        name: "fix-pty".into(),
        ..Default::default()
    };
    let with = |action| Dialog { action, ..tab.clone() };
    assert_eq!(with(Action::RemoveWorktree(remove)).subject(), Subject::Worktree("w_1"));
    assert_eq!(with(Action::HideWorktree(hide)).subject(), Subject::Worktree("w_2"));
    for action in [Action::Quit, Action::Leave, Action::StayOpen] {
        assert_eq!(with(action).subject(), Subject::App);
    }

    // Each subject is looked up in its own list only.
    let listed = |ids: &'static [&'static str]| move |id: &str| ids.contains(&id);
    let lists = |s: Subject<'_>, tabs, worktrees, projects| s.gone(listed(tabs), listed(worktrees), listed(projects));
    assert!(!lists(Subject::Tab("t_1"), &["t_1"], &[], &[]));
    assert!(lists(Subject::Tab("t_1"), &["t_2"], &["t_1"], &["t_1"]));
    assert!(!lists(Subject::Worktree("w_1"), &[], &["w_1"], &[]));
    assert!(lists(Subject::Worktree("w_1"), &["w_1"], &[], &["w_1"]));
    assert!(!lists(Subject::Project("p_1"), &[], &[], &["p_1"]));
    assert!(lists(Subject::Project("p_1"), &["p_1"], &["p_1"], &[]));
    assert!(!lists(Subject::App, &[], &[], &[]));
}

/// AC-TABS-13: a job behind an idle agent in a shell is asked about; an agent at work comes first.
#[test]
fn a_job_behind_an_agent_asks() {
    let behind = |status| confirm(tab_close(&facts(Harness::Claude, status, Some("npm")))).title;
    assert_eq!(behind(Some(TabStatus::Idle)), "Close a running program?");
    assert_eq!(behind(None), "Close a running program?");
    assert_eq!(behind(Some(TabStatus::Working)), "Close a working agent?");
    assert_eq!(behind(Some(TabStatus::Blocked)), "Close an agent that waits for you?");
    // A program in a shell that reports a status is one all the same.
    let shell = tab_close(&facts(Harness::Shell, Some(TabStatus::Working), Some("npm")));
    assert_eq!(confirm(shell).title, "Close a running program?");
}

/// AC-TABS-13: what closing a shell ends is the program in front, else a job in its background.
#[test]
fn a_shell_runs_what_is_in_front_or_in_its_background() {
    let shell = |more: serde_json::Value| -> zookeepr_proto::msg::TerminalInfo {
        let mut tab = serde_json::json!({"id": "t_00000001", "title": "zsh", "env": "native", "cwd": "/w",
            "kind": "shell", "running": true, "persistence": "durable"});
        let fields = more.as_object().expect("fields").clone();
        tab.as_object_mut().expect("a tab").extend(fields);
        serde_json::from_value(tab).expect("a terminal")
    };
    let jobs = shell(serde_json::json!({"jobs": ["npm run dev", "sleep"]}));
    let both = shell(serde_json::json!({"foreground": "nvim", "jobs": ["npm run dev"]}));
    assert_eq!(running_program(&both, Harness::Shell), Some("nvim"));
    assert_eq!(running_program(&jobs, Harness::Shell), Some("npm run dev"));
    // In front of an agent's tab is the agent, or what is its own business.
    let front = shell(serde_json::json!({"foreground": "node"}));
    assert_eq!(running_program(&front, Harness::Pi), None);
    assert_eq!(running_program(&both, Harness::Claude), Some("npm run dev"));
    // What runs in tmux outlives the tab.
    for client in ["tmux: client", "screen"] {
        let tab = shell(serde_json::json!({"foreground": client, "jobs": ["sleep"]}));
        assert_eq!(running_program(&tab, Harness::Shell), Some("sleep"), "{client}");
    }
    // What the tab was opened for, as long as it runs.
    let own = |running: bool| shell(serde_json::json!({"kind": "command", "program": "btop", "running": running}));
    assert_eq!(running_program(&own(true), Harness::Shell), Some("btop"));
    assert_eq!(running_program(&own(false), Harness::Shell), None);
    assert_eq!(running_program(&own(true), Harness::Claude), None);
    let nameless = shell(serde_json::json!({"foreground": ""}));
    assert_eq!(running_program(&nameless, Harness::Shell), None);
}
