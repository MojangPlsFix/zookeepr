//! Unit tests of the adoption of held terminals: what a failed one leaves behind.

use super::*;
use crate::ipc::holder::link::tests::{held_terminal, report_exit, welcomed_terminal, with_failing_start};

/// An adoption that fails after the holder said how the program ended, in its welcome or in a frame right after it,
/// records that end: nothing was lost, so nothing resumes a shell the user exited.
#[test]
fn a_failed_adoption_applies_the_end_the_holder_reported() {
    for welcomed in [true, false] {
        let rec = earlier(7, TermKind::Shell, &["sh"], TermState::Running);
        let f = fixture(vec![rec], None);
        let (held, _sockets) = welcomed_terminal(TerminalId::from_u32(7).as_str(), welcomed.then_some(3));
        if !welcomed {
            report_exit(&held, 3);
        }
        with_failing_start("pty-r-", || f.terms.adopt(held, &Settings::default(), None, false))
            .expect("nothing runs to adopt");
        let stored = f.book.terminals().remove(0);
        assert!(!f.terms.is_live(&stored.id));
        assert_eq!(
            stored.state,
            TermState::Exited { code: Some(3) },
            "welcomed: {welcomed}"
        );
        assert_eq!(f.terms.running.load(Ordering::Acquire), 0);
    }
}

/// An adoption that fails (here: its delivery thread cannot start) while the program runs stops the start: the
/// record stays `running` for the next start to adopt it, and is never `lost`, which auto-resume would run again.
#[test]
fn a_failed_adoption_of_a_running_program_stops_the_start() {
    let rec = earlier(7, TermKind::Shell, &["sh"], TermState::Running);
    let f = fixture(vec![rec], None);
    let (held, _sockets) = held_terminal(TerminalId::from_u32(7).as_str());
    let adopted = with_failing_start("pty-r-", || f.terms.adopt(held, &Settings::default(), None, false));
    assert!(adopted.is_err());
    let stored = f.book.terminals().remove(0);
    assert!(!f.terms.is_live(&stored.id));
    assert_eq!(stored.state, TermState::Running);
}

/// A record without its run's identity (an earlier Windows build kept none) takes the running program's at the
/// adoption, so what that program reports can resume it after a loss. One that has it, or whose program ended,
/// keeps what it has.
#[test]
fn an_adoption_records_the_running_programs_identity() {
    let me = std::process::id();
    let identity = program::run(me);
    assert!(identity.is_some());
    for (stored, ended, want) in [
        (None, false, identity),
        (Some((1, 2)), false, Some((1, 2))),
        (None, true, None),
    ] {
        let mut rec = earlier(7, TermKind::Shell, &["sh"], TermState::Running);
        rec.pid_start = stored;
        let f = fixture(vec![rec], None);
        let (mut held, _sockets) = welcomed_terminal(TerminalId::from_u32(7).as_str(), ended.then_some(0));
        held.pid = me;
        f.terms.adopt(held, &Settings::default(), None, false).expect("adopted");
        assert_eq!(
            f.book.terminals().remove(0).pid_start,
            want,
            "{stored:?} ended: {ended}"
        );
    }
}
