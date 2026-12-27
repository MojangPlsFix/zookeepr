//! How terminals end: `terminal.kill`, `terminal.close`, the discard of forgotten records and the daemon's
//! hang-up. Each holds the registry's lifecycle lock, so it never interleaves with a start's record write and
//! entry insertion (a resume either sees the end and refuses, or the end sees the resumed terminal).

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::frame::CloseReason;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{Shown, TermState};
use zookeepr_proto::msg::{EventBody, RecordKind, TerminalClosed, TerminalTarget};

use super::{Entry, Session, Terminals, dormant, lock, not_found, not_running, program, record, upsert};
use crate::core::lifecycle::STOPPED_BY_USER;
use crate::status;
use crate::term::ExitWait;
use crate::term::control::{self, Kill};

/// How often [`Terminals::discard`] looks whether the killed programs have exited.
const DISCARD_POLL: Duration = Duration::from_millis(10);

impl Terminals {
    /// `terminal.kill`: the record is `stopped{user}` (durably, so it is never resumed), then hangup now and
    /// `SIGKILL` after the grace; the tab stays and its streams close `killed`. A terminal waiting to be resumed
    /// (`pending`, `backoff`, even with the ended tab of a failed attempt) is `exited` and stops retrying instead.
    /// The stop is decided on the record in the same update that writes it, so an exit recorded meanwhile (a
    /// failed attempt's `backoff`) is stopped too, and an exit recorded after it keeps the stop.
    pub fn kill(&self, params: &TerminalTarget) -> Result<(), ErrorBody> {
        let _life = lock(&self.lifecycle);
        let id = &params.id;
        let entry = self.find(id).ok();
        let exited = entry.as_ref().map(|entry| entry.session.exit().is_some());
        let mut decided = None;
        self.records.update(id, &mut |stored| {
            let plan = control::kill(Some(&stored.state), exited);
            match plan {
                Kill::Stop => {
                    stored.state = TermState::Stopped {
                        reason: STOPPED_BY_USER.to_owned(),
                    };
                }
                Kill::StopRetrying => {
                    stored.state = TermState::Exited { code: None };
                    stored.retry = None;
                }
                Kill::NotRunning => {}
            }
            decided = Some(plan);
        })?;
        // No record was updated: nothing persists, only a live program can be stopped.
        match decided.unwrap_or_else(|| control::kill(None, exited)) {
            Kill::Stop => {
                self.cancel_retry(id);
                if let Some(entry) = entry.filter(|entry| entry.session.exit().is_none()) {
                    kill(&entry.session);
                }
                Ok(())
            }
            Kill::StopRetrying => {
                self.cancel_retry(id);
                self.state_changed(id);
                Ok(())
            }
            Kill::NotRunning if entry.is_none() && self.persisted(id).is_none() => Err(not_found(id)),
            Kill::NotRunning => Err(not_running(id)),
        }
    }

    /// Ends the idle agent in terminal `id` so that it comes back: its record is `pending` (durably) with the session it
    /// holds now before anything of it ends, so whatever happens from here on, this core or the next one resumes it.
    /// `queued` runs in between: the terminal is pending work before it leaves the live ones. Refused with `busy`, and
    /// nothing changed, when the agent works, is blocked, tells no status or has not been idle for `rested_ms`, and with `conflict` when it would not come
    /// back (`returns`, asked of its record as it is then): decided under the lock its reports take, so what is decided on
    /// is what comes back. `not_running` when it has ended, or ends for good, by itself.
    pub fn suspend(
        &self,
        id: &TerminalId,
        rested_ms: u64,
        returns: impl FnOnce() -> bool,
        queued: impl FnOnce(),
    ) -> Result<(), ErrorBody> {
        let _life = lock(&self.lifecycle);
        let entry = self.find(id)?;
        let thaw = entry.program.as_ref().map(|program| program.freeze());
        {
            let mut info = lock(&entry.info);
            if info.exit.is_some() {
                return Err(not_running(id));
            }
            let rested = self.host.wall_ms().saturating_sub(info.status.since_ms) >= rested_ms;
            if !rested || !matches!(status::shown(&info.status), Some(Shown::Idle | Shown::Done)) {
                return Err(ErrorBody::new(
                    ErrorCode::Busy,
                    format!("the agent in {id} is not idle"),
                ));
            }
            if !returns() {
                return Err(ErrorBody::new(
                    ErrorCode::Conflict,
                    format!("the agent in {id} would not come back with its session"),
                ));
            }
            let mut took = false;
            self.records.update(id, &mut |stored| {
                took = stored.state == TermState::Running;
                if took {
                    stored.state = TermState::Pending;
                    stored.retry = None;
                    if let Some(typed) = &mut stored.typed_agent {
                        typed.resumed = false;
                    }
                }
            })?;
            if !took {
                return Err(not_running(id));
            }
            info.suspended = true;
        }
        if let Some(thaw) = thaw {
            thaw.keep();
        }
        queued();
        kill(&entry.session);
        Ok(())
    }

    /// Waits until none of `ids` is live, at most `within`; whether they all ended.
    pub fn wait_ended(&self, ids: &[TerminalId], within: Duration) -> bool {
        let until = Instant::now() + within;
        while ids.iter().any(|id| self.is_live(id)) {
            if Instant::now() >= until {
                return false;
            }
            thread::sleep(DISCARD_POLL);
        }
        true
    }

