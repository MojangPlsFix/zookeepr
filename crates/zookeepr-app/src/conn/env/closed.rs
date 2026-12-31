//! The closed tabs of an environment's core: `terminal.closed` and `terminal.reopen`.

use serde_json::{Value, json};
use zookeepr_proto::closed::{ClosedTab, TERMINAL_CLOSED, TERMINAL_REOPEN, TerminalReopen};
use zookeepr_proto::ids::TerminalId;

use super::{EnvConn, Pending, Update};

impl EnvConn {
    /// `terminal.closed`; the answer comes as [`Update::ClosedTabs`].
    pub fn closed_tabs(&mut self) -> bool {
        self.live_request(TERMINAL_CLOSED, json!({}), Pending::ClosedTabs)
    }

    /// `terminal.reopen` of the closed tab `id`, the last closed one without, at `grid` (cols, rows); answered like
    /// `terminal.new` for the request id returned, `None` when nothing was sent.
    pub fn reopen_tab(&mut self, id: Option<TerminalId>, grid: Option<(u16, u16)>) -> Option<u64> {
        let params = TerminalReopen {
            id,
            focus: false,
            cols: grid.map(|grid| grid.0),
            rows: grid.map(|grid| grid.1),
        };
        let request = self.next_id;
        self.live_request(TERMINAL_REOPEN, json!(params), Pending::TerminalNew { request })
            .then_some(request)
    }

    pub(super) fn closed_listed(&mut self, value: Value) -> Vec<Update> {
        match self.read::<Vec<ClosedTab>>(value) {
            Ok(mut tabs) => {
                // What the user took off the list comes back with its `Undo`.
                tabs.retain(|tab| !tab.off_list);
                vec![Update::ClosedTabs(tabs)]
            }
            Err(_) => Vec::new(),
        }
    }
}
