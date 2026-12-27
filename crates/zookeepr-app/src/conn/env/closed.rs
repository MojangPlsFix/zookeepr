//! The closed tabs of an environment's core: `terminal.closed` and `terminal.reopen`.

use serde_json::{Value, json};
use zookeepr_proto::closed::{ClosedTab, TERMINAL_CLOSED, TERMINAL_REOPEN, TerminalReopen};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::TerminalInfo;

use super::{EnvConn, Pending, Update};

impl EnvConn {
    /// `terminal.closed`; the answer comes as [`Update::ClosedTabs`].
    pub fn closed_tabs(&mut self) -> bool {
        self.live_request(TERMINAL_CLOSED, json!({}), Pending::ClosedTabs)
    }

    /// `terminal.reopen` of the closed tab `id`, the last closed one without, at `grid` (cols, rows). The tab the answer
    /// names is shown ([`Update::Reopened`]).
    pub fn reopen_tab(&mut self, id: Option<TerminalId>, grid: Option<(u16, u16)>) -> bool {
        let params = TerminalReopen {
            id,
            focus: false,
            cols: grid.map(|grid| grid.0),
            rows: grid.map(|grid| grid.1),
        };
        self.live_request(TERMINAL_REOPEN, json!(params), Pending::Reopen)
    }

    pub(super) fn closed_listed(&mut self, value: Value) -> Vec<Update> {
        match self.read::<Vec<ClosedTab>>(value) {
            Ok(tabs) => vec![Update::ClosedTabs(tabs)],
            Err(_) => Vec::new(),
        }
    }

    pub(super) fn reopened(&mut self, value: Value) -> Vec<Update> {
        match self.read::<TerminalInfo>(value) {
            Ok(info) => {
                let terminal = info.id.clone();
                self.upsert_terminal(info);
                vec![Update::Terminals, Update::Reopened(terminal)]
            }
            Err(_) => Vec::new(),
        }
    }
}
