//! Which running agents would come back with their session were they lost now: what an update may end
//! ([`crate::agent::update::sessions`]). The answer is the resume's own ([`super::plan`]), asked before the loss.

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{TermState, TerminalRec};

use super::plan::{Decision, Gate, Respawn, World, decide, plan};
use crate::agent::harness::Harness;

/// Whether the session file of a harness's session, started in a cwd, is there; `None` when zookeepr cannot tell.
pub type OnDisk<'a> = &'a dyn Fn(Harness, &str, &str) -> Option<bool>;

/// Whether the hand-typed agent of `rec` still has something to resume in `cwd`. Without it its shell comes back alone.
pub fn typed_there(harness: Harness, rec: &TerminalRec, cwd: &str, world: &dyn World, on_disk: OnDisk<'_>) -> bool {
    !harness.missing_transcript_is_fresh()
        || rec.typed_agent.as_ref().is_some_and(|typed| match &typed.path {
            Some(path) => world.is_file(path),
            None => on_disk(harness, cwd, &typed.session_id) == Some(true),
        })
}

/// Whether what a [`Respawn`] starts can start here: its shell can run an agent inside it, the harness is installed.
pub type Starts<'a> = &'a dyn Fn(&Respawn) -> bool;

/// The terminals of `running` that would come back under `gate` with the session they hold, and its harness. A fresh or a
/// guessed session is not theirs. `world` is the one after their end.
pub fn returning(
    running: &[TerminalRec],
    gate: Gate,
    world: &dyn World,
    on_disk: OnDisk<'_>,
    starts: Starts<'_>,
) -> Vec<(TerminalId, Harness)> {
    let lost: Vec<TerminalRec> = running
        .iter()
        .map(|rec| {
            let mut rec = rec.clone();
            rec.state = TermState::Lost;
            if let Some(typed) = &mut rec.typed_agent {
                // As `Terminals::suspend` leaves it.
                typed.resumed = false;
            }
            rec
        })
        .collect();
    let mut back = plan(&lost, gate, false, world).harnesses;
    back.retain(|(id, harness)| {
        let rec = lost.iter().find(|rec| rec.id == *id);
        rec.is_some_and(|rec| {
            let Decision::Respawn(respawn) = decide(rec, world) else {
                return false;
            };
            let session = match &respawn {
                Respawn::Agent {
                    session: Some(session),
                    cwd,
                    ..
                } => on_disk(*harness, cwd, session) != Some(false),
                Respawn::Typed { cwd, .. } => typed_there(*harness, rec, cwd, world, on_disk),
                Respawn::Reported { .. } => true,
                _ => false,
            };
            session && starts(&respawn)
        })
    });
    back
}

#[cfg(test)]
#[path = "returns_tests.rs"]
mod tests;
