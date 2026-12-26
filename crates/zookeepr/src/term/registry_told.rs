//! Whether a program ended by itself or with the computer (Agent decision 2026-12-26). At a shutdown and a logout every
//! process hears of it at about the same time, whoever tells them: an agent that quits at once is gone before this core
//! was told. So an end is recorded as it looks, and the few just before the core's own signal are taken back: their
//! terminals are lost, as after a reboot, and come back with what they ran.

use std::sync::{Mutex, PoisonError};

use zookeepr_proto::model::{TermState, TerminalRec};

use super::{Records, Terminals};
use crate::core::ending::together;
use crate::status::{self, Event};

/// What ended while this core runs, as far as the core's own end may still explain it.
#[derive(Default)]
pub(super) struct Told(Mutex<State>);

#[derive(Default)]
struct State {
    /// The core was told to end: what ends from now on ends with it.
    told: bool,
    /// When a program ended (wall ms), with its terminal's record before that.
    ended: Vec<(u64, TerminalRec)>,
}

impl Told {
    /// `rec`'s program, or the agent typed into it, ends at `now_ms`. Returns whether it ends with the core, so that its
    /// record is to stay what the next start brings back.
    pub(super) fn ends(&self, rec: &TerminalRec, now_ms: u64) -> bool {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.told {
            return true;
        }
        state.ended.retain(|(at, _)| together(*at, now_ms));
        // The first end counts: a shell may have taken the place of the agent that quit.
        if state.ended.iter().all(|(_, other)| other.id != rec.id) {
            state.ended.push((now_ms, rec.clone()));
        }
        false
    }

    /// The core is told to end at `now_ms`: the records of what ended with it already.
    fn told(&self, now_ms: u64) -> Vec<TerminalRec> {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.told = true;
        let ended = std::mem::take(&mut state.ended);
        let with_it = ended.into_iter().filter(|(at, _)| together(*at, now_ms));
        with_it.map(|(_, rec)| rec).collect()
    }
}

/// Makes `rec` what the next start resumes.
pub(super) fn lose(rec: &mut TerminalRec) {
    rec.state = TermState::Lost;
    let at = rec.status.since_ms;
    status::apply(&mut rec.status, Event::Exited, true, at);
}

impl Terminals {
    /// The system told this core to end (`SIGTERM`): the terminals whose programs it told first are lost, not ended.
    pub fn system_stops(&self) {
        for rec in self.told.told(self.host.wall_ms()) {
            tracing::info!(terminal = %rec.id, "its program ended with the core: it comes back at the next start");
            // One that was closed since is gone.
            let taken_back = self.records.update(&rec.id, &mut |stored| {
                stored.clone_from(&rec);
                lose(stored);
            });
            if let Err(err) = taken_back {
                tracing::warn!(terminal = %rec.id, error = %err.message, "cannot take back the end of a program");
            }
        }
    }
}

/// The record of `id` while its program runs.
pub(super) fn running(records: &dyn Records, id: &zookeepr_proto::ids::TerminalId) -> Option<TerminalRec> {
    let mut all = records.terminals().into_iter();
    all.find(|rec| rec.id == *id && rec.state == TermState::Running)
}
