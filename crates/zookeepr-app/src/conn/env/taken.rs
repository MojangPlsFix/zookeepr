//! A terminal that another app shows now: a core shows each in one window at its size, the one that asked last. The app it
//! was taken from says so and takes it back only when the user wants it, or two apps would take it from each other.

use zookeepr_proto::frame::CloseReason;

use super::EnvConn;
use crate::vm::conn_state::Banner;

impl EnvConn {
    /// The core ended the stream of `terminal` for `reason`.
    pub(super) fn stream_closed(&mut self, terminal: &str, reason: Option<&CloseReason>) {
        let visible = self.plan.visible() == Some(terminal);
        self.plan.forget(terminal);
        if visible && reason == Some(&CloseReason::Superseded) {
            self.taken = Some(terminal.to_owned());
        }
    }

    /// Whether another app took `terminal` while it was the visible tab here, and the user did not take it back.
    pub fn is_taken(&self, terminal: &str) -> bool {
        self.taken.as_deref() == Some(terminal)
    }

    /// What is said over the visible tab `terminal`: that another app shows it, or what [`EnvConn::banner`] says at `now`.
    pub fn banner_over(&self, terminal: Option<&str>, now: u64) -> Option<Banner> {
        if self.state.accepts_input() && terminal.is_some_and(|id| self.is_taken(id)) {
            return Some(Banner::Taken {
                computer: self.on_server(),
            });
        }
        self.banner(now)
    }
}
