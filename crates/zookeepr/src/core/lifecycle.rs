//! Planned shutdowns (D10, PLAN §Autostart 5): `core.stop` ends every program; its terminals are `Lost` when they are to
//! come back (`Quit zookeepr`, `zookeepr core stop`), else `Stopped{user}`, no resume. `core.restart`, an accepted
//! `restart_if_idle` and SIGTERM end none, and what no holder keeps is `Lost` for the next daemon to resume; idle exit
//! has no live terminal by definition.
//!
//! Every path drains in one order ([`drain`]): close admission (new requests get `busy`, nothing more is
//! spawned), hand the terminals over to their PTY holders (not for `core.stop`: the programs keep running),
//! commit the final record states, hang up the PTYs (`core.stop` ends the holders too), flush state, and only then
//! write `clean_exit:true`. The final states are committed before the hang-up, so the exits the hang-up causes never
//! overwrite them (the terminal layer ignores exits once admission is closed).

use std::sync::{Mutex, PoisonError};

use zookeepr_proto::frame::CloseReason;
use zookeepr_proto::model::{TermState, TerminalRec};

use super::dispatch::StopKind;

/// The `stopped` reason of a `core.stop` that resumes nothing (`core stop --no-resume`).
pub const STOPPED_BY_USER: &str = "user";

/// The state a record takes when the daemon shuts down; `None` keeps it. A running record whose program a PTY
/// holder keeps (`held`: the holder still answered the handover) stays running through every shutdown but `core.stop`:
/// the next core adopts it.
pub fn final_state(kind: StopKind, state: &TermState, held: bool) -> Option<TermState> {
    let live = matches!(state, TermState::Running | TermState::Pending | TermState::Backoff);
    match kind {
        StopKind::Restart | StopKind::Signal | StopKind::Idle if held && *state == TermState::Running => None,
        StopKind::Stop { resume: false, .. } if live || *state == TermState::Lost => Some(TermState::Stopped {
            reason: STOPPED_BY_USER.to_owned(),
        }),
        _ if live => Some(TermState::Lost),
        _ => None,
    }
}

/// The `CLOSE` reason attach streams get when the daemon hangs its terminals up: `killed` for a `core.stop` that
/// resumes nothing, `lost` for every other shutdown (their terminals come back with the next daemon).
pub fn hang_up_reason(kind: StopKind) -> CloseReason {
    match kind {
        StopKind::Stop { resume: false, .. } => CloseReason::Killed,
        StopKind::Stop { resume: true, .. } | StopKind::Restart | StopKind::Signal | StopKind::Idle => {
            CloseReason::Lost
        }
    }
}

/// `(live terminals, pending)` of a record set: `running` records are live; `pending` and `backoff` are pending
/// work, and so are `lost` ones at the daemon start until the resume plan decided them. Both hold the daemon up and
/// are what `core.stop`/`core.restart` report.
pub fn load_of(records: &[TerminalRec]) -> (u32, u32) {
    let count = |want: fn(&TermState) -> bool| {
        u32::try_from(records.iter().filter(|rec| want(&rec.state)).count()).unwrap_or(u32::MAX)
    };
    (
        count(|state| *state == TermState::Running),
        count(|state| matches!(state, TermState::Pending | TermState::Backoff | TermState::Lost)),
    )
}

/// The IO of a drain.
pub trait Drain {
    /// From now on every request is answered `busy` and nothing is spawned.
    fn close_admission(&mut self);
    /// Hands every terminal over to its PTY holder (screens, pending input), so its program outlives this core.
    fn hand_over(&mut self);
    /// Commits [`final_state`] for every record, synchronously.
    fn commit_records(&mut self, kind: StopKind) -> Result<(), String>;
    /// Hangs up every PTY (closes the kill-on-close jobs on Windows).
    fn hang_up(&mut self);
    /// Flushes every debounced state write.
    fn flush(&mut self) -> Result<(), String>;
    /// Publishes `core.json` with `clean_exit:true`.
    fn mark_clean(&mut self) -> Result<(), String>;
}

/// Drains in the fixed order. A failed commit or flush still hangs up and flushes what it can, but leaves
/// `clean_exit:false`: the next start is then classified unclean instead of trusting state that is not on disk.
/// Returns the failures.
pub fn drain(io: &mut impl Drain, kind: StopKind) -> Vec<String> {
    io.close_admission();
    if !matches!(kind, StopKind::Stop { .. }) {
        io.hand_over();
    }
    let mut errors = Vec::new();
    errors.extend(io.commit_records(kind).err());
    io.hang_up();
    errors.extend(io.flush().err());
    if errors.is_empty() {
        errors.extend(io.mark_clean().err());
    }
    errors
}

