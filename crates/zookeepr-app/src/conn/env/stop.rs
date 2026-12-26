//! `Quit zookeepr` at one environment's core, and a stop that came from elsewhere.

use serde_json::json;
use zookeepr_proto::mgmt::{CORE_STATUS, CORE_STOP, CoreStopParams};
use zookeepr_proto::msg::{TERMINAL_LIST, TerminalInfo};

use super::{EnvConn, Pending, Update, params};
use crate::vm::close::StopResult;

impl EnvConn {
    /// `terminal.list` before quitting: the answer refreshes which programs run and ends in [`Update::QuitChecked`]. Until
    /// the core has told, [`EnvConn::programs`] knows none.
    pub fn check_quit(&mut self) -> bool {
        self.reads_programs = true;
        self.live_request(TERMINAL_LIST, json!({}), Pending::QuitCheck)
    }

    /// The terminals with what runs in them; `None` while the core has not told it, or not since it was asked.
    pub fn programs(&self) -> Option<&[TerminalInfo]> {
        (self.terminals_listed && !self.reads_programs).then_some(&self.terminals)
    }

    /// Has the core stop every terminal, to come back at the next start ([`EnvConn::resumes_stopped`]), and exit; how that
    /// ended comes as [`Update::Stopped`]. False when nothing could be sent. The core first has to answer a `core.status`: a
    /// stop that waits at one that hangs could not be taken back, and would end everything once that one goes on.
    pub fn stop_core(&mut self) -> bool {
        self.request(CORE_STATUS, json!({}), Pending::StopReady)
    }

    /// The core answers: now the stop.
    pub(super) fn send_stop(&mut self) -> Vec<Update> {
        let stop = CoreStopParams {
            resume: true,
            for_good: true,
            removed: false,
        };
        if self.request(CORE_STOP, params(stop), Pending::Stop) {
            Vec::new()
        } else {
            vec![Update::Stopped(StopResult::Unreachable)]
        }
    }

    /// The user stays: a core that did not answer yet is not stopped when it does.
    pub fn withdraw_stop(&mut self) {
        self.pending.retain(|_, pending| *pending != Pending::StopReady);
    }

    /// Another app or `zookeepr core stop` ended everything here on purpose: this one does not start it again. Where it was
    /// asked for the same, it is done.
    pub(super) fn stopped_elsewhere(&mut self, removed: bool) -> Vec<Update> {
        let ours = |pending: &Pending| matches!(pending, Pending::StopReady | Pending::Stop);
        if !self.pending.values().any(ours) {
            self.state.stop_elsewhere(removed);
            // No other app shows anything of it any more.
            self.taken = None;
            return Vec::new();
        }
        self.pending.retain(|_, pending| !ours(pending));
        vec![Update::Stopped(StopResult::Stopped)]
    }
}
