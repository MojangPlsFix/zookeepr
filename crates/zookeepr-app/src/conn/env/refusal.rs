//! A request the core refused or could not do: what the log says, and what the user reads where the action started.

use zookeepr_proto::agent::{AGENT_MARK_UNREAD, AGENT_RESTART, AGENT_SPAWN};
use zookeepr_proto::clone::{CANCELLED, PROJECT_CLONE, PROJECT_CLONE_CANCEL, PROJECT_CLONE_PLAN};
use zookeepr_proto::closed::TERMINAL_CLOSED;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::errors::{ERRORS_APP, ERRORS_LIST};
use zookeepr_proto::linger::CORE_LINGER;
use zookeepr_proto::mgmt::{CORE_RESTART, CORE_STATUS, CORE_STOP};
use zookeepr_proto::msg::{
    CORE_RESUME_ALL, EVENTS_SUBSCRIBE, OP_RESULT, TERMINAL_ATTACH, TERMINAL_CLOSE, TERMINAL_LIST, TERMINAL_NEW,
    TERMINAL_READ, TERMINAL_RESUME,
};
use zookeepr_proto::picture::TERMINAL_PICTURE;
use zookeepr_proto::setup::{SETUP_ANSWER, SETUP_INSTALL, SETUP_REMOVE, SETUP_STATUS};
use zookeepr_proto::terminal::{
    TERMINAL_CLEAR, TERMINAL_DETACHED, TERMINAL_LINE_EMPTY, TERMINAL_LOCATE, TERMINAL_PUT_FILE, TERMINAL_PUT_PART,
    TERMINAL_UPDATE,
};
use zookeepr_proto::update::{AGENT_UPDATE, AGENT_VERSIONS};
use zookeepr_proto::usage::USAGE_REFRESH;
use zookeepr_proto::workspace::{
    FS_COMPLETE, GROUP_CREATE, GROUP_REMOVE, GROUP_RENAME, PROJECT_ADD, PROJECT_LIST, PROJECT_REMOVE, PROJECT_RENAME,
    PROJECT_UNDO_REMOVE, PROJECT_UPDATE, WORKTREE_HIDE, WORKTREE_LIST, WORKTREE_MOVE, WORKTREE_RENAME, WORKTREE_UPDATE,
};
use zookeepr_proto::worktree::{WORKTREE_BRANCHES, WORKTREE_CREATE, WORKTREE_REMOVE};

use super::harnesses::HarnessCall;
use super::{Pending, Update};
use crate::vm::notice;
use crate::vm::setup::SetupCall;

/// What the user could not do when `method`, whose answer nothing else waits for, fails; `None` for one the app sends
/// on its own.
fn action(method: &str) -> Option<&'static str> {
    Some(match method {
        TERMINAL_ATTACH => "show the terminal",
        TERMINAL_CLOSE => "close the tab",
        TERMINAL_RESUME => "resume the agent",
        TERMINAL_CLOSED => "list the closed tabs",
        TERMINAL_UPDATE => "change the tab",
        CORE_RESUME_ALL => "resume the terminals",
        CORE_RESTART => "restart the core",
        CORE_LINGER => "keep the programs running",
        USAGE_REFRESH => "reload the usage",
        AGENT_MARK_UNREAD => "mark the agent as unread",
        AGENT_RESTART => "restart the agent",
        TERMINAL_LINE_EMPTY => "send the message",
        TERMINAL_CLEAR => "clear the terminal",
        PROJECT_UPDATE => "move the project",
        PROJECT_CLONE_CANCEL => "cancel the clone",
        WORKTREE_UPDATE => "move the worktree",
        WORKTREE_MOVE => "move the worktree to the group",
        PROJECT_RENAME | WORKTREE_RENAME | GROUP_RENAME | GROUP_CREATE => "save the change",
        _ => return None,
    })
}

