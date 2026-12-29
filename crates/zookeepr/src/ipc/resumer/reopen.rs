//! `terminal.closed` and `terminal.reopen`: a closed tab comes back as a lost terminal does at a start, its session
//! resumed or a shell in its folder ([`crate::model::closed`]).

use zookeepr_proto::closed::{ClosedRec, ClosedTab, TerminalReopen};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::{EnvPath, TermKind};
use zookeepr_proto::msg::TerminalInfo;

use super::{Real, Resumer, lock, starting, told};
use crate::agent::harness::Harness;
use crate::ipc::server::Shared;
use crate::model::closed;
use crate::resume::plan::{self, Decision, Respawn, World};
use crate::term::Records;

impl Resumer {
    /// The notes `workspace.json` holds.
    fn notes(shared: &Shared) -> Result<Vec<ClosedRec>, ErrorBody> {
        let guard = shared.projects.lock();
        let model = guard.as_ref().ok_or_else(|| shared.no_model())?;
        Ok(model.workspace().closed.clone())
    }

    /// The closed tabs that can be opened again, the last closed first.
    pub(crate) fn closed(&self, shared: &Shared) -> Result<Vec<ClosedTab>, ErrorBody> {
        let notes = Self::notes(shared)?;
        let world = Real::of(shared);
        let is_dir = |path: &str| world.is_dir(path);
        let limits = shared.projects.closed_limits();
        Ok(closed::rows(&notes, self.clock.wall_ms(), limits, &is_dir))
    }

    /// Opens a closed tab again under a new id. `terminal_not_found` when there is none to open (its worktree is
    /// gone), `conflict` while another tab has its conversation open, `busy` while its harness is being updated. Refused,
    /// the note stays; a launch that fails is retried as a resume is.
    pub(crate) fn reopen(&self, shared: &Shared, params: &TerminalReopen) -> Result<TerminalInfo, ErrorBody> {
        // One at a time: two requests never open one note twice.
        let _round = lock(&self.launching);
        let notes = Self::notes(shared)?;
        let world = Real::of(shared);
        let is_dir = |path: &str| world.is_dir(path);
        let limits = shared.projects.closed_limits();
        let chosen = closed::choose(&notes, params.id.as_ref(), self.clock.wall_ms(), limits, &is_dir);
        let (note, folder) = chosen
            .and_then(|note| Some((note, closed::folder(note, &is_dir)?)))
            .ok_or_else(|| {
                ErrorBody::new(ErrorCode::TerminalNotFound, "there is no closed tab to open again")
                    .with_hint("zookeepr terminal closed")
            })?;
        let mut rec = note.terminal.clone();
        rec.id = shared.terminals.fresh_id();
        rec.start_cwd = EnvPath(folder.to_owned());
        if rec.kind == TermKind::Shell {
            rec.last_cwd = Some(rec.start_cwd.clone());
        }
        if let (Some(cols), Some(rows)) = (params.cols, params.rows) {
            rec.size = (cols, rows);
        }
        let records = shared.projects.terminals();
        let respawn = match plan::decide_among(&records, &rec, &world) {
            Decision::Respawn(respawn) => respawn,
            Decision::Stop(plan::SESSION_OPEN) => return Err(open_already()),
            Decision::Stop(reason) => {
                let why = told(&rec, reason);
                return Err(ErrorBody::bad_request(format!("the tab cannot be opened again: {why}")));
            }
        };
        let guess = matches!(respawn, Respawn::Agent { session: None, .. })
            && matches!(&rec.kind, TermKind::Agent { harness, .. } if Harness::from_key(harness).is_some());
        if guess && plan::guess_taken(&records, &rec) {
            return Err(open_already());
        }
        let _starting = starting(shared, &respawn)?;
        shared.projects.add(rec.clone())?;
        shared.projects.forget_closed(&note.terminal.id)?;
        let launched = self.launch(shared, &rec, respawn, &|_| Ok(()));
        self.settle_launch(shared, &rec, &launched);
        launched.started
    }
}

fn open_already() -> ErrorBody {
    ErrorBody::new(ErrorCode::Conflict, "its conversation is open in another tab")
}