/// A signal whose target may not exist yet (AC-CORE-19): SIGTERM is watched from before start-up, but the server
/// that drains exists only once start-up bound it. A signal that came first is kept and handed over by
/// [`Deferred::arm`]; later ones go straight to the target. So a TERM at any point of a daemon's life is the same
/// planned, resumable shutdown, never the default action that kills it.
#[derive(Debug)]
pub struct Deferred<T> {
    state: Mutex<(Option<T>, bool)>,
}

impl<T> Default for Deferred<T> {
    fn default() -> Self {
        Deferred {
            state: Mutex::new((None, false)),
        }
    }
}

impl<T> Deferred<T> {
    /// The signal came: `deliver` hands it to the target, or it is kept for [`Deferred::arm`].
    pub fn fire(&self, deliver: impl FnOnce(&T)) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match &state.0 {
            Some(target) => deliver(target),
            None => state.1 = true,
        }
    }

    /// The target exists: it takes a signal that came before (through `deliver`) and every later one.
    pub fn arm(&self, target: T, deliver: impl FnOnce(&T)) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if std::mem::take(&mut state.1) {
            deliver(&target);
        }
        state.0 = Some(target);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    const STOP: StopKind = StopKind::Stop {
        resume: false,
        for_good: false,
        removed: false,
    };
    /// `Quit zookeepr` and `core stop`.
    const STOP_RESUME: StopKind = StopKind::Stop {
        resume: true,
        for_good: true,
        removed: false,
    };
    const KINDS: [StopKind; 5] = [STOP, STOP_RESUME, StopKind::Restart, StopKind::Signal, StopKind::Idle];

    #[test]
    fn a_signal_before_its_target_is_kept_and_delivered_once() {
        // A TERM during start-up: kept, then delivered when the server exists.
        let early = Deferred::default();
        let got = Cell::new(Vec::new());
        let push = |v: &u8| {
            let mut all = got.take();
            all.push(*v);
            got.set(all);
        };
        early.fire(push);
        assert_eq!(got.take(), Vec::<u8>::new(), "nothing to deliver to yet");
        early.arm(7, push);
        assert_eq!(got.take(), [7], "delivered at arm");
        early.fire(push);
        assert_eq!(got.take(), [7], "later ones go straight to the target");
        // No signal before the target: arming delivers nothing.
        let quiet = Deferred::default();
        quiet.arm(3, push);
        assert_eq!(got.take(), Vec::<u8>::new());
        quiet.fire(push);
        assert_eq!(got.take(), [3]);
    }

    fn stopped(reason: &str) -> TermState {
        TermState::Stopped {
            reason: reason.to_owned(),
        }
    }

    #[test]
    fn hang_up_closes_streams_killed_only_when_nothing_comes_back() {
        assert_eq!(hang_up_reason(STOP), CloseReason::Killed);
        for kind in [STOP_RESUME, StopKind::Restart, StopKind::Signal, StopKind::Idle] {
            assert_eq!(hang_up_reason(kind), CloseReason::Lost, "{kind:?}");
        }
    }

    #[test]
    fn final_states_per_shutdown() {
        // AC-RESUME-39: what `Quit zookeepr` and `core stop` end is lost, as after a reboot.
        let user = Some(stopped(STOPPED_BY_USER));
        let table = [
            (TermState::Running, user.clone(), Some(TermState::Lost)),
            (TermState::Pending, user.clone(), Some(TermState::Lost)),
            (TermState::Backoff, user.clone(), Some(TermState::Lost)),
            (TermState::Lost, user, None),
            (TermState::Exited { code: Some(3) }, None, None),
            (stopped("safe_mode"), None, None),
        ];
        for (state, by_stop, by_others) in table {
            assert_eq!(final_state(STOP, &state, false), by_stop, "{state:?}");
            for kind in [STOP_RESUME, StopKind::Restart, StopKind::Signal, StopKind::Idle] {
                assert_eq!(final_state(kind, &state, false), by_others, "{kind:?} {state:?}");
            }
        }
    }

    #[test]
    fn held_running_records_stay_running_unless_the_user_stops() {
        assert_eq!(
            final_state(STOP, &TermState::Running, true),
            Some(stopped(STOPPED_BY_USER))
        );
        assert_eq!(
            final_state(STOP_RESUME, &TermState::Running, true),
            Some(TermState::Lost)
        );
        for kind in [StopKind::Restart, StopKind::Signal, StopKind::Idle] {
            assert_eq!(final_state(kind, &TermState::Running, true), None, "{kind:?}");
            assert_eq!(
                final_state(kind, &TermState::Pending, true),
                Some(TermState::Lost),
                "{kind:?}"
            );
            assert_eq!(
                final_state(kind, &TermState::Backoff, true),
                Some(TermState::Lost),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn load_counts_running_and_pending_records() {
        use zookeepr_proto::ids::TerminalId;
        use zookeepr_proto::model::{Creator, EnvPath, TermKind};
        let rec = |state: TermState| TerminalRec {
            input_left: None,
            id: TerminalId::from_u32(1),
            worktree: EnvPath("/w".to_owned()),
            kind: TermKind::Shell,
            argv: Vec::new(),
            start_cwd: EnvPath("/w".to_owned()),
            last_cwd: None,
            title_user: None,
            size: (80, 24),
            state,
            status: Default::default(),
            created_by: Creator::App,
            pid_start: None,
            retry: None,
            session_ambiguous: false,
            quiet: false,
            unread_hold: false,
            typed_agent: None,
            pinned: false,
            pinned_here: false,
            program: None,
            folders: Default::default(),
            style: Default::default(),
        };
        let records = [
            rec(TermState::Running),
            rec(TermState::Running),
            rec(TermState::Pending),
            rec(TermState::Backoff),
            rec(TermState::Lost),
            rec(TermState::Exited { code: Some(0) }),
            rec(stopped("user")),
        ];
        assert_eq!(load_of(&records), (2, 3));
        assert_eq!(load_of(&[]), (0, 0));
    }

    /// Fake drain IO with fake PTYs: records the order and what a request would get at each point.
    struct Fake {
        log: Vec<String>,
        admitting: bool,
        ptys: Vec<&'static str>,
        fail_commit: bool,
        fail_flush: bool,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                log: Vec::new(),
                admitting: true,
                ptys: vec!["pty-1", "pty-2"],
                fail_commit: false,
                fail_flush: false,
            }
        }

        /// A request arriving now: refused once admission is closed, else it spawns a PTY.
        fn request(&mut self) -> &'static str {
            if self.admitting {
                self.ptys.push("pty-new");
                "spawned"
            } else {
                "busy"
            }
        }
    }

    impl Drain for Fake {
        fn close_admission(&mut self) {
            self.admitting = false;
            self.log.push("close admission".to_owned());
        }
        fn hand_over(&mut self) {
            let reply = self.request();
            self.log.push(format!("hand over {} ({reply})", self.ptys.join(",")));
        }
        fn commit_records(&mut self, kind: StopKind) -> Result<(), String> {
            let reply = self.request();
            self.log.push(format!("commit {kind:?} ({reply})"));
            if self.fail_commit {
                Err("commit failed".to_owned())
            } else {
                Ok(())
            }
        }
        fn hang_up(&mut self) {
            let reply = self.request();
            self.log.push(format!("hang up {} ({reply})", self.ptys.join(",")));
            self.ptys.clear();
        }
        fn flush(&mut self) -> Result<(), String> {
            self.log.push(format!("flush (ptys left {})", self.ptys.len()));
            if self.fail_flush {
                Err("flush failed".to_owned())
            } else {
                Ok(())
            }
        }
        fn mark_clean(&mut self) -> Result<(), String> {
            let reply = self.request();
            self.log
                .push(format!("clean_exit (ptys left {}, {reply})", self.ptys.len()));
            Ok(())
        }
    }

    #[test]
    fn drain_closes_admission_first() {
        // AC-CORE-20.
        for kind in KINDS {
            let mut io = Fake::new();
            assert!(drain(&mut io, kind).is_empty());
            let mut want = vec!["close admission".to_owned()];
            if !matches!(kind, StopKind::Stop { .. }) {
                want.push("hand over pty-1,pty-2 (busy)".to_owned());
            }
            want.extend([
                format!("commit {kind:?} (busy)"),
                "hang up pty-1,pty-2 (busy)".to_owned(),
                "flush (ptys left 0)".to_owned(),
                "clean_exit (ptys left 0, busy)".to_owned(),
            ]);
            assert_eq!(io.log, want);
        }
    }

    #[test]
    fn failed_flush_never_marks_clean() {
        for (fail_commit, fail_flush, want) in [
            (true, false, vec!["commit failed"]),
            (false, true, vec!["flush failed"]),
            (true, true, vec!["commit failed", "flush failed"]),
        ] {
            let mut io = Fake::new();
            io.fail_commit = fail_commit;
            io.fail_flush = fail_flush;
            assert_eq!(drain(&mut io, STOP), want);
            assert_eq!(io.log.len(), 4, "{:?}", io.log);
            assert!(
                io.log[2].starts_with("hang up"),
                "PTYs are hung up even after a failed commit"
            );
            assert!(io.ptys.is_empty());
        }
    }
}
