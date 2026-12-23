//! Which agents of a harness an update may end: those that are idle or done, and whose session comes back as a lost
//! one's would ([`crate::resume::plan`]). Pure.

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::{Shown, TermKind, TerminalRec};
use zookeepr_proto::msg::{TerminalInfo, TerminalKind};
use zookeepr_proto::update::RunningIn;

use super::rounds::Seen;
use crate::agent::harness::Harness;
use crate::agent::typed;
use crate::resume::plan::is_uuid;

/// What a terminal's program told of its session (OSC 7577).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    Nothing,
    /// The program a loss would resume first, when it is a known harness.
    Resumes(Option<Harness>),
}

/// Whether `rec`, lost now, comes back with its session of `harness`; `exists`: a session file is there.
fn returns(harness: Harness, rec: &TerminalRec, told: Told, exists: &dyn Fn(&str) -> bool) -> bool {
    match (told, &rec.kind) {
        (Told::Resumes(program), _) => program == Some(harness),
        (
            Told::Nothing,
            TermKind::Agent {
                harness: key,
                session_id,
            },
        ) => key == harness.key() && is_uuid(session_id),
        (Told::Nothing, TermKind::Shell) => rec
            .typed_agent
            .as_ref()
            .and_then(typed::resume_argv)
            .is_some_and(|(typed, _, path)| typed == harness && path.is_none_or(exists)),
        (Told::Nothing, _) => false,
    }
}

/// The running agent of `harness` in terminal `info`, whose record is `rec`.
pub fn session(
    harness: Harness,
    info: &TerminalInfo,
    rec: Option<&TerminalRec>,
    told: Told,
    exists: &dyn Fn(&str) -> bool,
) -> RunningIn {
    let state = info.status.as_ref().and_then(|status| status.state);
    let tells = matches!(state, Some(Shown::Working | Shown::Blocked | Shown::Done | Shown::Idle));
    RunningIn {
        terminal: info.id.clone(),
        title: info.title.clone(),
        busy: matches!(state, Some(Shown::Working | Shown::Blocked)),
        returns: tells && rec.is_some_and(|rec| returns(harness, rec, told, exists)),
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
