//! `restart_if_idle` (D11, RA-F6, PLAN §Upgrades): an atomic daemon-side transition, so an outdated core restarts
//! silently only when nothing would be lost.
//!
//! The daemon's admission [`Gate`] holds its load (live terminals; pending/backoff records and queued resumes;
//! admitted launches and mutations under way) and whether admission is closed. The IO shell (`ipc::hub`) decides
//! each request against the gate and applies the decision's [`Admission`] in one step under the registry lock, so
//! no request is admitted while `core.restart {if_idle:true}` checks: it either finds nothing outstanding and
//! closes admission for good (every later request is `busy`; the daemon drains and exits), or answers
//! `busy {live_terminals, pending}` and leaves admission open, so the next request is admitted as before. A launch
//! is pending work from its admission until its terminal counts as live, so a restart never slips between the two.

use zookeepr_proto::error::{Busy, ErrorBody, ErrorCode};
use zookeepr_proto::mgmt::CoreRestartResult;

use super::dispatch::Admission;
use super::info::Live;

/// The daemon's admission and the load it is decided against.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gate {
    live_terminals: u32,
    /// Pending/backoff records and queued resumes.
    pending: u32,
    /// Admitted launches and mutations under way.
    work: u32,
    /// Admission is closed (an accepted stop, idle exit, the drain): every request is answered `busy`.
    closed: bool,
}

impl Gate {
    /// An open gate over `live_terminals` and `pending` records and resumes.
    pub fn new(live_terminals: u32, pending: u32) -> Gate {
        Gate {
            live_terminals,
            pending,
            ..Gate::default()
        }
    }

    /// Everything pending: records and resumes, and the admitted work.
    pub fn pending(&self) -> u32 {
        self.pending.saturating_add(self.work)
    }

    /// The load as decisions see it: live terminals and everything pending (the other facts are the hub's).
    pub fn live(&self) -> Live {
        Live {
            live_terminals: self.live_terminals,
            pending: self.pending(),
            ..Live::default()
        }
    }

    /// Whether admission is closed: the daemon is stopping.
    pub fn closed(&self) -> bool {
        self.closed
    }

    pub fn set_live(&mut self, live_terminals: u32) {
        self.live_terminals = live_terminals;
    }

    /// Sets the pending records and queued resumes (never the admitted work); returns whether they changed.
    pub fn set_pending(&mut self, pending: u32) -> bool {
        let changed = self.pending != pending;
        self.pending = pending;
        changed
    }

    /// Closes admission for good.
    pub fn close(&mut self) {
        self.closed = true;
    }

    /// Applies the admission of a decided request; returns whether it reserved work, which stays pending until
    /// [`Gate::done`].
    pub fn admit(&mut self, admission: Admission) -> bool {
        match admission {
            Admission::None => false,
            Admission::Close => {
                self.closed = true;
                false
            }
            Admission::Work => {
                self.work = self.work.saturating_add(1);
                true
            }
        }
    }

    /// Admitted work is done.
    pub fn done(&mut self) {
        self.work = self.work.saturating_sub(1);
    }
}

/// The answer to `core.restart {if_idle}` decided against `live`: with `if_idle`, `busy` while any terminal is live
/// or any work is pending; otherwise the daemon restarts and its live terminals become `Lost`.
pub fn decide(if_idle: bool, live: Live) -> Result<CoreRestartResult, ErrorBody> {
    if if_idle && (live.live_terminals > 0 || live.pending > 0) {
        let mut err = ErrorBody::new(ErrorCode::Busy, "the core has live terminals or pending work");
        err.busy = Some(Busy {
            live_terminals: live.live_terminals,
            pending: live.pending,
        });
        return Err(err);
    }
    Ok(CoreRestartResult {
        restarted: true,
        terminals: live.live_terminals,
    })
}

#[cfg(test)]
#[path = "restart_tests.rs"]
mod tests;
