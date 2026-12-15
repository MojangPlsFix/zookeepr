//! Remove a worktree or a project, follow a worktree create, and open a folder in the file manager (M2.U3, D35;
//! PLAN §Create flow, §Remove flow; R13, R17).
//!
//! Decisions only; `ui/root/flows.rs` sends the requests and paints the notice:
//!
//! - `worktree.remove` and `project.remove` (palette, tree `Delete`) ask first with the [`Dialog`] structure of
//!   the close dialogs. A worktree with a branch offers `Remove and delete branch` (`--delete-branch`, safe `-d`)
//!   beside `Remove worktree`; the default keeps the branch.
//! - The core guards the removal. `dirty_worktree` asks again to discard the changes (`--force`); the main checkout,
//!   a locked worktree and every other refusal leave the worktree and say why in the notice.
//! - While a create or remove runs, the notice shows its progress; the result replaces it: a directory git left
//!   behind (`leftover_path`, with the file manager action), unpushed commits and a branch `-d` kept.
//! - "Open in Explorer" / "Open folder": the label per [`HostOs`]; what runs is `reveal_plan.rs`'s.

use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::worktree::{BranchKept, WorktreeRemoved};

use crate::vm::close::{Action, Alternate, Dialog};

// Copy (PROPOSED in ui-spec `[copy]`, the R13/R17 structure of the close dialogs).

/// `copy.confirm_title_remove_worktree`.
pub const TITLE_REMOVE_WORKTREE: &str = "Remove a worktree?";
/// `copy.confirm_action_remove_worktree`.
pub const ACTION_REMOVE_WORKTREE: &str = "Remove worktree";
/// `copy.confirm_action_remove_delete_branch`.
pub const ACTION_REMOVE_DELETE_BRANCH: &str = "Remove and delete branch";
/// `copy.confirm_title_discard`.
pub const TITLE_DISCARD: &str = "Discard uncommitted changes?";
/// `copy.confirm_action_discard`.
pub const ACTION_DISCARD: &str = "Discard and remove";
/// `copy.confirm_title_remove_project`.
pub const TITLE_REMOVE_PROJECT: &str = "Remove a project?";
/// `copy.confirm_action_remove_project`.
pub const ACTION_REMOVE_PROJECT: &str = "Remove project";
/// `copy.notice_dismiss`.
pub const DISMISS: &str = "Dismiss";
/// `copy.reveal_windows` / `copy.reveal_linux`: the file manager action.
pub const REVEAL_WINDOWS: &str = "Open in Explorer";
pub const REVEAL_LINUX: &str = "Open folder";

/// `worktree.remove {id, force, delete_branch}`; `name` is the worktree's display name for the copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoveWorktree {
    pub id: String,
    pub name: String,
    pub force: bool,
    pub delete_branch: bool,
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

/// The confirmation of `worktree.remove` (AC-MODAL-38): `Remove worktree` keeps the branch, `Remove and delete
/// branch` (offered for a branch other than the default) deletes it if merged.
pub fn worktree_dialog(facts: &WorktreeFacts<'_>) -> Dialog {
    let request = |delete_branch| {
        Action::RemoveWorktree(RemoveWorktree {
            id: facts.id.to_owned(),
            name: facts.name.to_owned(),
            force: false,
            delete_branch,
        })
    };
    let tabs = tabs_phrase(facts.tabs, " and closes its tab", " and closes its {n} tabs");
    let body = match facts.branch {
        Some(branch) => format!(
            "Removing {} deletes its folder{tabs}; the branch {branch} is kept.",
            facts.name
        ),
        None => format!("Removing {} deletes its folder{tabs}.", facts.name),
    };
    let alternate = facts.branch.filter(|b| Some(*b) != facts.default_branch).map(|_| {
        Box::new(Alternate {
            label: ACTION_REMOVE_DELETE_BRANCH.to_owned(),
            action: request(true),
        })
    });
    Dialog {
        title: TITLE_REMOVE_WORKTREE.to_owned(),
        body,
        confirm: ACTION_REMOVE_WORKTREE.to_owned(),
        action: request(false),
        alternate,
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
    }
}

