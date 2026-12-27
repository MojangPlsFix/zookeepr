//! Remove a worktree or a project, follow a worktree create, and open a folder in the file manager (M2.U3, D35;
//! PLAN §Create flow, §Remove flow; R13, R17).
//!
//! Decisions only; `ui/root/flows.rs` sends the requests and paints the notice:
//!
//! - `worktree.remove` and `project.remove` (palette, tree `Delete`) ask first with the [`Dialog`] structure of
//!   the close dialogs. A worktree offers two meanings (user 2026-12-15): `Remove from list` hides it in zookeepr
//!   (`worktree.hide`; folder, git worktree and branch stay, its tabs close), and `Delete worktree` runs
//!   `git worktree remove` with the branch kept unless `Also delete branch` is checked (`--delete-branch`, safe
//!   `-d`). A hidden worktree comes back when it is picked as an existing checkout.
//! - Either one stops the worktree's tabs, so it asks first like closing a tab (AC-TABS-20, AC-PROJ-10; consistency
//!   fix 2026-12-16): a blocked agent (an unseen error counts), else a working one, else a program in front of a
//!   shell, read from a fresh `terminal.list`. The confirm forces the request past the core's busy-agent guard,
//!   which the core checks, for a delete, only once git's guards pass: a refused delete stops nothing.
//! - The core guards the removal. `dirty_worktree` asks again to discard the changes (`--force`); the main checkout,
//!   a locked worktree and every other refusal leave the worktree and say why in the notice.
//! - While a create or remove runs, the notice shows its progress; the result replaces it: a directory git left
//!   behind (`leftover_path`, with the file manager action), unpushed commits and a branch `-d` kept.
//! - "Open in Explorer" / "Open folder": the label per [`HostOs`]; what runs is `reveal_plan.rs`'s.

use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::worktree::{BranchKept, WorktreeRemoved};

use crate::vm::close::{Action, Alternate, Choice, Dialog, TITLE_BLOCKED, TITLE_RUNNING, TITLE_WORKING};
use crate::vm::status::counts_blocked;
use crate::vm::tabs::{Harness, TabStatus};

// Copy (ui-spec `[copy]`, accepted by the user 2026-12-16; the R13/R17 structure of the close dialogs).

/// `copy.confirm_title_remove_worktree`.
pub const TITLE_REMOVE_WORKTREE: &str = "Remove a worktree?";
/// `copy.confirm_action_hide_worktree`.
pub const ACTION_HIDE_WORKTREE: &str = "Remove from list";
/// `copy.confirm_action_delete_worktree`.
pub const ACTION_DELETE_WORKTREE: &str = "Delete worktree";
/// `copy.confirm_option_delete_branch`.
pub const OPTION_DELETE_BRANCH: &str = "Also delete branch {branch}";
/// `copy.confirm_title_discard`.
pub const TITLE_DISCARD: &str = "Discard uncommitted changes?";
/// `copy.confirm_action_discard`.
pub const ACTION_DISCARD: &str = "Discard and delete";
/// `copy.confirm_title_remove_project`.
pub const TITLE_REMOVE_PROJECT: &str = "Remove a project?";
/// `copy.confirm_action_remove_project`.
pub const ACTION_REMOVE_PROJECT: &str = "Remove project";
/// `copy.notice_dismiss`.
pub const DISMISS: &str = "Dismiss";
/// `copy.reveal_windows` / `copy.reveal_linux`: the file manager action.
pub const REVEAL_WINDOWS: &str = "Open in Explorer";
pub const REVEAL_LINUX: &str = "Open folder";

/// `worktree.remove {id, force, stop_busy, delete_branch}`; `name` is the worktree's display name for the copy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoveWorktree {
    pub id: String,
    pub name: String,
    pub force: bool,
    pub delete_branch: bool,
    /// Once nothing in its tabs asks first ([`delete_step`]) or the user confirmed stopping it.
    pub checked: bool,
    /// The user agreed to stop a working or blocked agent in its tabs: past the core's busy guard.
    pub stop_busy: bool,
}

/// `worktree.hide {id, force}` ("Remove from list"); `checked` once nothing in its tabs asks first or the user
/// confirmed stopping it, `force` (past the core's busy-agent guard) once confirmed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HideWorktree {
    pub id: String,
    pub name: String,
    pub checked: bool,
    pub force: bool,
}

