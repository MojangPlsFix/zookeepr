//! The connection side of the CLI's terminal verbs (M3.C2, PLAN §Command table): worktree selectors resolved
//! against the caller for `terminal.new` and `terminal.list`, and `terminal.send`'s Enter 50 ms after the text.

use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::msg::{TerminalInfo, TerminalNew};
use zookeepr_proto::terminal::{TerminalScope, TerminalSend, TerminalSent};

use super::server::Shared;
use crate::term::control;

fn no_model() -> ErrorBody {
    ErrorBody::new(ErrorCode::Internal, "this server has no workspace model")
}

/// The path of the worktree `sel` selects for `caller`.
fn worktree_path(shared: &Shared, sel: &str, caller: &Caller) -> Result<String, ErrorBody> {
    let guard = shared.projects.lock();
    let model = guard.as_ref().ok_or_else(no_model)?;
    let worktree = model.workspace().select_worktree(sel, caller)?;
    Ok(worktree.path.0)
}

/// `terminal.new`'s working directory: the selected worktree's path; with neither `--worktree` nor `--cwd`, a
/// managed caller's own worktree (`current`) when it has one, else as given (the daemon's home).
pub fn placed(
    shared: &Shared,
    mut params: TerminalNew,
    worktree: Option<&str>,
    caller: &Caller,
) -> Result<TerminalNew, ErrorBody> {
    match worktree {
        Some(sel) => params.cwd = Some(worktree_path(shared, sel, caller)?),
        None if params.cwd.is_none() && caller.terminal.is_some() => {
            params.cwd = worktree_path(shared, "current", caller).ok();
        }
        None => {}
    }
    Ok(params)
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
    let model = guard.as_ref().ok_or_else(no_model)?;
    let list = model.worktrees(Some(project))?;
    Ok(Some(list.into_iter().map(|w| w.path.0).collect()))
}

/// `terminal.list` within `scope`, in tab order.
pub fn listed(shared: &Shared, scope: &TerminalScope, caller: &Caller) -> Result<Vec<TerminalInfo>, ErrorBody> {
    let paths = scope_paths(shared, scope, caller)?;
    let mut list = shared.terminals.list();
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

/// `terminal.send`: the text now, then Enter [`control::ENTER_DELAY`] after the text reached the PTY (blocks for
/// it: run off the reader).
pub fn send(shared: &Shared, params: &TerminalSend) -> Result<Value, ErrorBody> {
    if let Some(fault) = fault_overflow() {
        return Err(fault);
    }
    let written = shared.terminals.send(params)?;
    if params.enter {
        shared.terminals.wait_written(&params.id, control::WRITE_WAIT)?;
        std::thread::sleep(control::ENTER_DELAY);
        shared.terminals.enter(&params.id)?;
    }
    serde_json::to_value(TerminalSent {
        sent: control::sent(written, params.enter),
    })
    .map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))
}
