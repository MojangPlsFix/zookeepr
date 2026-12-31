//! What a `core` event says of the core itself: its banner state and the terminals it is to resume.

use serde_json::json;
use zookeepr_proto::handshake::Persistence;
use zookeepr_proto::model::TermState;
use zookeepr_proto::msg::{CoreEvent, TERMINAL_LIST};

use super::{EnvConn, Pending};

impl EnvConn {
    /// A `core` banner state: persistence, warnings, safe mode and the terminals waiting to resume. When that
    /// set moves, the records are read again (`relist`) (a terminal that left it is running, exited or `stopped`); true
    /// when the cached ones were marked resuming meanwhile.
    pub(super) fn apply_core(&mut self, core: &CoreEvent, relist: bool) -> bool {
        self.state.set_degraded(core.persistence != Persistence::Durable);
        self.state.set_warnings(&core.warnings);
        self.state.set_safe_mode(core.safe_mode);
        if self.resuming == core.resuming {
            return false;
        }
        self.resuming.clone_from(&core.resuming);
        if relist {
            self.request(TERMINAL_LIST, json!({}), Pending::TerminalList);
        }
        self.mark_resuming()
    }

    /// The terminals the core says wait to resume show their state as `pending` until the list says more.
    pub(super) fn mark_resuming(&mut self) -> bool {
        let mut marked = false;
        for t in self.terminals.iter_mut().filter(|t| !t.running) {
            if self.resuming.contains(&t.id) && !crate::vm::resume::resuming(t.state.as_ref()) {
                t.state = Some(TermState::Pending);
                marked = true;
            }
        }
        marked
    }
}
