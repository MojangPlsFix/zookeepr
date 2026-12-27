//! The daemon's reaction to a PTY holder that ends under it (PLAN §PTY holder): its terminals' records become lost,
//! then their sessions end, then auto-resume plans them as at a start (D41). Whether the loss is an error is known only
//! later ([`crate::core::ending`]).

use std::sync::Arc;
use std::time::{Duration, Instant};

use zookeepr_proto::errors::Raw;

use super::{Server, Shared};
use crate::core::ending::{self as rules, Loss, SETTLE_MS};
use crate::ipc::ending;
use crate::ipc::holder::link::{Events, Lost};
use crate::ipc::hub::Deadline;

struct HolderEvents(Arc<Shared>);

impl Events for HolderEvents {
    /// Nothing is started or noted while the system stops: the records say `lost`, which the next start resumes.
    fn lost(&self, lost: &Lost) -> bool {
        self.0.terminals.mark_lost(&lost.names);
        if ending::ending() {
            tracing::info!("the computer or the login ends, the PTY holder with it: no error, and nothing resumes now");
            return false;
        }
        self.0.note_loss(lost);
        true
    }

    fn resume(&self) {
        self.0.resumer.lost(&self.0);
    }
}

impl Shared {
    /// Notes a loss in `core.json`, where the next start finds it, and has it judged once the core outlived it.
    fn note_loss(&self, lost: &Lost) {
        let mut raw = Raw::at(module_path!(), Some(file!()), Some(line!()));
        raw.field("message", "PTY holder lost".to_owned());
        raw.field("ended", lost.ended.clone());
        let (Some(core), Some(error)) = (&self.core_file, crate::errors::prepare(&raw, lost.at_ms)) else {
            return;
        };
        let loss = Loss {
            error,
            session: ending::session(),
            unit: lost.unit.clone(),
        };
        if let Err(err) = core.update(|record| rules::note(&mut record.rest, &loss).map_err(|err| err.to_string())) {
            tracing::warn!(%err, "cannot note the lost PTY holder");
        }
        self.hub
            .arm(Deadline::Loss, Instant::now() + Duration::from_millis(SETTLE_MS));
    }

    /// The core outlived its lost holders: they are errors, unless the system ends after all or their login did.
    pub(super) fn settle_losses(&self) {
        let Some(core) = &self.core_file else { return };
        let mut losses = Vec::new();
        let taken = core.update(|record| {
            losses = rules::take(&mut record.rest);
            Ok(())
        });
        if let Err(err) = taken {
            tracing::warn!(%err, "cannot forget a lost PTY holder");
        }
        if ending::ending() {
            tracing::info!("the computer or the login ends, as the lost PTY holder did: no error");
        } else {
            ending::judge(losses);
        }
    }
}

impl Server {
    /// What the PTY holders tell this daemon.
    pub fn holder_events(&self) -> Arc<dyn Events> {
        Arc::new(HolderEvents(Arc::clone(&self.shared)))
    }
}