/// Whether closing a tab failed because it is gone, which is what was asked for.
fn closed_already(method: &str, code: ErrorCode) -> bool {
    method == TERMINAL_CLOSE && code == ErrorCode::TerminalNotFound
}

/// The notice for `method` failing with `err`, when the user started it.
pub(super) fn refused(method: &str, err: &ErrorBody) -> Vec<Update> {
    let what = action(method).filter(|_| !closed_already(method, err.code));
    what.map_or_else(Vec::new, |what| could_not(what, err))
}

pub(super) fn could_not(what: &str, err: &ErrorBody) -> Vec<Update> {
    vec![Update::Refused(notice::could_not(what, &err.message))]
}

/// The method `pending` waits for.
fn method(pending: &Pending) -> &'static str {
    match pending {
        Pending::RestartIfIdle => CORE_RESTART,
        Pending::Subscribe => EVENTS_SUBSCRIBE,
        Pending::TerminalList
        | Pending::CloseCheck(_)
        | Pending::OthersCheck(_)
        | Pending::RemovalCheck(_)
        | Pending::QuitCheck => TERMINAL_LIST,
        Pending::Peek(_) => TERMINAL_READ,
        Pending::Detached => TERMINAL_DETACHED,
        Pending::ProjectList => PROJECT_LIST,
        Pending::WorktreeList { .. } => WORKTREE_LIST,
        Pending::TerminalNew { .. } => TERMINAL_NEW,
        Pending::AgentSpawn { .. } => AGENT_SPAWN,
        Pending::Attach { .. } => TERMINAL_ATTACH,
        Pending::ProjectAdd { .. } => PROJECT_ADD,
        Pending::ClonePlan(_) => PROJECT_CLONE_PLAN,
        Pending::Clone(_) => PROJECT_CLONE,
        Pending::CloneEnd(..) => OP_RESULT,
        Pending::Branches { .. } => WORKTREE_BRANCHES,
        Pending::FsComplete { .. } => FS_COMPLETE,
        Pending::Close { .. } => TERMINAL_CLOSE,
        Pending::AgentRestart { .. } => AGENT_RESTART,
        Pending::ClosedTabs => TERMINAL_CLOSED,
        Pending::Stop | Pending::RestartHere => CORE_STOP,
        Pending::WorktreeCreate { .. } => WORKTREE_CREATE,
        Pending::WorktreeRemove(_) => WORKTREE_REMOVE,
        Pending::ProjectRemove { .. } => PROJECT_REMOVE,
        Pending::GroupRemove { .. } => GROUP_REMOVE,
        Pending::UndoRemove { .. } => PROJECT_UNDO_REMOVE,
        Pending::Hide { .. } => WORKTREE_HIDE,
        Pending::CoreStatus | Pending::StopReady => CORE_STATUS,
        Pending::ResumeAll => CORE_RESUME_ALL,
        Pending::Linger => CORE_LINGER,
        Pending::Harness(HarnessCall::Versions) => AGENT_VERSIONS,
        Pending::Harness(HarnessCall::Update(_)) => AGENT_UPDATE,
        Pending::Setup(SetupCall::Status) => SETUP_STATUS,
        Pending::Setup(SetupCall::Install(_)) => SETUP_INSTALL,
        Pending::Setup(SetupCall::Remove(_)) => SETUP_REMOVE,
        Pending::Setup(SetupCall::Answer { .. }) => SETUP_ANSWER,
        Pending::UsageRefresh => USAGE_REFRESH,
        Pending::PutFile { .. } => TERMINAL_PUT_FILE,
        Pending::PutPart { .. } => TERMINAL_PUT_PART,
        Pending::Picture { .. } => TERMINAL_PICTURE,
        Pending::Files(ask) => ask.method(),
        Pending::Locate { .. } => TERMINAL_LOCATE,
        Pending::Errors => ERRORS_LIST,
        Pending::Fire(method) => method,
    }
}

