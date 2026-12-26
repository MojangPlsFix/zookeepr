//! `Quit zookeepr` at one environment's core, and a stop that came from elsewhere.

use serde_json::json;
use zookeepr_proto::mgmt::{CORE_STOP, CoreStopParams};
use zookeepr_proto::msg::TERMINAL_LIST;

use super::{EnvConn, Pending, Update, params};
use crate::vm::close::StopResult;

impl EnvConn {
    /// `terminal.list` before quitting: the answer refreshes which programs run and ends in [`Update::QuitChecked`].
    pub fn check_quit(&mut self) -> bool {
        self.live_request(TERMINAL_LIST, json!({}), Pending::QuitCheck)
    }

    /// Asks the core to stop every terminal, to come back at the next start ([`EnvConn::resumes_stopped`]), and to exit;
    /// how that ended comes as [`Update::Stopped`]. False when nothing could be sent.
    pub fn stop_core(&mut self) -> bool {
        let stop = CoreStopParams {
            resume: true,
            for_good: true,
            removed: false,
        };
        self.request(CORE_STOP, params(stop), Pending::Stop)
    }

    /// Another app or `zookeepr core stop` ended everything here on purpose: this one does not start it again. Where it was
    /// asked for the same, it is done.
    pub(super) fn stopped_elsewhere(&mut self, removed: bool) -> Vec<Update> {
        if !self.pending.values().any(|pending| *pending == Pending::Stop) {
            self.state.stop_elsewhere(removed);
            // No other app shows anything of it any more.
            self.taken = None;
            return Vec::new();
        }
        self.pending.retain(|_, pending| *pending != Pending::Stop);
        vec![Update::Stopped(StopResult::Stopped)]
    }
}