/// How the notice reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    /// A create or remove runs.
    Progress,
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
    fn new(kind: NoticeKind, text: String) -> Self {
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

/// `copy.notice_removing`.
pub fn removing(name: &str) -> Notice {
    Notice::new(NoticeKind::Progress, format!("Removing {name}…"))
}

/// `copy.notice_create_failed`.
pub fn create_failed(branch: &str, message: &str) -> Notice {
    Notice::new(NoticeKind::Error, format!("Could not create {branch}: {message}"))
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
            body: format!("{name} has uncommitted changes. Removing it anyway discards them."),
            confirm: ACTION_DISCARD.to_owned(),
            action: Action::RemoveWorktree(RemoveWorktree {
                force: true,
                ..request.clone()
            }),
            alternate: None,
        }),
        ErrorCode::IsMainWorktree => notice(format!("{name} is the main checkout and stays.")),
        ErrorCode::LockedWorktree => notice(format!("{name} is locked and stays.")),
        _ => Refusal::Notice(remove_failed(name, message)),
    }
}

/// Capitalised, ending in a full stop (the core's warnings are clauses).
fn sentence(text: &str) -> String {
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
    parts.extend(removed.warnings.iter().map(|w| sentence(w)));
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
        }
    }

    #[test]
    fn worktree_dialog_keeps_the_branch_and_offers_deleting_it() {
        let d = worktree_dialog(&facts(Some("feat/login"), 2));
        assert_eq!(d.title, "Remove a worktree?");
        assert_eq!(
            d.body,
            "Removing Login rework deletes its folder and closes its 2 tabs; the branch feat/login is kept."
        );
        assert_eq!(d.confirm, "Remove worktree");
        assert_eq!(d.action, Action::RemoveWorktree(request(false, false)));
        assert_eq!(
            d.alternate,
            Some(Box::new(Alternate {
                label: "Remove and delete branch".into(),
                action: Action::RemoveWorktree(request(false, true)),
            }))
        );
        let one = worktree_dialog(&facts(Some("feat/login"), 1));
        assert_eq!(
            one.body,
            "Removing Login rework deletes its folder and closes its tab; the branch feat/login is kept."
        );
    }

    #[test]
    fn worktree_dialog_without_a_deletable_branch_has_two_buttons() {
        let detached = worktree_dialog(&facts(None, 0));
        assert_eq!(detached.body, "Removing Login rework deletes its folder.");
        assert_eq!(detached.alternate, None);
        // The default branch is never deleted, so it is not offered.
        assert_eq!(worktree_dialog(&facts(Some("main"), 0)).alternate, None);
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
            "Login rework has uncommitted changes. Removing it anyway discards them."
        );
        assert_eq!(d.confirm, "Discard and remove");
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
            "/src/z.worktrees/login was left behind. Feat/login has 2 commits on no remote; the branch is kept. \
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
        assert_eq!(removing("Login rework").text, "Removing Login rework…");
        assert_eq!(removing("x").kind, NoticeKind::Progress);
        let failed = create_failed("login-fix", "path exists");
        assert_eq!(failed.text, "Could not create login-fix: path exists");
        assert_eq!(failed.kind, NoticeKind::Error);
        assert_eq!(remove_failed("zookeepr", "busy").kind, NoticeKind::Error);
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
            ("confirm_action_remove_worktree", ACTION_REMOVE_WORKTREE),
            ("confirm_action_remove_delete_branch", ACTION_REMOVE_DELETE_BRANCH),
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
            .replace("{tabs}", " and closes its 2 tabs")
            .replace("{branch}", "feat/login");
        assert_eq!(d.body, body);
        assert_eq!(creating("x").text, text("notice_creating").replace("{branch}", "x"));
        assert_eq!(removing("x").text, text("notice_removing").replace("{worktree}", "x"));
    }
}
