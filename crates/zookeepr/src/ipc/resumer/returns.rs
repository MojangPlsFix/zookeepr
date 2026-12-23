//! What a resume finds on this system for an agent that still runs ([`crate::resume::returns`]).

use std::io::ErrorKind;

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::TerminalRec;

use super::Real;
use crate::agent::harness::Harness;
use crate::ipc::server::Shared;
use crate::resume::plan::{Reported, World};
use crate::resume::returns;

/// Whether the session file of `id`, started in `cwd`, is there; `None` when zookeepr cannot tell.
pub(super) fn on_disk(shared: &Shared, harness: Harness, cwd: &str, id: &str) -> Option<bool> {
    let file = shared.setup.transcript(harness, cwd, id)?;
    match file.metadata() {
        Ok(metadata) => Some(metadata.is_file()),
        Err(err) if err.kind() == ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

/// [`Real`], where the program that reported a record runs.
struct Running<'a>(Real<'a>);

impl World for Running<'_> {
    fn is_dir(&self, path: &str) -> bool {
        self.0.is_dir(path)
    }
    fn exists(&self, path: &str) -> bool {
        self.0.exists(path)
    }
    fn is_worktree(&self, path: &str) -> bool {
        self.0.is_worktree(path)
    }
    fn alive(&self, _pid_start: (u32, u64)) -> bool {
        false
    }
    fn home(&self) -> &str {
        self.0.home()
    }
    fn reported(&self, rec: &TerminalRec) -> Option<Reported> {
        self.0.record(rec)
    }
}

/// The terminals of `running` whose agent, ended now, comes back with its session.
pub(crate) fn returning(shared: &Shared, running: &[TerminalRec]) -> Vec<(TerminalId, Harness)> {
    let on_disk = |harness, cwd: &str, id: &str| on_disk(shared, harness, cwd, id);
    let gate = shared.resumer.gate(shared);
    returns::returning(running, gate, &Running(Real::of(shared)), &on_disk)
}