/// Whether the app sent `pending` on its own, so that no place in the window says why it failed.
fn in_background(pending: &Pending) -> bool {
    match pending {
        Pending::Subscribe
        | Pending::TerminalList
        | Pending::ProjectList
        | Pending::WorktreeList { .. }
        | Pending::QuitCheck
        | Pending::Peek(_)
        | Pending::Detached
        | Pending::CoreStatus
        | Pending::Harness(HarnessCall::Versions)
        | Pending::Setup(SetupCall::Status | SetupCall::Answer { .. })
        | Pending::Locate { .. }
        | Pending::Errors => true,
        Pending::Fire(method) => action(method).is_none(),
        _ => false,
    }
}

/// Whether the user hears of `pending` when its link ends before the answer. Not of what the end of the link itself tells of, or
/// is what was asked for; pending tabs, files and updates have their own ways.
pub(super) fn is_waited_for(pending: &Pending) -> bool {
    let told_elsewhere = matches!(
        pending,
        Pending::Attach { .. }
            | Pending::Picture { .. }
            | Pending::FsComplete { .. }
            | Pending::Files(_)
            | Pending::TerminalNew { .. }
            | Pending::AgentSpawn { .. }
            | Pending::RestartIfIdle
            | Pending::RestartHere
            | Pending::Linger
            | Pending::Harness(_)
            | Pending::Fire(CORE_RESTART)
    );
    !told_elsewhere && !in_background(pending)
}

/// How a refusal is logged: `None` for one that is an answer like any other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Weight {
    /// A rule the user met (a dirty worktree, a missing program): the window says it.
    Rule,
    /// Something is wrong; `shown` when the window says it too.
    Error { shown: bool },
}

fn weigh(pending: &Pending, code: ErrorCode) -> Option<Weight> {
    match pending {
        // The core decides whether it may restart, whether the text names a folder, whether a folder is a repository.
        // Pictures come and go with what a program shows.
        Pending::RestartIfIdle | Pending::FsComplete { .. } | Pending::Picture { .. } => None,
        // So does where a clone may go, for every letter; and only the core that ran one knows how it ended.
        Pending::ClonePlan(_) | Pending::CloneEnd(..) => None,
        Pending::ProjectAdd { folder: false, .. } if code == ErrorCode::NotARepo => None,
        pending if closed_already(method(pending), code) => None,
        // A core that is stopping.
        _ if code == ErrorCode::Busy => Some(Weight::Rule),
        // Kept, it would be sent there next, and refused again.
        Pending::Fire(ERRORS_APP) => Some(Weight::Rule),
        pending if in_background(pending) => Some(Weight::Error { shown: false }),
        _ if code == ErrorCode::Internal => Some(Weight::Error { shown: true }),
        _ => Some(Weight::Rule),
    }
}

