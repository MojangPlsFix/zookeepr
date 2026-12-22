//! Unit tests of the adoption of held terminals: what a failed one leaves behind.

use zookeepr_proto::model::Word;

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
        with_failing_start("pty-r-", || {
            f.terms.adopt(held, &Settings::default(), None, false);
        });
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

/// An adoption that fails (here: its delivery thread cannot start) leaves no record `running` without a session:
/// it is `lost`, which the start's auto-resume plans, and its turn is over.
#[test]
fn a_failed_adoption_leaves_the_terminal_lost() {
    let mut rec = earlier(7, TermKind::Shell, &["sh"], TermState::Running);
    rec.status.word = Some(Word::Working);
    let f = fixture(vec![rec], None);
    let (held, _sockets) = held_terminal(TerminalId::from_u32(7).as_str());
    with_failing_start("pty-r-", || {
        f.terms.adopt(held, &Settings::default(), None, false);
    });
    let stored = f.book.terminals().remove(0);
    assert!(!f.terms.is_live(&stored.id));
    assert_eq!(stored.state, TermState::Lost);
    assert_eq!(stored.status.word, None, "no turn runs without a program");
}
