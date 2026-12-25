//! "Quit and stop all terminals" at one environment's core, asked for by this app or by another one.
//!
//! A server may be away without anybody noticing. So it is asked for a sign of life first, and only a server that gives
//! one is sent the stop: one that stays silent has not got it, and what runs there goes on. The stop itself holds only for
//! a moment after that sign, so that one the network kept does not end everything when the user has long decided to stay.

use serde_json::{Value, json};
use zookeepr_proto::mgmt::{CORE_STATUS, CORE_STOP, CoreStopParams};

use super::{EnvConn, Pending, Update};
use crate::vm::close::{NOT_SENT, SERVER_ANSWERS, StopResult};

impl EnvConn {
    /// Asks the core to stop every terminal, to come back at the next start ([`EnvConn::resumes_stopped`]), and to exit;
    /// how that ended comes as [`Update::Stopped`]. False when nothing could be sent.
    pub fn stop_core(&mut self) -> bool {
        if self.on_server() {
            self.request(CORE_STATUS, json!({}), Pending::StopAsk)
        } else {
            self.send_stop(None)
        }
    }

    fn send_stop(&mut self, fresh_ms: Option<u64>) -> bool {
        let params = CoreStopParams {
            resume: true,
            for_good: true,
            removed: false,
            fresh_ms,
        };
        let params = serde_json::to_value(params).unwrap_or(Value::Null);
        self.request(CORE_STOP, params, Pending::Stop)
    }

    /// The server gave its sign of life.
    pub(super) fn answers_stop(&mut self) -> Vec<Update> {
        let fresh = u64::try_from(SERVER_ANSWERS.as_millis()).ok();
        if self.send_stop(fresh) {
            Vec::new()
        } else {
            vec![Update::Stopped(StopResult::Failed(NOT_SENT.to_owned()))]
        }
    }

    /// Nobody waits for the server any more: what is known of it. A stop that was not sent yet never is.
    pub fn give_up_stop(&mut self) -> StopResult {
        self.pending.retain(|_, pending| *pending != Pending::StopAsk);
        if self.pending.values().any(|pending| *pending == Pending::Stop) {
            StopResult::Unconfirmed
        } else {
            StopResult::Silent
        }
    }

    /// Another app ended everything here for good: this one does not start it again. Where it was asked for the same, it
    /// is done.
    pub(super) fn stopped_elsewhere(&mut self, removed: bool) -> Vec<Update> {
        let asked = |pending: &Pending| matches!(pending, Pending::Stop | Pending::StopAsk);
        if !self.pending.values().any(asked) {
            self.state.stop_elsewhere(removed);
            // No other app shows anything of it any more.
            self.taken = None;
            return Vec::new();
        }
        self.pending.retain(|_, pending| !asked(pending));
        vec![Update::Stopped(StopResult::Stopped)]
    }
}