/// Logs why the request `pending` failed. The reason may quote git, a program or the user, so it goes into `detail`,
/// which is not kept.
pub(super) fn log_refusal(pending: &Pending, err: &ErrorBody) {
    if err.detail.as_deref() == Some(CANCELLED) {
        return;
    }
    let (method, detail) = (method(pending), err.message.as_str());
    let code = serde_json::to_value(err.code).unwrap_or_default();
    let code = code.as_str().unwrap_or_default();
    match weigh(pending, err.code) {
        None => {}
        Some(Weight::Rule) => tracing::warn!(detail, "{method} was refused ({code})"),
        Some(Weight::Error { shown }) => tracing::error!(shown, detail, "{method} failed ({code})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::notice::{Notice, NoticeKind};

    /// AC-ERR-05: what the user started says why it failed; what the app does on its own shows nothing there.
    #[test]
    fn a_failed_action_says_so_and_a_background_one_does_not() {
        let gone = ErrorBody::new(ErrorCode::Internal, "gone");
        for (method, text) in [
            (TERMINAL_ATTACH, "Could not show the terminal: gone"),
            (TERMINAL_CLOSE, "Could not close the tab: gone"),
            (TERMINAL_RESUME, "Could not resume the agent: gone"),
            (TERMINAL_UPDATE, "Could not change the tab: gone"),
            (CORE_RESUME_ALL, "Could not resume the terminals: gone"),
            (CORE_RESTART, "Could not restart the core: gone"),
            (USAGE_REFRESH, "Could not reload the usage: gone"),
            (AGENT_MARK_UNREAD, "Could not mark the agent as unread: gone"),
            (TERMINAL_LINE_EMPTY, "Could not send the message: gone"),
            (PROJECT_UPDATE, "Could not move the project: gone"),
            (WORKTREE_UPDATE, "Could not move the worktree: gone"),
            ("worktree.move", "Could not move the worktree to the group: gone"),
            ("project.rename", "Could not save the change: gone"),
        ] {
            let notice = Notice::new(NoticeKind::Error, text.to_owned());
            assert_eq!(refused(method, &gone), [Update::Refused(notice)]);
            assert!(!in_background(&Pending::Fire(method)), "{method}");
        }
        for method in ["core.settings", "display.set", "app.view"] {
            assert_eq!(refused(method, &gone), [], "{method}");
            assert!(in_background(&Pending::Fire(method)), "{method}");
        }
    }

    /// A tab that is gone already was closed, whoever did it.
    #[test]
    fn a_closed_tab_needs_no_notice() {
        let gone = ErrorBody::new(ErrorCode::TerminalNotFound, "gone");
        assert_eq!(refused(TERMINAL_CLOSE, &gone), []);
        assert_eq!(refused(TERMINAL_RESUME, &gone).len(), 1);
        assert_eq!(weigh(&Pending::Fire(TERMINAL_CLOSE), ErrorCode::TerminalNotFound), None);
    }

    /// AC-ERR-05: only what is wrong is an error, and only what nobody was told raises the count.
    #[test]
    fn a_rule_the_user_met_is_no_error() {
        let shown = |shown| Some(Weight::Error { shown });
        let add = |folder| Pending::ProjectAdd {
            path: "x".into(),
            folder,
        };
        let complete = Pending::FsComplete {
            typed: "x".into(),
            routed: "x".into(),
        };
        for (pending, code, want) in [
            (Pending::RestartIfIdle, ErrorCode::Busy, None),
            (complete, ErrorCode::PathNotFound, None),
            (add(false), ErrorCode::NotARepo, None),
            (add(true), ErrorCode::NotARepo, Some(Weight::Rule)),
            (add(false), ErrorCode::PathNotFound, Some(Weight::Rule)),
            (Pending::Stop, ErrorCode::Internal, shown(true)),
            (Pending::TerminalList, ErrorCode::Internal, shown(false)),
            (Pending::TerminalList, ErrorCode::BadRequest, shown(false)),
            (Pending::TerminalList, ErrorCode::Busy, Some(Weight::Rule)),
            (Pending::Errors, ErrorCode::Internal, shown(false)),
            (Pending::Setup(SetupCall::Status), ErrorCode::Internal, shown(false)),
            (
                Pending::Setup(SetupCall::Answer { choose: false }),
                ErrorCode::Conflict,
                shown(false),
            ),
            (
                Pending::Setup(SetupCall::Install(None)),
                ErrorCode::Conflict,
                Some(Weight::Rule),
            ),
            (
                Pending::Setup(SetupCall::Remove("pi".into())),
                ErrorCode::Internal,
                shown(true),
            ),
            (Pending::Fire("core.settings"), ErrorCode::BadRequest, shown(false)),
            (
                Pending::Fire(TERMINAL_RESUME),
                ErrorCode::TerminalNotFound,
                Some(Weight::Rule),
            ),
        ] {
            assert_eq!(weigh(&pending, code), want, "{pending:?} {code:?}");
        }
    }
}
