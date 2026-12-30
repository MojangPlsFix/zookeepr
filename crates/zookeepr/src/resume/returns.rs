//! Which running agents would come back with their session were they lost now, and which have none yet: what an update may
//! end ([`crate::agent::update::sessions`]). The answer is the resume's own ([`super::plan`]), asked before the loss.

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{TermState, TerminalRec};

use super::plan::{AgentSession, Decision, Gate, Respawn, World, decide, plan};
use crate::agent::harness::Harness;
use crate::agent::launch;
use crate::status;

/// Whether the session file of a record's session of a harness, started in a cwd, is there; `None` when zookeepr cannot tell.
pub type OnDisk<'a> = &'a dyn Fn(&TerminalRec, Harness, &str, &str) -> Option<bool>;

/// Whether the hand-typed agent of `rec` still has something to resume in `cwd`. Without it its shell comes back alone.
pub fn typed_there(harness: Harness, rec: &TerminalRec, cwd: &str, world: &dyn World, on_disk: OnDisk<'_>) -> bool {
    !harness.missing_transcript_is_fresh()
        || rec.typed_agent.as_ref().is_some_and(|typed| match &typed.path {
            Some(path) => world.transcript(harness, path) == Some(true),
            None => on_disk(rec, harness, cwd, &typed.session_id) == Some(true),
        })
}

/// Whether the file of the `session` of agent tab `rec` is there: the one its harness reported, else where it keeps those of `cwd`.
pub fn there(
    rec: &TerminalRec,
    harness: Harness,
    session: &AgentSession,
    cwd: &str,
    world: &dyn World,
    on_disk: OnDisk<'_>,
) -> Option<bool> {
    match session.file() {
        Some(file) => world.transcript(harness, file),
        None => on_disk(rec, harness, cwd, session.id()),
    }
}

/// Whether what a [`Respawn`] of a record starts can start here, with no more access than the agent has now: its shell can
/// run an agent inside it, the harness is installed, its restrictions are repeated.
pub type Starts<'a> = &'a dyn Fn(&TerminalRec, &Respawn) -> bool;

/// What a running agent comes back as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Back {
    /// Itself, with the session it holds.
    Session,
    /// A new, empty agent like it: nobody has written to it yet.
    Empty,
}

/// Whether nobody has written to the agent of `rec`, whose session `id` has no file for `cwd`. That alone proves nothing: the
/// file may have been deleted, or be kept elsewhere. No turn of it may ever have begun, it must have been started with
/// nothing to do, and show the session it was started with.
fn unwritten(rec: &TerminalRec, harness: Harness, id: &str, cwd: &str) -> bool {
    status::unwritten(&rec.status)
        && rec.typed_agent.is_none()
        && cwd == rec.start_cwd.as_str()
        && launch::empty_start(harness, &rec.argv, id).is_some()
}

/// `rec`, running, as its loss would leave it.
pub fn lost(rec: &TerminalRec) -> TerminalRec {
    let mut rec = rec.clone();
    rec.state = TermState::Lost;
    if let Some(typed) = &mut rec.typed_agent {
        // As `Terminals::suspend` leaves it.
        typed.resumed = false;
    }
    rec
}

/// The terminals of `running` that would come back under `gate`, each with its harness and what it comes back as. A guessed
/// session is not theirs, nor is a fresh one in place of one that was used. `world` is the one after their end.
pub fn returning(
    running: &[TerminalRec],
    gate: Gate,
    world: &dyn World,
    on_disk: OnDisk<'_>,
    starts: Starts<'_>,
) -> Vec<(TerminalId, Harness, Back)> {
    let lost: Vec<TerminalRec> = running.iter().map(lost).collect();
    let planned = plan(&lost, gate, false, world).harnesses.into_iter();
    let back = planned.filter_map(|(id, harness)| {
        let rec = lost.iter().find(|rec| rec.id == id)?;
        let Decision::Respawn(respawn) = decide(rec, world) else {
            return None;
        };
        let back = match &respawn {
            Respawn::Agent {
                session: Some(session),
                cwd,
                ..
            } => match there(rec, harness, session, cwd, world, on_disk) {
                Some(false) => unwritten(rec, harness, session.id(), cwd).then_some(Back::Empty),
                _ => Some(Back::Session),
            },
            Respawn::Typed { cwd, .. } => typed_there(harness, rec, cwd, world, on_disk).then_some(Back::Session),
            Respawn::Reported { .. } => Some(Back::Session),
            _ => None,
        }?;
        starts(rec, &respawn).then_some((id, harness, back))
    });
    back.collect()
}

#[cfg(test)]
#[path = "returns_tests.rs"]
mod tests;
