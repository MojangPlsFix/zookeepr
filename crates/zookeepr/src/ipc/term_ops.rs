//! The connection side of the CLI's terminal verbs (M3.C2, PLAN §Command table): worktree selectors resolved
//! against the caller for `terminal.new` and `terminal.list`, and `terminal.send`'s Enter 50 ms after the text.

use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::model::EnvPath;
use zookeepr_proto::msg::{TERMINAL_LIST, TerminalInfo, TerminalNew};
use zookeepr_proto::terminal::{TerminalScope, TerminalSend, TerminalSendKey, TerminalSent, TerminalUpdate};

use super::hub::ClientId;
use super::server::Shared;
use crate::core::dispatch::result;
use crate::core::list_order::List;
use crate::model::Choices;
use crate::term::control;
use crate::term::registry::Terminals;

/// The path of the worktree `sel` selects for `caller`.
fn worktree_path(shared: &Shared, sel: &str, caller: &Caller) -> Result<String, ErrorBody> {
    let guard = shared.projects.lock();
    let model = guard.as_ref().ok_or_else(|| shared.no_model())?;
    let worktree = model.workspace().select_worktree(sel, caller)?;
    Ok(worktree.path.0)
}

/// `terminal.new`'s working directory (2026-12-14: no terminal outside a project): the selected worktree's path;
/// with no `--worktree`, a given `--cwd`, else a managed caller's own worktree, else the caller's cwd, which must
/// lie inside a project's worktree. Anything else is `not_in_project`. The program starts in the directory as
/// admission resolved it ([`crate::model::Service::in_a_worktree`]), so the worktree it is recorded in is the
/// one that admitted it.
pub fn placed(
    shared: &Shared,
    mut params: TerminalNew,
    worktree: Option<&str>,
    caller: &Caller,
) -> Result<TerminalNew, ErrorBody> {
    // A picture that is gone keeps no program from its start.
    params.icon = params.icon.filter(|icon| {
        let icon = Some(icon.as_str());
        let guard = shared.projects.lock();
        guard
            .as_ref()
            .is_some_and(|model| model.look(Choices { icon, color: None }).is_ok())
    });
    if let Some(sel) = worktree {
        shared.git.read_branches(shared, worktree, caller);
        params.cwd = Some(worktree_path(shared, sel, caller)?);
        return Ok(params);
    }
    if params.cwd.is_none() && caller.terminal.is_some() {
        params.cwd = worktree_path(shared, "current", caller).ok();
    }
    let guard = shared.projects.lock();
    // A server without a workspace model (the in-process terminal-engine tests) has no projects to enforce.
    let Some(model) = guard.as_ref() else {
        return Ok(params);
    };
    let dir = params.cwd.as_deref().or(caller.cwd.as_deref());
    let Some(admitted) = dir.and_then(|dir| model.in_a_worktree(dir)) else {
        return Err(
            ErrorBody::new(ErrorCode::NotInProject, "a terminal belongs to a project")
                .with_hint("zookeepr project add <path>"),
        );
    };
    params.cwd = Some(admitted.dir.0);
    Ok(params)
}

/// `terminal.update`. A worktree is named as from the caller, as in every other command.
pub fn update(shared: &Shared, params: &TerminalUpdate, caller: &Caller) -> Result<(), ErrorBody> {
    let choices = Choices {
        icon: params.icon.as_deref(),
        color: params.color.as_deref(),
    };
    // Refused before anything else of it is done.
    let look = if choices == Choices::default() {
        None
    } else {
        let guard = shared.projects.lock();
        Some(guard.as_ref().ok_or_else(|| shared.no_model())?.look(choices)?)
    };
    if let Some(sel) = &params.worktree {
        shared.git.read_branches(shared, Some(sel), caller);
        let to = worktree_path(shared, sel, caller)?;
        shared.terminals.move_to_worktree(&params.id, &EnvPath(to))?;
    }
    shared.terminals.update(params, look)
}

/// The worktree paths `scope` keeps; `None` keeps every terminal.
fn scope_paths(shared: &Shared, scope: &TerminalScope, caller: &Caller) -> Result<Option<Vec<String>>, ErrorBody> {
    if let Some(sel) = &scope.worktree {
        return worktree_path(shared, sel, caller).map(|path| Some(vec![path]));
    }
    let Some(project) = &scope.project else {
        return Ok(None);
    };
    let guard = shared.projects.lock();
    let model = guard.as_ref().ok_or_else(|| shared.no_model())?;
    let list = model.worktrees(Some(project))?;
    Ok(Some(list.into_iter().map(|w| w.path.0).collect()))
}

/// Answers request `request` of client `id`, a `terminal.list`; false when the client is gone or takes no such answer.
pub fn list(shared: &Shared, (id, request): (ClientId, u64), scope: &TerminalScope, caller: &Caller) -> bool {
    shared.git.read_branches(shared, scope.worktree.as_deref(), caller);
    shared.hub.reply_list(id, List::Terminals, || {
        let response = result(request, scoped(shared, scope, caller, Terminals::list));
        shared.holds.listed(TERMINAL_LIST);
        response
    })
}

/// The terminals within `scope` as `list` reads them, in tab order.
pub fn scoped(
    shared: &Shared,
    scope: &TerminalScope,
    caller: &Caller,
    list: fn(&Terminals) -> Vec<TerminalInfo>,
) -> Result<Vec<TerminalInfo>, ErrorBody> {
    let paths = scope_paths(shared, scope, caller)?;
    let mut list = list(&shared.terminals);
    if let Some(paths) = paths {
        list.retain(|t| paths.contains(&t.worktree));
    }
    Ok(list)
}

/// `test-hooks` builds: `ZOOKEEPR_TEST_FAULT=send.overflow` refuses the first `terminal.send` of the run with
/// `input_overflow` before anything is written (AC-CLI-23's CLI mapping without a 1 MiB argv). The point name
/// never reaches a release binary (`ci/test-hook-names.txt`).
#[cfg(feature = "test-hooks")]
fn fault_overflow() -> Option<ErrorBody> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static FIRED: AtomicBool = AtomicBool::new(false);
    let armed = super::daemon::hook(super::launch::FAULT_HOOK).as_deref() == Some("send.overflow");
    (armed && !FIRED.swap(true, Ordering::AcqRel))
        .then(|| ErrorBody::new(ErrorCode::InputOverflow, "test fault: send.overflow"))
}

#[cfg(not(feature = "test-hooks"))]
fn fault_overflow() -> Option<ErrorBody> {
    None
}

/// `terminal.send_key`.
pub fn send_key(shared: &Shared, params: &TerminalSendKey, app: bool) -> Result<Value, ErrorBody> {
    sent(shared.terminals.send_key(params, app)?, false)
}

/// The `{sent}` answer for `written` bytes, and Enter's with `enter`.
fn sent(written: usize, enter: bool) -> Result<Value, ErrorBody> {
    serde_json::to_value(TerminalSent {
        sent: control::sent(written, enter),
        taken: false,
    })
    .map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))
}

/// `terminal.send`: the text, then Enter [`control::ENTER_DELAY`] after the text reached the PTY, admitted as one
/// input that the terminal's writer delivers in order.
pub fn send(shared: &Shared, params: &TerminalSend, app: bool) -> Result<Value, ErrorBody> {
    if let Some(fault) = fault_overflow() {
        return Err(fault);
    }
    let written = shared.terminals.send_from(params, app)?;
    sent(written, params.enter)
}
