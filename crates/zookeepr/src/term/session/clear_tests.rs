use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::{InputRejected, Settings};
use zookeepr_vt::Hooks;

use super::*;
use crate::ipc::holder::link::tests::held_terminal;
use crate::pty::Exit;
use crate::term::{Sink, VtEvent};

struct Deaf;

impl Sink for Deaf {
    fn input_rejected(&self, _: InputRejected) {}
    fn exited(&self, _: &TerminalId, _: Exit) {}
    fn event(&self, _: &TerminalId, _: VtEvent) {}
    fn flush_at(&self, _: &TerminalId, _: Instant) {}
}

/// AC-VT-35: a terminal opened before an update, in a holder that does not know of clearing, is cleared as any other: only a
/// console has something to be told.
#[test]
fn a_terminal_of_an_older_holder_is_cleared_too() {
    let id = TerminalId::from_u32(1);
    let (mut held, _sockets) = held_terminal(id.as_str());
    held.tail = b"$ ls\r\na\r\nb\r\n\x1b]133;A\x07$ \x1b]133;B\x07git".to_vec();
    let limits = Settings::default().scrollback;
    let quiet = Arc::new(AtomicBool::new(false));
    let session = Session::adopt(id, held, limits, Hooks::new(), Arc::new(Deaf), quiet, false).unwrap();
    assert_eq!(session.vt().read_text(9).unwrap(), "$ ls\na\nb\n$ git");
    session.clear(Drawer::Other).unwrap();
    assert_eq!(session.vt().read_text(9).unwrap(), "$ git");
}