    /// `terminal.close`: forgets the record (durably), kills the program and removes the tab; its streams close
    /// `killed` now. A record of an earlier run is only forgotten.
    pub fn close(&self, params: &TerminalTarget) -> Result<TerminalClosed, ErrorBody> {
        self.close_unless(&params.id, |_| None)
    }

    /// [`Terminals::close`] of `id` unless `refuse` refuses what its agent displays now, decided in the close's
    /// transaction: under the lifecycle lock, and under the terminal's info lock (where its status reports land)
    /// until the tab counts as removed. A report lands before the decision or is dropped with the tab, never in
    /// between. A terminal of an earlier run displays nothing: its working or blocked status ended with it.
    pub(super) fn close_unless(
        &self,
        id: &TerminalId,
        refuse: impl FnOnce(Option<Shown>) -> Option<ErrorBody>,
    ) -> Result<TerminalClosed, ErrorBody> {
        let _life = lock(&self.lifecycle);
        let Ok(entry) = self.find(id) else {
            self.persisted(id).ok_or_else(|| not_found(id))?;
            self.records.close(id, self.host.wall_ms())?;
            program::forget(&self.facts, id);
            self.cancel_retry(id);
            self.publish_removed(id);
            return Ok(TerminalClosed { closed: true });
        };
        {
            let mut info = lock(&entry.info);
            if let Some(refused) = refuse(status::shown(&info.status)) {
                return Err(refused);
            }
            self.records.close(id, self.host.wall_ms())?;
            info.removed = true;
        }
        // Closed on purpose: its OSC 7577 records go with it.
        program::forget(&self.facts, id);
        self.cancel_retry(id);
        {
            let mut inner = self.lock();
            inner.entries.retain(|other| !Arc::ptr_eq(other, &entry));
            inner.streams.retain(|_, other| !Arc::ptr_eq(other, &entry));
        }
        entry.session.close_streams(&CloseReason::Killed);
        if entry.session.exit().is_none() {
            kill(&entry.session);
        }
        self.publish_removed(&entry.id);
        Ok(TerminalClosed { closed: true })
    }

    /// Ends the terminals whose records the workspace already forgot (a removed project, a vanished worktree):
    /// each tab is removed, a live program is killed and its streams close `killed`. Returns once the programs
    /// have exited or `wait` has passed: whether every program exited.
    pub fn discard(&self, ids: &[TerminalId], wait: ExitWait<'_>) -> bool {
        if ids.is_empty() {
            return true;
        }
        let ended: Vec<Arc<Entry>> = {
            let _life = lock(&self.lifecycle);
            for id in ids {
                self.cancel_retry(id);
            }
            let mut inner = self.lock();
            let mut ended = Vec::new();
            inner.entries.retain(|entry| {
                let gone = ids.contains(&entry.id);
                if gone {
                    ended.push(Arc::clone(entry));
                }
                !gone
            });
            inner
                .streams
                .retain(|_, other| !ended.iter().any(|entry| Arc::ptr_eq(other, entry)));
            ended
        };
        for entry in &ended {
            lock(&entry.info).removed = true;
            entry.session.close_streams(&CloseReason::Killed);
            if entry.session.exit().is_none() {
                kill(&entry.session);
            }
        }
        for id in ids {
            self.publish_removed(id);
        }
        let started = Instant::now();
        let start = wait.clock.map(|now| now());
        loop {
            let running =
                wait.held.is_some_and(|held| held()) || ended.iter().any(|entry| entry.session.exit().is_none());
            let elapsed = match (wait.clock, start) {
                (Some(now), Some(start)) => Duration::from_millis(now().saturating_sub(start)),
                _ => started.elapsed(),
            };
            if !running || elapsed >= wait.within {
                return !running;
            }
            thread::sleep(DISCARD_POLL);
        }
    }

    /// The record of `id` changed state while no program of this run backs it (a resume launch failed or was
    /// stopped, its retries were stopped): its `upsert` (of the ended tab, else of the record) says so.
    pub fn state_changed(&self, id: &TerminalId) {
        let Some(rec) = self.persisted(id) else {
            return;
        };
        let record = match self.find(id) {
            Ok(entry) => {
                let mut info = lock(&entry.info);
                // A running program's record shows its state when it ends; a closed tab shows nothing.
                if info.exit.is_none() || info.removed {
                    return;
                }
                info.state = Some(rec.state);
                record(&entry.id, &info, &self.facts)
            }
            Err(_) => dormant(&rec, &self.facts),
        };
        self.host.publish(&upsert(&record));
    }

    /// The tab of `id` is gone: its pasted files go with it, and subscribers hear of the removal.
    fn publish_removed(&self, id: &TerminalId) {
        self.forget_files(id);
        self.host.publish(&EventBody::Remove {
            kind: RecordKind::Terminal,
            id: id.to_string(),
        });
    }

    /// The daemon stops: every stream closes with `reason` and every terminal is hung up. With `lost` they come back with
    /// the next daemon, so what their programs reported stays.
    pub fn hang_up(&self, reason: &CloseReason) {
        let entries = {
            let _life = lock(&self.lifecycle);
            let mut inner = self.lock();
            inner.streams.clear();
            std::mem::take(&mut inner.entries)
        };
        for entry in &entries {
            lock(&entry.info).removed = true;
            if let Some(program) = entry.program.as_ref().filter(|_| *reason == CloseReason::Lost) {
                program.hold();
            }
            entry.session.close_streams(reason);
        }
        // Dropping the sessions hangs their programs up.
        drop(entries);
    }
}

/// Starts killing `session`'s program: the hangup now, the kill once the grace has passed.
fn kill(session: &Session) {
    session.kill(Instant::now());
}
