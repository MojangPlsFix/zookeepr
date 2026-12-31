//! The input of one terminal on its way to the PTY.

use std::sync::{Arc, mpsc};

use super::Holder;
use crate::core::holder_proto as proto;

/// Terminal `id`'s input as the PTY writer takes it: asking for the next item means the previous one was written
/// whole, which the controller hears as `written`.
pub(super) struct Acked {
    pub(super) holder: Arc<Holder>,
    pub(super) id: u32,
    pub(super) queued: mpsc::Receiver<Vec<u8>>,
    pub(super) written: bool,
}

impl Iterator for Acked {
    type Item = Vec<u8>;

    fn next(&mut self) -> Option<Vec<u8>> {
        if std::mem::take(&mut self.written)
            && let Some(ctl) = &self.holder.lock().ctl
        {
            // Also while the controller leaves: its handover waits for its input to be written.
            ctl.out.push(proto::frame(proto::WRITTEN, self.id, &[]));
        }
        let item = self.queued.recv().ok()?;
        self.written = true;
        Some(item)
    }
}
