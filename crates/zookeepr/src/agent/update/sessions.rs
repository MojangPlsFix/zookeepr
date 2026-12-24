//! Which agents of a harness an update may end: those that are idle or done, and whose session comes back as a lost
//! one's would ([`crate::resume::returns`]), or that have none because nobody has written to them yet. Pure.

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::Shown;
use zookeepr_proto::msg::{TerminalInfo, TerminalKind};
use zookeepr_proto::update::RunningIn;

use super::rounds::Seen;
use crate::resume::returns::Back;

/// The running agent in terminal `info`, and what it comes back as.
pub fn session(info: &TerminalInfo, back: Option<Back>) -> RunningIn {
    let state = info.status.as_ref().and_then(|status| status.state);
    let tells = matches!(state, Some(Shown::Working | Shown::Blocked | Shown::Done | Shown::Idle));
    RunningIn {
        terminal: info.id.clone(),
        title: info.title.clone(),
        busy: matches!(state, Some(Shown::Working | Shown::Blocked)),
        returns: tells && back == Some(Back::Session),
        empty: matches!(state, Some(Shown::Done | Shown::Idle)) && back == Some(Back::Empty),
        in_shell: info.kind == TerminalKind::Shell,
    }
}

/// What `running`, all agents of a harness, let an update do; `rested`: how long the one that worked last has been idle, ms;
/// `were_empty`: the ones nobody had written to when they were looked at before ([`super::rounds::Rounds::empty`]). In its
/// first turn such a one is waited for as any other: its session may be written a moment after it began to work.
pub fn seen(running: &[RunningIn], rested: u64, were_empty: &[TerminalId]) -> Seen {
    let first_turn = |at: &RunningIn| at.busy && were_empty.contains(&at.terminal);
    let stuck: Vec<&str> = running
        .iter()
        .filter(|at| !at.comes_back() && !first_turn(at))
        .map(|at| at.title.as_str())
        .collect();
    if !stuck.is_empty() {
        let has = if stuck.len() == 1 { "has" } else { "have" };
        let error = ErrorBody::new(
            ErrorCode::Conflict,
            format!("“{}” {has} no session to come back to", stuck.join("”, “")),
        );
        return Seen::Stuck(error.with_hint("send it a message or close it, then update"));
    }
    let busy: Vec<RunningIn> = running.iter().filter(|at| at.busy).cloned().collect();
    if busy.is_empty() {
        Seen::Idle(rested)
    } else {
        Seen::Busy(busy)
    }
}

#[cfg(test)]
#[path = "sessions_tests.rs"]
mod tests;
