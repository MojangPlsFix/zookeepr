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
//! - "Show folder in Explorer" / "Show folder in file manager": the label per [`HostOs`]; what runs is `reveal_plan.rs`'s.

use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::worktree::{BranchKept, WorktreeRemoved};

use crate::vm::close::{Action, Alternate, Choice, Dialog, TITLE_BLOCKED, TITLE_RUNNING, TITLE_WORKING};
use crate::vm::notice::{Notice, NoticeKind};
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
pub const REVEAL_WINDOWS: &str = "Show folder in Explorer";
pub const REVEAL_LINUX: &str = "Show folder in file manager";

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

/// `project.remove {id, force}`; `checked` once nothing in its tabs asks first or the user confirmed stopping it, `force`
/// (past the core's busy-agent guard) once confirmed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoveProject {
    pub id: String,
    pub name: String,
    pub checked: bool,
    pub force: bool,
}

/// A running tab of the worktree or project being removed, as the close-tab dialog sees it.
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
            format!("{} waits for you in {name}.", t.harness.name()),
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

/// Before `project.remove`: the confirmation to stop what runs in the running `tabs` of its worktrees (from a fresh
/// `terminal.list`); `None` sends it now.
pub fn project_step(request: &RemoveProject, tabs: &[RunningTab<'_>]) -> Option<Dialog> {
    if request.checked {
        return None;
    }
    let action = Action::RemoveProject(RemoveProject {
        checked: true,
        force: true,
        ..request.clone()
    });
    stop_dialog(
        &request.name,
        tabs,
        "Removing the project stops it.",
        ACTION_REMOVE_PROJECT,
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
        action: Action::RemoveProject(RemoveProject {
            id: id.to_owned(),
            name: name.to_owned(),
            ..RemoveProject::default()
        }),
        alternate: None,
        decline: None,
        option: None,
    }
}

/// `copy.notice_creating`.
pub fn creating(branch: &str) -> Notice {
    Notice::new(NoticeKind::Progress, format!("Creating {branch}…"))
}

/// A worktree was made, or listed again, while the user was elsewhere.
pub fn ready(name: &str) -> Notice {
    Notice::new(NoticeKind::Done, format!("{name} is ready"))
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

/// `copy.notice_delete_failed`: a worktree whose folder the core did not delete.
pub fn delete_failed(name: &str, message: &str) -> Notice {
    Notice::new(NoticeKind::Error, format!("Could not delete {name}: {message}"))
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
        _ => Refusal::Notice(delete_failed(name, message)),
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
        reveal: removed.leftover_path.as_ref().map(|p| p.as_str().to_owned()),
        ..Notice::new(NoticeKind::Info, parts.join(" "))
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
#[path = "remove_tests.rs"]
mod tests;
