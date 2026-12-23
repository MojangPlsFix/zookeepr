//! Which agents of a harness an update may end: those that are idle or done, and whose session comes back as a lost
//! one's would ([`crate::resume::returns`]). Pure.

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::Shown;
use zookeepr_proto::msg::{TerminalInfo, TerminalKind};
use zookeepr_proto::update::RunningIn;

use super::rounds::Seen;
use crate::agent::harness::Harness;

/// The running agent in terminal `info`; `returns`: it comes back with its session ([`crate::resume::returns`]).
pub fn session(info: &TerminalInfo, returns: bool) -> RunningIn {
    let state = info.status.as_ref().and_then(|status| status.state);
    let tells = matches!(state, Some(Shown::Working | Shown::Blocked | Shown::Done | Shown::Idle));
    RunningIn {
        terminal: info.id.clone(),
        title: info.title.clone(),
        busy: matches!(state, Some(Shown::Working | Shown::Blocked)),
        returns: tells && returns,
        in_shell: info.kind == TerminalKind::Shell,
    }
}

/// What `running`, all agents of `harness`, let an update do.
pub fn seen(harness: Harness, running: &[RunningIn]) -> Seen {
    let stuck: Vec<&str> = running
        .iter()
        .filter(|at| !at.returns)
        .map(|at| at.title.as_str())
        .collect();
    if !stuck.is_empty() {
        let error = ErrorBody::new(
            ErrorCode::Conflict,
            format!(
                "zookeepr cannot bring back {} in “{}”",
                harness.name(),
                stuck.join("”, “")
            ),
        );
        return Seen::Stuck(error.with_hint("quit it there, then update"));
    }
    let busy: Vec<RunningIn> = running.iter().filter(|at| at.busy).cloned().collect();
    if busy.is_empty() { Seen::Idle } else { Seen::Busy(busy) }
}

#[cfg(test)]
#[path = "sessions_tests.rs"]
mod tests;
