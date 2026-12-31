use zookeepr_proto::model::EnvPath;

use super::*;
use crate::vm::close::Resolution;

fn facts(branch: Option<&'static str>, tabs: usize) -> WorktreeFacts<'static> {
    WorktreeFacts {
        id: "w_1",
        name: "Login rework",
        branch,
        default_branch: Some("main"),
        tabs,
    }
}

fn request(force: bool, delete_branch: bool) -> RemoveWorktree {
    RemoveWorktree {
        id: "w_1".into(),
        name: "Login rework".into(),
        force,
        delete_branch,
        ..RemoveWorktree::default()
    }
}

fn hide(checked: bool) -> HideWorktree {
    HideWorktree {
        id: "w_1".into(),
        name: "Login rework".into(),
        checked,
        force: checked,
    }
}

fn tab(harness: Harness, status: Option<TabStatus>, child: Option<&'static str>) -> RunningTab<'static> {
    RunningTab {
        harness,
        status,
        foreground_child: child,
    }
}

#[test]
fn worktree_dialog_offers_remove_from_list_and_delete() {
    let d = worktree_dialog(&facts(Some("feat/login"), 2));
    assert_eq!(d.title, "Remove a worktree?");
    assert_eq!(
        d.body,
        "Remove from list hides Login rework and closes its 2 tabs; its folder and branch stay. Delete worktree \
         also deletes its folder."
    );
    assert_eq!(d.confirm, "Delete worktree");
    assert_eq!(d.action, Action::RemoveWorktree(request(false, false)));
    assert_eq!(
        d.alternate,
        Some(Box::new(Alternate {
            label: "Remove from list".into(),
            action: Action::HideWorktree(hide(false)),
        }))
    );
    assert_eq!(
        d.option.as_ref().map(|choice| choice.label.as_str()),
        Some("Also delete branch feat/login")
    );
    // The checkbox applies to Delete only.
    assert_eq!(
        d.action_for(Resolution::Confirmed, true),
        Some(Action::RemoveWorktree(request(false, true)))
    );
    assert_eq!(
        d.action_for(Resolution::Confirmed, false),
        Some(Action::RemoveWorktree(request(false, false)))
    );
    assert_eq!(
        d.action_for(Resolution::Alternate, true),
        Some(Action::HideWorktree(hide(false)))
    );
    assert_eq!(d.action_for(Resolution::Cancelled, true), None);
    let one = worktree_dialog(&facts(Some("feat/login"), 1));
    assert!(
        one.body
            .starts_with("Remove from list hides Login rework and closes its tab;")
    );
}

#[test]
fn worktree_dialog_without_a_deletable_branch_has_no_checkbox() {
    let detached = worktree_dialog(&facts(None, 0));
    assert_eq!(
        detached.body,
        "Remove from list hides Login rework; its folder and branch stay. Delete worktree also deletes its folder."
    );
    assert_eq!(detached.option, None);
    // The default branch is never deleted, so it is not offered.
    assert_eq!(worktree_dialog(&facts(Some("main"), 0)).option, None);
}

#[test]
fn the_discard_dialog_keeps_the_branch_choice() {
    let Refusal::Confirm(d) = on_remove_error(&request(false, true), ErrorCode::DirtyWorktree, "x") else {
        panic!("dirty asks again");
    };
    assert_eq!(
        d.action_for(Resolution::Confirmed, false),
        Some(Action::RemoveWorktree(request(true, true)))
    );
}

#[test]
fn hiding_asks_first_while_a_program_runs() {
    assert_eq!(hide_step(&hide(false), &[]), None);
    let idle = [
        tab(Harness::Shell, None, None),
        tab(Harness::Claude, Some(TabStatus::Idle), None),
    ];
    assert_eq!(
        hide_step(&hide(false), &idle),
        None,
        "an idle shell or agent stops silently"
    );
    let behind = [tab(Harness::Claude, Some(TabStatus::Idle), Some("npm"))];
    let asked = hide_step(&hide(false), &behind).expect("a job behind an idle agent");
    assert!(asked.body.starts_with("npm is still running in Login rework."));
    let running = [
        tab(Harness::Shell, None, Some("npm")),
        tab(Harness::Shell, None, Some("vim")),
    ];
    let d = hide_step(&hide(false), &running).expect("asks");
    assert_eq!(d.title, "Close a running program?");
    assert_eq!(
        d.body,
        "npm is still running in Login rework. Removing it from the list stops it."
    );
    assert_eq!(d.confirm, "Remove from list");
    assert_eq!(d.action, Action::HideWorktree(hide(true)));
    assert_eq!((d.alternate, d.option), (None, None));
    // Confirmed once: sent.
    assert_eq!(hide_step(&hide(true), &running), None);
}

/// AC-TABS-20, AC-PROJ-10 (consistency fix 2026-12-16): a working or blocked agent in the worktree asks like
/// closing its tab, the most urgent first (blocked or an unseen error, working, a program in front of a
/// shell); confirmed, the hide is forced and the delete passes `stop_busy`.
#[test]
fn removing_asks_first_for_working_and_blocked_agents() {
    let shell = tab(Harness::Shell, None, Some("npm"));
    let working = tab(Harness::Claude, Some(TabStatus::Working), None);
    let blocked = tab(Harness::Codex, Some(TabStatus::Blocked), None);
    let d = hide_step(&hide(false), &[shell, working]).expect("asks");
    assert_eq!(d.title, "Close a working agent?");
    assert_eq!(
        d.body,
        "Claude Code is still working in Login rework. Removing it from the list stops it."
    );
    assert_eq!(d.action, Action::HideWorktree(hide(true)));
    let d = delete_step(&request(false, true), &[shell, working, blocked]).expect("asks");
    assert_eq!(d.title, "Close an agent that waits for you?");
    assert_eq!(
        d.body,
        "Codex waits for you in Login rework. Deleting the worktree stops it."
    );
    assert_eq!(d.confirm, "Delete worktree");
    let confirmed = RemoveWorktree {
        checked: true,
        stop_busy: true,
        ..request(false, true)
    };
    assert_eq!(
        d.action_for(Resolution::Confirmed, false),
        Some(Action::RemoveWorktree(confirmed.clone()))
    );
    assert_eq!(delete_step(&confirmed, &[working]), None, "confirmed once: sent");
    // An unseen error is blocked, as the core's guard sees it.
    let error = tab(Harness::Codex, Some(TabStatus::Error), None);
    let d = delete_step(&request(false, false), &[shell, working, error]).expect("asks");
    assert_eq!(d.title, "Close an agent that waits for you?");
    let d = hide_step(&hide(false), &[error]).expect("asks");
    assert_eq!(d.action, Action::HideWorktree(hide(true)));
    let d = delete_step(&request(false, false), &[shell]).expect("a program in front asks too");
    assert_eq!(d.title, "Close a running program?");
    assert_eq!(
        delete_step(&request(false, false), &[tab(Harness::Claude, None, None)]),
        None
    );
    // The discard dialog after a dirty refusal keeps the agreement to stop the busy agents, which still run:
    // the core refused before stopping anything.
    let Refusal::Confirm(d) = on_remove_error(&confirmed, ErrorCode::DirtyWorktree, "x") else {
        panic!("asks to discard")
    };
    assert_eq!(
        d.action,
        Action::RemoveWorktree(RemoveWorktree {
            force: true,
            ..confirmed
        })
    );
}

#[test]
fn hide_refusals() {
    let main = on_hide_error("main", ErrorCode::IsMainWorktree, "x");
    assert_eq!(
        (main.kind, main.text.as_str()),
        (NoticeKind::Error, "main is the main checkout and stays.")
    );
    assert_eq!(
        on_hide_error("x", ErrorCode::WorktreeNotFound, "gone").text,
        "Could not remove x: gone."
    );
}

#[test]
fn project_dialog_copy() {
    let d = project_dialog("p_1", "zookeepr", 3);
    assert_eq!(d.title, "Remove a project?");
    assert_eq!(
        d.body,
        "zookeepr leaves the list and its 3 tabs close; nothing on disk changes."
    );
    assert_eq!(d.confirm, "Remove project");
    assert_eq!(
        d.action,
        Action::RemoveProject(RemoveProject {
            id: "p_1".into(),
            name: "zookeepr".into(),
            ..RemoveProject::default()
        })
    );
    // Then what runs there is asked about, once.
    let request = RemoveProject {
        id: "p_1".into(),
        name: "zookeepr".into(),
        ..RemoveProject::default()
    };
    assert_eq!(project_step(&request, &[tab(Harness::Shell, None, None)]), None);
    let asked = project_step(&request, &[tab(Harness::Shell, None, Some("btop"))]).expect("a program runs");
    assert_eq!(
        asked.body,
        "btop is still running in zookeepr. Removing the project stops it."
    );
    let Action::RemoveProject(confirmed) = asked.action else {
        panic!("removes")
    };
    assert!(confirmed.checked && confirmed.force);
    assert_eq!(
        project_step(&confirmed, &[tab(Harness::Shell, None, Some("btop"))]),
        None
    );
    assert_eq!(d.alternate, None);
    assert_eq!(
        project_dialog("p_1", "zookeepr", 1).body,
        "zookeepr leaves the list and its tab closes; nothing on disk changes."
    );
    assert_eq!(
        project_dialog("p_1", "zookeepr", 0).body,
        "zookeepr leaves the list; nothing on disk changes."
    );
}

#[test]
fn dirty_asks_to_force_once_other_refusals_explain() {
    let Refusal::Confirm(d) = on_remove_error(&request(false, true), ErrorCode::DirtyWorktree, "x") else {
        panic!("dirty asks again");
    };
    assert_eq!(d.title, "Discard uncommitted changes?");
    assert_eq!(
        d.body,
        "Login rework has uncommitted changes. Deleting it anyway discards them."
    );
    assert_eq!(d.confirm, "Discard and delete");
    assert_eq!(d.action, Action::RemoveWorktree(request(true, true)));
    assert_eq!(d.alternate, None);
    let notice = |code, message| match on_remove_error(&request(true, false), code, message) {
        Refusal::Notice(n) => {
            assert_eq!(n.kind, NoticeKind::Error);
            assert_eq!(n.reveal, None);
            n.text
        }
        Refusal::Confirm(d) => panic!("{d:?}"),
    };
    assert_eq!(
        notice(ErrorCode::DirtyWorktree, "it is dirty"),
        "Could not delete Login rework: it is dirty."
    );
    assert_eq!(
        notice(ErrorCode::IsMainWorktree, "x"),
        "Login rework is the main checkout and stays."
    );
    assert_eq!(
        notice(ErrorCode::LockedWorktree, "x"),
        "Login rework is locked and stays."
    );
    assert_eq!(
        notice(ErrorCode::Timeout, "the terminals did not exit"),
        "Could not delete Login rework: the terminals did not exit."
    );
}

fn removed() -> WorktreeRemoved {
    WorktreeRemoved {
        removed: true,
        terminals_closed: Vec::new(),
        branch: Some("feat/login".into()),
        branch_deleted: false,
        branch_kept_reason: None,
        warnings: Vec::new(),
        leftover_path: None,
    }
}

#[test]
fn a_clean_removal_reports_nothing() {
    assert_eq!(on_removed(&request(false, false), &removed()), None);
    let deleted = WorktreeRemoved {
        branch_deleted: true,
        ..removed()
    };
    assert_eq!(on_removed(&request(false, true), &deleted), None);
    // A detached worktree has no branch to keep.
    let detached = WorktreeRemoved {
        branch: None,
        ..removed()
    };
    assert_eq!(on_removed(&request(false, true), &detached), None);
}

#[test]
fn removal_reports_leftover_warnings_and_kept_branch() {
    let r = WorktreeRemoved {
        leftover_path: Some(EnvPath("/src/z.worktrees/login".into())),
        warnings: vec!["feat/login has 2 commits on no remote; the branch is kept".into()],
        branch_kept_reason: Some(BranchKept::NotMerged),
        ..removed()
    };
    let n = on_removed(&request(false, true), &r).expect("a notice");
    assert_eq!(n.kind, NoticeKind::Info);
    assert_eq!(
        n.text,
        "/src/z.worktrees/login was left behind. feat/login has 2 commits on no remote; the branch is kept. \
         feat/login is not merged and is kept."
    );
    assert_eq!(n.reveal.as_deref(), Some("/src/z.worktrees/login"));
    let default = WorktreeRemoved {
        branch_kept_reason: Some(BranchKept::DefaultBranch),
        ..removed()
    };
    let n = on_removed(&request(false, true), &default).expect("a notice");
    assert_eq!(n.text, "feat/login is the default branch and is kept.");
    assert_eq!(n.reveal, None);
    let warned = WorktreeRemoved {
        warnings: vec!["  done.".into()],
        ..removed()
    };
    assert_eq!(
        on_removed(&request(false, false), &warned).map(|n| n.text),
        Some("Done.".into())
    );
}

#[test]
fn progress_and_failure_notices() {
    assert_eq!(creating("login-fix").text, "Creating login-fix…");
    assert_eq!(creating("login-fix").kind, NoticeKind::Progress);
    assert_eq!(removing("Login rework").text, "Deleting Login rework…");
    assert_eq!(removing("x").kind, NoticeKind::Progress);
    let failed = create_failed("login-fix", "path exists");
    assert_eq!(failed.text, "Could not create login-fix: path exists.");
    assert_eq!(failed.kind, NoticeKind::Error);
    assert_eq!(remove_failed("zookeepr", "busy").kind, NoticeKind::Error);
    let spawn = spawn_failed(true, "harness_not_found");
    assert_eq!(spawn.text, "Could not start the agent: harness_not_found.");
    assert_eq!(spawn.kind, NoticeKind::Error);
    assert_eq!(
        spawn_failed(false, "no pty").text,
        "Could not open the terminal: no pty."
    );
}

#[test]
fn notice_actions() {
    assert!(removing("x").actions(HostOs::Linux).is_empty());
    assert_eq!(create_failed("x", "y").actions(HostOs::Linux), ["Dismiss"]);
    let leftover = Notice {
        reveal: Some("/x".into()),
        ..Notice::new(NoticeKind::Info, String::new())
    };
    assert_eq!(leftover.actions(HostOs::Windows), [REVEAL_WINDOWS, "Dismiss"]);
    assert_eq!(leftover.actions(HostOs::Linux), [REVEAL_LINUX, "Dismiss"]);
}

#[test]
fn copy_matches_the_spec() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table =
        toml::from_str(&std::fs::read_to_string(path).expect("read ui-spec.toml")).expect("parse ui-spec.toml");
    let copy = spec["copy"].as_table().expect("[copy]");
    for (key, ours) in [
        ("confirm_title_remove_worktree", TITLE_REMOVE_WORKTREE),
        ("confirm_action_hide_worktree", ACTION_HIDE_WORKTREE),
        ("confirm_action_delete_worktree", ACTION_DELETE_WORKTREE),
        ("confirm_option_delete_branch", OPTION_DELETE_BRANCH),
        ("confirm_title_discard", TITLE_DISCARD),
        ("confirm_action_discard", ACTION_DISCARD),
        ("confirm_title_remove_project", TITLE_REMOVE_PROJECT),
        ("confirm_action_remove_project", ACTION_REMOVE_PROJECT),
        ("notice_dismiss", DISMISS),
        ("reveal_windows", REVEAL_WINDOWS),
        ("reveal_linux", REVEAL_LINUX),
    ] {
        assert_eq!(copy[key].as_str(), Some(ours), "copy.{key}");
    }
    let text = |key: &str| copy[key].as_str().unwrap_or_default().to_owned();
    let d = worktree_dialog(&facts(Some("feat/login"), 2));
    let body = text("confirm_body_remove_worktree")
        .replace("{worktree}", "Login rework")
        .replace("{tabs}", " and closes its 2 tabs");
    assert_eq!(d.body, body);
    assert_eq!(creating("x").text, text("notice_creating").replace("{branch}", "x"));
    assert_eq!(removing("x").text, text("notice_deleting").replace("{worktree}", "x"));
}