/// A running tab of the worktree being removed, as the close-tab dialog sees it.
#[derive(Clone, Copy, Debug)]
pub struct RunningTab<'a> {
    pub harness: Harness,
    /// The agent state (`None` for a plain shell).
    pub status: Option<TabStatus>,
    /// A program that ends with it ([`crate::vm::close::running_program`]).
    pub foreground_child: Option<&'a str>,
}

/// What the app knows about the worktree being removed.
#[derive(Clone, Copy, Debug)]
pub struct WorktreeFacts<'a> {
    pub id: &'a str,
    pub name: &'a str,
    /// The checked-out branch; `None` when detached or a folder.
    pub branch: Option<&'a str>,
    /// The project's default branch, which `--delete-branch` never deletes.
    pub default_branch: Option<&'a str>,
    /// The worktree's tabs, which the removal closes.
    pub tabs: usize,
}

fn tabs_phrase(tabs: usize, one: &str, many: &str) -> String {
    match tabs {
        0 => String::new(),
        1 => one.to_owned(),
        n => many.replace("{n}", &n.to_string()),
    }
}

/// The confirmation of `worktree.remove` (AC-MODAL-38): `Remove from list` hides it, `Delete worktree` deletes
/// its folder; the checkbox (offered for a branch other than the default) adds `--delete-branch` to the delete.
pub fn worktree_dialog(facts: &WorktreeFacts<'_>) -> Dialog {
    let tabs = tabs_phrase(facts.tabs, " and closes its tab", " and closes its {n} tabs");
    let name = facts.name;
    let option = facts
        .branch
        .filter(|b| Some(*b) != facts.default_branch)
        .map(|b| OPTION_DELETE_BRANCH.replace("{branch}", b));
    Dialog {
        title: TITLE_REMOVE_WORKTREE.to_owned(),
        body: format!(
            "Remove from list hides {name}{tabs}; its folder and branch stay. Delete worktree also deletes its folder."
        ),
        confirm: ACTION_DELETE_WORKTREE.to_owned(),
        action: Action::RemoveWorktree(RemoveWorktree {
            id: facts.id.to_owned(),
            name: name.to_owned(),
            ..RemoveWorktree::default()
        }),
        alternate: Some(Box::new(Alternate {
            label: ACTION_HIDE_WORKTREE.to_owned(),
            action: Action::HideWorktree(HideWorktree {
                id: facts.id.to_owned(),
                name: name.to_owned(),
                ..HideWorktree::default()
            }),
        })),
        decline: None,
        option: option.map(|label| Choice { label, body: None }),
    }
}

/// The confirmation before removing worktree `name` stops what runs in its `tabs`: the close-tab question for the
/// most urgent one (a blocked agent, a working agent, a program of a shell; AC-TABS-20), `stops` ending
/// its sentence, `confirm` and `action` on the red button; `None` when nothing asks.
fn stop_dialog(name: &str, tabs: &[RunningTab<'_>], stops: &str, confirm: &str, action: Action) -> Option<Dialog> {
    let ask = |t: &RunningTab<'_>| match t.status.filter(|_| t.harness != Harness::Shell) {
        // An unseen error is blocked too (D39), as the core's busy guard sees it.
        Some(s) if counts_blocked(s) => Some((
            0,
            TITLE_BLOCKED,
            format!("{} is waiting for input in {name}.", t.harness.name()),
        )),
        Some(TabStatus::Working) => Some((
            1,
            TITLE_WORKING,
            format!("{} is still working in {name}.", t.harness.name()),
        )),
        _ => t
            .foreground_child
            .map(|c| (2, TITLE_RUNNING, format!("{c} is still running in {name}."))),
    };
    let (_, title, sentence) = tabs.iter().filter_map(ask).min_by_key(|(rank, ..)| *rank)?;
    Some(Dialog {
        title: title.to_owned(),
        body: format!("{sentence} {stops}"),
        confirm: confirm.to_owned(),
        action,
        alternate: None,
        decline: None,
        option: None,
    })
}

