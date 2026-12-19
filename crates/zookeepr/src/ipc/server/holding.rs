//! The daemon's reaction to a PTY holder that dies under it (PLAN §PTY holder): its terminals' records become lost,
//! then their sessions end, then auto-resume plans them as at a start (D41).

use std::sync::Arc;

use super::{Server, Shared};
use crate::ipc::holder::link::Events;

struct HolderEvents(Arc<Shared>);

impl Events for HolderEvents {
    fn lost(&self, names: &[String]) {
        self.0.terminals.mark_lost(names);
    }

    fn resume(&self) {
        self.0.resumer.lost(&self.0);
    }
}

impl Server {
    /// What the PTY holders tell this daemon.
    pub fn holder_events(&self) -> Arc<dyn Events> {
        Arc::new(HolderEvents(Arc::clone(&self.shared)))
    }
}
