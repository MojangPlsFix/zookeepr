//! `terminal.closed` and `terminal.reopen`: a closed tab comes back as a lost terminal does at a start, its session
//! resumed or a shell in its folder ([`crate::model::closed`]).

use std::collections::HashSet;
use std::path::Path;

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
    /// The notes of the closed tabs, and the worktrees in the list.
    fn notes(&self, shared: &Shared) -> Result<(Vec<ClosedRec>, HashSet<EnvPath>), ErrorBody> {
        let limits = shared.projects.closed_limits();
        let guard = shared.projects.lock();
        let model = guard.as_ref().ok_or_else(|| shared.no_model())?.workspace();
        Ok((model.closed_notes(self.clock.wall_ms(), limits), model.listed()))
    }

    /// The closed tabs, the last closed first.
    pub(crate) fn closed(&self, shared: &Shared) -> Result<Vec<ClosedTab>, ErrorBody> {
        let (notes, listed) = self.notes(shared)?;
        let world = Real::of(shared);
        let is_dir = |path: &str| world.is_dir(path);
        Ok(closed::rows(&notes, &is_dir, &listed))
    }

    /// Opens a closed tab again under a new id. `terminal_not_found` when there is none to open (its worktree is
    /// gone), `worktree_not_found` while that is not in the list, `conflict` while another tab has its conversation open, `busy` while its harness is being updated. Refused,
    /// the note stays; a launch that fails is retried as a resume is.
    pub(crate) fn reopen(&self, shared: &Shared, params: &TerminalReopen) -> Result<TerminalInfo, ErrorBody> {
        // One at a time: two requests never open one note twice.
        let _round = lock(&self.launching);
        let (notes, listed) = self.notes(shared)?;
        let is_dir = |path: &str| Path::new(path).is_dir();
        let chosen = closed::choose(&notes, params.id.as_ref(), &is_dir, &listed).ok_or_else(none_to_open)?;
        if !listed.contains(&chosen.terminal.worktree) {
            return Err(off_list(&chosen.terminal.worktree));
        }
        let size = params.cols.zip(params.rows);
        self.open(shared, chosen, size)?
    }

    /// Opens the tabs `notes` of a removal that was undone, one after another, however many closed ones are kept. Returns
    /// those that could not be opened.
    pub(crate) fn open_all(&self, shared: &Shared, mut notes: Vec<ClosedRec>) -> Vec<ClosedRec> {
        let _round = lock(&self.launching);
        notes.retain(|note| {
            let opened = self.open(shared, note, None);
            opened
                .inspect_err(|err| {
                    let tab = &note.terminal.id;
                    tracing::warn!(%tab, error = %err.message, "a tab of what is back in the list stays closed");
                })
                .is_err()
        });
        notes
    }

    /// Opens the closed tab `note`. An error when it stays closed; else how its launch went.
    fn open(
        &self,
        shared: &Shared,
        note: &ClosedRec,
        size: Option<(u16, u16)>,
    ) -> Result<Result<TerminalInfo, ErrorBody>, ErrorBody> {
        let world = Real::of(shared);
        let folder = closed::folder(note, &|path| world.is_dir(path)).ok_or_else(none_to_open)?;
        let mut rec = note.terminal.clone();
        rec.id = shared.terminals.fresh_id();
        rec.start_cwd = EnvPath(folder.to_owned());
        if rec.kind == TermKind::Shell {
            rec.last_cwd = Some(rec.start_cwd.clone());
        }
        rec.size = size.unwrap_or(rec.size);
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
        Ok(launched.started)
    }
}

fn none_to_open() -> ErrorBody {
    ErrorBody::new(ErrorCode::TerminalNotFound, "there is no closed tab to open again")
        .with_hint("zookeepr terminal closed")
}

fn off_list(worktree: &EnvPath) -> ErrorBody {
    let why = format!("{worktree} is not in the list any more");
    ErrorBody::new(ErrorCode::WorktreeNotFound, why).with_hint(format!("zookeepr project add {worktree}"))
}

fn open_already() -> ErrorBody {
    ErrorBody::new(ErrorCode::Conflict, "its conversation is open in another tab")
}