/// Before `worktree.hide`: the confirmation to stop what runs in the worktree's running `tabs` (from a fresh
/// `terminal.list`); `None` sends it now.
pub fn hide_step(request: &HideWorktree, tabs: &[RunningTab<'_>]) -> Option<Dialog> {
    if request.checked {
        return None;
    }
    let action = Action::HideWorktree(HideWorktree {
        checked: true,
        force: true,
        ..request.clone()
    });
    stop_dialog(
        &request.name,
        tabs,
        "Removing it from the list stops it.",
        ACTION_HIDE_WORKTREE,
        action,
    )
}

/// Before `worktree.remove`: the confirmation to stop what runs in the worktree's running `tabs` (from a fresh
/// `terminal.list`); confirmed, the core stops its busy agents once git's guards pass. `None` sends it now.
pub fn delete_step(request: &RemoveWorktree, tabs: &[RunningTab<'_>]) -> Option<Dialog> {
    if request.checked {
        return None;
    }
    let action = Action::RemoveWorktree(RemoveWorktree {
        checked: true,
        stop_busy: true,
        ..request.clone()
    });
    stop_dialog(
        &request.name,
        tabs,
        "Deleting the worktree stops it.",
        ACTION_DELETE_WORKTREE,
        action,
    )
}

/// The core refused `worktree.hide` for `name`.
pub fn on_hide_error(name: &str, code: ErrorCode, message: &str) -> Notice {
    match code {
        ErrorCode::IsMainWorktree => Notice::new(NoticeKind::Error, format!("{name} is the main checkout and stays.")),
        _ => remove_failed(name, message),
    }
}

/// The confirmation of `project.remove`: the project leaves the list and its tabs close; nothing on disk changes.
pub fn project_dialog(id: &str, name: &str, tabs: usize) -> Dialog {
    let tabs = tabs_phrase(tabs, " and its tab closes", " and its {n} tabs close");
    Dialog {
        title: TITLE_REMOVE_PROJECT.to_owned(),
        body: format!("{name} leaves the list{tabs}; nothing on disk changes."),
        confirm: ACTION_REMOVE_PROJECT.to_owned(),
        action: Action::RemoveProject {
            id: id.to_owned(),
            name: name.to_owned(),
        },
        alternate: None,
        decline: None,
        option: None,
    }
}

/// How the notice reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    /// A create or remove runs.
    Progress,
    /// A success that asks nothing of the user: it goes by itself after `vm::setup::SUMMARY_MS`.
    Done,
    /// A result to read.
    Info,
    /// A refusal or failure (the error glyph).
    Error,
}

/// The one-line notice above the terminal (`term.notice`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub kind: NoticeKind,
    pub text: String,
    /// A directory to open in the file manager.
    pub reveal: Option<String>,
}

impl Notice {
    pub(crate) fn new(kind: NoticeKind, text: String) -> Self {
        Notice {
            kind,
            text,
            reveal: None,
        }
    }

    /// The bar's actions: the file manager when there is a folder, then dismiss (none while in progress).
    pub fn actions(&self, host: HostOs) -> Vec<&'static str> {
        let mut actions = Vec::new();
        if self.reveal.is_some() {
            actions.push(host.reveal_label());
        }
        if self.kind != NoticeKind::Progress {
            actions.push(DISMISS);
        }
        actions
    }
}

/// `copy.notice_creating`.
pub fn creating(branch: &str) -> Notice {
    Notice::new(NoticeKind::Progress, format!("Creating {branch}…"))
}

/// `copy.notice_deleting`.
pub fn removing(name: &str) -> Notice {
    Notice::new(NoticeKind::Progress, format!("Deleting {name}…"))
}

/// `copy.notice_create_failed`.
pub fn create_failed(branch: &str, message: &str) -> Notice {
    Notice::new(NoticeKind::Error, format!("Could not create {branch}: {message}"))
}

/// A new tab the core refused: an `agent.spawn` (a quick launch, or Start fresh, which then keeps the failed tab) or
/// a shell.
pub fn spawn_failed(agent: bool, message: &str) -> Notice {
    let what = if agent { "start the agent" } else { "open the terminal" };
    Notice::new(NoticeKind::Error, format!("Could not {what}: {message}"))
}

/// `copy.notice_remove_failed`: a project or worktree the core did not remove.
pub fn remove_failed(name: &str, message: &str) -> Notice {
    Notice::new(NoticeKind::Error, format!("Could not remove {name}: {message}"))
}

/// What a refused `worktree.remove` leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Ask again (dirty: discard the changes with `--force`).
    Confirm(Dialog),
    Notice(Notice),
}

