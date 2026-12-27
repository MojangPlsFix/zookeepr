//! `Quit zookeepr` at one environment's core, and a stop that came from elsewhere.

use serde_json::json;
use zookeepr_proto::mgmt::{CORE_STATUS, CORE_STOP, CoreStopParams};
use zookeepr_proto::msg::{TERMINAL_JOBS, TERMINAL_LIST, TerminalInfo};
use zookeepr_proto::terminal::TERMINAL_DETACHED;

use super::{EnvConn, Pending, Update, params};
use crate::vm::close::StopResult;

impl EnvConn {
    /// `terminal.detached` and `terminal.list` before quitting: the last answer ends in [`Update::QuitChecked`]. Until the
    /// core has told both, [`EnvConn::programs`] knows none.
    pub fn check_quit(&mut self) -> bool {
        self.reads_programs = true;
        // An older core tells of none of it, as of no jobs.
        let tells = self.has_feature(TERMINAL_JOBS);
        self.detached = (!tells).then(Vec::new);
        if tells {
            self.live_request(TERMINAL_DETACHED, json!({}), Pending::Detached);
        }
        self.live_request(TERMINAL_LIST, json!({}), Pending::QuitCheck)
    }

    /// The terminals with what runs in them, and the names of what runs outside them; `None` while the core has not told it,
    /// or not since it was asked.
    pub fn programs(&self) -> Option<(&[TerminalInfo], &[String])> {
        let told = self.terminals_listed && !self.reads_programs;
        Some((&self.terminals, self.detached.as_deref().filter(|_| told)?))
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

    /// Has a core that a login over the network started stop everything, to come back at once in one that this app starts
    /// (`vm/network_login.rs`). Only for the user's click. A `core.restart` would keep the terminals, and with them what
    /// they lack.
    pub fn restart_here(&mut self) -> bool {
        if self.on_server() || self.moving {
            return false;
        }
        let stop = CoreStopParams {
            resume: true,
            for_good: true,
            removed: false,
        };
        self.moving = self.request(CORE_STOP, params(stop), Pending::RestartHere);
        self.moving
    }

    /// Another app or `zookeepr core stop` ended everything here on purpose: this one does not start it again. Where it was
    /// asked for the same, it is done.
    pub(super) fn stopped_elsewhere(&mut self, removed: bool) -> Vec<Update> {
        if self.moving {
            return Vec::new();
        }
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
