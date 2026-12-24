//! What a resume finds on this system for an agent that still runs ([`crate::resume::returns`]).

use std::io::ErrorKind;
use std::path::Path;

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{TermState, TerminalRec};

use super::Real;
use crate::agent::harness::Harness;
use crate::ipc::server::Shared;
use crate::resume::plan::{Reported, Respawn, World};
use crate::resume::returns::{self, Back};

/// Whether the session file of `id`, started in `cwd`, is there; `None` when zookeepr cannot tell.
pub(super) fn on_disk(shared: &Shared, harness: Harness, cwd: &str, id: &str) -> Option<bool> {
    is_file(&shared.setup.transcript(harness, cwd, id)?)
}

/// Whether `path` is a file; `None` when it cannot be told.
pub(super) fn is_file(path: &Path) -> Option<bool> {
    match path.metadata() {
        Ok(metadata) => Some(metadata.is_file()),
        Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Some(false),
        Err(_) => None,
    }
}

/// [`Real`], where the program that reported a record runs.
struct Running<'a>(Real<'a>);

impl World for Running<'_> {
    fn is_dir(&self, path: &str) -> bool {
        self.0.is_dir(path)
    }
    fn file(&self, path: &str) -> Option<bool> {
        self.0.file(path)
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

/// The terminals of `running` whose agent, ended now, comes back, and what as.
pub(crate) fn returning(shared: &Shared, running: &[TerminalRec]) -> Vec<(TerminalId, Harness, Back)> {
    let on_disk = |harness, cwd: &str, id: &str| on_disk(shared, harness, cwd, id);
    let settings = shared.prefs_now().0;
    let inside = |argv: &[String], cwd: &str| shared.terminals.runs_inside(argv, cwd, &settings);
    let starts = |respawn: &Respawn| match respawn {
        Respawn::Typed { harness, argv, cwd } => shared
            .agents
            .typed_resume(*harness, argv.clone())
            .is_some_and(|argv| inside(&argv, cwd)),
        Respawn::Reported {
            argv,
            cwd,
            in_shell: true,
            ..
        } => inside(argv, cwd),
        _ => true,
    };
    let gate = shared.resumer.gate(shared);
    returns::returning(running, gate, &Running(Real::of(shared)), &on_disk, &starts)
}

/// Whether terminal `id`'s agent of `harness`, ended now, comes back with its session or has none yet, going by the records
/// as they are: asked under the terminal's lock, right before its end ([`crate::term::registry::Terminals::suspend`]). The
/// ones that ended before it count, so of two shells with one session only one ends.
pub(super) fn returns_now(shared: &Shared, id: &TerminalId, harness: Harness) -> bool {
    let mut records = shared.terminals.records();
    records.retain(|rec| matches!(rec.state, TermState::Running | TermState::Pending));
    let mut back = returning(shared, &records).into_iter();
    back.any(|(other, of, _)| other == *id && of == harness)
}
