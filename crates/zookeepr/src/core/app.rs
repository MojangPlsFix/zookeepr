//! App routing (D9, D44, RA-F16; PLAN §Requests, §Events): which connection is "the attached app", what the wire
//! `status` reports from its `app.view`, and where app-only events (`app.activate`, `focus_requested`) go.
//!
//! - The current app connection is the newest subscribed connection whose `hello` was accepted with the `app`
//!   role, the one whose window last got the focus before the others, else one that sent an `app.view`, else the newest.
//!   Two computers may show one core: what the user asks for in a terminal happens where he is, and with his settings. A second `zookeepr-app` launch (an `app` connection that only sends
//!   `app.activate`, never subscribing) therefore never displaces the running app.
//! - `app.view` is connection-scoped: it lives with the connection's registry entry, so EOF clears it.
//! - An app-only event that asks for a window goes to the current app connection once it has subscribed (its events carry `seq`s
//!   after its snapshot). With no such connection the event is dropped (`shown:false`), never queued.
//!
//! Pure: the client registry (`ipc::hub`) describes its connections as [`AppConn`]s and performs the result.

use zookeepr_proto::handshake::Role;
use zookeepr_proto::ids::{ProjectId, TerminalId, WorktreeId};
use zookeepr_proto::msg::{AppStatus, AppView, EventBody, FocusRequested};

/// One registered connection, as far as app routing cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppConn<'a> {
    pub id: u64,
    pub role: Option<Role>,
    pub subscribed: bool,
    /// Its last `app.view`.
    pub view: Option<&'a AppView>,
    /// The higher, the later its window last said that it has the focus; 0 before it did.
    pub focused: u64,
}

/// The current app connection: of the subscribed ones with the `app` role the one whose window last got the focus, else
/// the newest that said what it shows, else the newest, else the newest with that role.
pub fn current<'a>(conns: impl IntoIterator<Item = AppConn<'a>>) -> Option<AppConn<'a>> {
    conns
        .into_iter()
        .filter(|conn| conn.role == Some(Role::App))
        .max_by_key(|conn| (conn.subscribed, conn.focused, conn.view.is_some(), conn.id))
}

/// The connections that `id`, which just said hello, replaces, out of all of its app's (`same`): the older ones. A cut
/// connection may still deliver what was typed before the cut. `None` when a newer one is there: `id`'s own hello is
/// what arrived late.
pub fn older(id: u64, same: impl IntoIterator<Item = u64>) -> Option<Vec<u64>> {
    let mut older = Vec::new();
    for other in same {
        if other > id {
            return None;
        }
        if other < id {
            older.push(other);
        }
    }
    Some(older)
}

/// How long an app may owe an answer to a terminal's output before nobody is taken to look at its window. A healthy one
/// answers within a frame; a computer that sleeps, a frozen window or a dead network does not.
pub const SILENT_MS: u64 = 10_000;

/// Whether a client that owes its answer since `owed_ms` is silent at `now_ms`.
pub fn silent(owed_ms: Option<u64>, now_ms: u64) -> bool {
    owed_ms.is_some_and(|owed| now_ms.saturating_sub(owed) >= SILENT_MS)
}

/// Where an app-only event that asks for a window goes: the current app connection, once it has subscribed.
pub fn target(current: Option<&AppConn<'_>>) -> Option<u64> {
    current.filter(|conn| conn.subscribed).map(|conn| conn.id)
}

/// The wire `status`'s `app`: absent with no app attached; otherwise from the app's last `app.view` (not focused
/// and no visible terminal before its first).
pub fn status(current: Option<&AppConn<'_>>) -> Option<AppStatus> {
    current.map(|conn| AppStatus {
        visible_terminal: conn.view.and_then(|view| view.visible_terminal.clone()),
        focused: conn.view.is_some_and(|view| view.focused),
    })
}

/// Whether a connection of `role` may push `app.view`, `core.settings` and `display.set`.
pub fn may_view(role: Option<Role>) -> bool {
    role == Some(Role::App)
}

/// The `focus_requested` event for a target in the daemon's environment `env`.
pub fn focus_requested(
    env: &str,
    project: Option<ProjectId>,
    worktree: Option<WorktreeId>,
    terminal: Option<TerminalId>,
) -> EventBody {
    EventBody::FocusRequested(FocusRequested {
        env: env.to_owned(),
        project,
        worktree,
        terminal,
    })
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
