//! Unit tests of the adoption of held terminals: what a failed one leaves behind.

use zookeepr_proto::model::Word;

use super::*;
use crate::ipc::holder::link::tests::{held_terminal, with_failing_start};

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
