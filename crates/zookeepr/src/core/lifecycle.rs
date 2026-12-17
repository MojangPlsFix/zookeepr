//! Planned shutdowns (D10, PLAN §Autostart 5): `core.stop` (terminals `Stopped{user}`, no resume), and the
//! resumable ones — `core.restart`, an accepted `restart_if_idle`, SIGTERM — which leave terminals `Lost` for the
//! next daemon to resume; idle exit has no live terminal by definition.
//!
//! Every path drains in one order ([`drain`]): close admission (new requests get `busy`, nothing more is
//! spawned), commit the final record states, hang up the PTYs, flush state, and only then write
//! `clean_exit:true`. The final states are committed before the hang-up, so the exits the hang-up causes never
//! overwrite them (the terminal layer ignores exits once admission is closed).

use zookeepr_proto::frame::CloseReason;
use zookeepr_proto::model::{TermState, TerminalRec};

use super::dispatch::StopKind;

/// The `stopped` reason of a user's `core.stop`.
pub const STOPPED_BY_USER: &str = "user";

/// The state a record takes when the daemon shuts down; `None` keeps it.
pub fn final_state(kind: StopKind, state: &TermState) -> Option<TermState> {
    let live = matches!(state, TermState::Running | TermState::Pending | TermState::Backoff);
    match kind {
        StopKind::Stop if live || *state == TermState::Lost => Some(TermState::Stopped {
            reason: STOPPED_BY_USER.to_owned(),
        }),
        StopKind::Restart | StopKind::Signal | StopKind::Idle if live => Some(TermState::Lost),
        StopKind::Stop | StopKind::Restart | StopKind::Signal | StopKind::Idle => None,
    }
}

/// The `CLOSE` reason attach streams get when the daemon hangs its terminals up: `killed` for the user's
/// `core.stop`, `lost` for the resumable shutdowns (their terminals come back with the next daemon).
pub fn hang_up_reason(kind: StopKind) -> CloseReason {
    match kind {
        StopKind::Stop => CloseReason::Killed,
        StopKind::Restart | StopKind::Signal | StopKind::Idle => CloseReason::Lost,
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
    let mut errors = Vec::new();
    errors.extend(io.commit_records(kind).err());
    io.hang_up();
    errors.extend(io.flush().err());
    if errors.is_empty() {
        errors.extend(io.mark_clean().err());
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [StopKind; 4] = [StopKind::Stop, StopKind::Restart, StopKind::Signal, StopKind::Idle];

    fn stopped(reason: &str) -> TermState {
        TermState::Stopped {
            reason: reason.to_owned(),
        }
    }

    #[test]
    fn hang_up_closes_streams_killed_only_for_core_stop() {
        assert_eq!(hang_up_reason(StopKind::Stop), CloseReason::Killed);
        for kind in [StopKind::Restart, StopKind::Signal, StopKind::Idle] {
            assert_eq!(hang_up_reason(kind), CloseReason::Lost, "{kind:?}");
        }
    }

    #[test]
    fn final_states_per_shutdown() {
        let user = Some(stopped(STOPPED_BY_USER));
        let table = [
            (
                TermState::Running,
                [
                    user.clone(),
                    Some(TermState::Lost),
                    Some(TermState::Lost),
                    Some(TermState::Lost),
                ],
            ),
            (
                TermState::Pending,
                [
                    user.clone(),
                    Some(TermState::Lost),
                    Some(TermState::Lost),
                    Some(TermState::Lost),
                ],
            ),
            (
                TermState::Backoff,
                [
                    user.clone(),
                    Some(TermState::Lost),
                    Some(TermState::Lost),
                    Some(TermState::Lost),
                ],
            ),
            (TermState::Lost, [user, None, None, None]),
            (TermState::Exited { code: Some(3) }, [None, None, None, None]),
            (stopped("safe_mode"), [None, None, None, None]),
        ];
        for (state, wants) in table {
            for (kind, want) in KINDS.into_iter().zip(wants) {
                assert_eq!(final_state(kind, &state), want, "{kind:?} {state:?}");
            }
        }
    }

    #[test]
    fn load_counts_running_and_pending_records() {
        use zookeepr_proto::ids::TerminalId;
        use zookeepr_proto::model::{Creator, EnvPath, TermKind};
        let rec = |state: TermState| TerminalRec {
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
            assert_eq!(
                io.log,
                vec![
                    "close admission".to_owned(),
                    format!("commit {kind:?} (busy)"),
                    "hang up pty-1,pty-2 (busy)".to_owned(),
                    "flush (ptys left 0)".to_owned(),
                    "clean_exit (ptys left 0, busy)".to_owned(),
                ]
            );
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
            assert_eq!(drain(&mut io, StopKind::Stop), want);
            assert_eq!(io.log.len(), 4, "{:?}", io.log);
            assert!(
                io.log[2].starts_with("hang up"),
                "PTYs are hung up even after a failed commit"
            );
            assert!(io.ptys.is_empty());
        }
    }
}