/// The core refused `request` with `code` and `message` (D35 guards).
pub fn on_remove_error(request: &RemoveWorktree, code: ErrorCode, message: &str) -> Refusal {
    let name = &request.name;
    let notice = |text: String| Refusal::Notice(Notice::new(NoticeKind::Error, text));
    match code {
        ErrorCode::DirtyWorktree if !request.force => Refusal::Confirm(Dialog {
            title: TITLE_DISCARD.to_owned(),
            body: format!("{name} has uncommitted changes. Deleting it anyway discards them."),
            confirm: ACTION_DISCARD.to_owned(),
            action: Action::RemoveWorktree(RemoveWorktree {
                force: true,
                ..request.clone()
            }),
            alternate: None,
            decline: None,
            option: None,
        }),
        ErrorCode::IsMainWorktree => notice(format!("{name} is the main checkout and stays.")),
        ErrorCode::LockedWorktree => notice(format!("{name} is locked and stays.")),
        _ => Refusal::Notice(remove_failed(name, message)),
    }
}

/// Capitalised, ending in a full stop (the core's warnings are clauses).
pub(crate) fn sentence(text: &str) -> String {
    let mut chars = text.trim().chars();
    let mut out: String = chars.next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
    out.extend(chars);
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

/// What the result of `request` reports, if anything: the directory left behind, unpushed commits, a kept branch.
pub fn on_removed(request: &RemoveWorktree, removed: &WorktreeRemoved) -> Option<Notice> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(path) = &removed.leftover_path {
        parts.push(format!("{} was left behind.", path.as_str()));
    }
    parts.extend(removed.warnings.iter().map(|warning| {
        let named = removed.branch.as_deref().filter(|branch| warning.starts_with(branch));
        // A branch's name is written as it is, also at the start of a sentence.
        match named {
            Some(_) => format!("{}.", warning.trim_end_matches('.')),
            None => sentence(warning),
        }
    }));
    if let (true, false, Some(branch)) = (request.delete_branch, removed.branch_deleted, &removed.branch) {
        parts.push(match removed.branch_kept_reason {
            Some(BranchKept::DefaultBranch) => format!("{branch} is the default branch and is kept."),
            _ => format!("{branch} is not merged and is kept."),
        });
    }
    (!parts.is_empty()).then(|| Notice {
        kind: NoticeKind::Info,
        text: parts.join(" "),
        reveal: removed.leftover_path.as_ref().map(|p| p.as_str().to_owned()),
    })
}

/// The OS the app runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostOs {
    Windows,
    Linux,
}

impl HostOs {
    /// From `std::env::consts::OS`.
    pub fn from_os(os: &str) -> Self {
        if os == "windows" {
            HostOs::Windows
        } else {
            HostOs::Linux
        }
    }

    /// The file manager action's label.
    pub fn reveal_label(self) -> &'static str {
        match self {
            HostOs::Windows => REVEAL_WINDOWS,
            HostOs::Linux => REVEAL_LINUX,
        }
    }
}

#[cfg(test)]
mod tests {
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
        assert_eq!(d.title, "Close a blocked agent?");
        assert_eq!(
            d.body,
            "Codex is waiting for input in Login rework. Deleting the worktree stops it."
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
        assert_eq!(d.title, "Close a blocked agent?");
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
            "Could not remove x: gone"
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
            Action::RemoveProject {
                id: "p_1".into(),
                name: "zookeepr".into()
            }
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
            "Could not remove Login rework: it is dirty"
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
            "Could not remove Login rework: the terminals did not exit"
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
        assert_eq!(failed.text, "Could not create login-fix: path exists");
        assert_eq!(failed.kind, NoticeKind::Error);
        assert_eq!(remove_failed("zookeepr", "busy").kind, NoticeKind::Error);
        let spawn = spawn_failed(true, "harness_not_found");
        assert_eq!(spawn.text, "Could not start the agent: harness_not_found");
        assert_eq!(spawn.kind, NoticeKind::Error);
        assert_eq!(spawn.text, "Could not start the agent: harness_not_found");
        assert_eq!(
            spawn_failed(false, "no pty").text,
            "Could not open the terminal: no pty"
        );
    }

    #[test]
    fn notice_actions() {
        assert!(removing("x").actions(HostOs::Linux).is_empty());
        assert_eq!(create_failed("x", "y").actions(HostOs::Linux), ["Dismiss"]);
        let leftover = Notice {
            kind: NoticeKind::Info,
            text: String::new(),
            reveal: Some("/x".into()),
        };
        assert_eq!(leftover.actions(HostOs::Windows), ["Open in Explorer", "Dismiss"]);
        assert_eq!(leftover.actions(HostOs::Linux), ["Open folder", "Dismiss"]);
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
}
