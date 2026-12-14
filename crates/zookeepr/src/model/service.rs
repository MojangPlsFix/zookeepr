//! IO around the pure model: filesystem checks and `workspace.json` persistence through [`crate::store`].
//!
//! Every handler works on a clone and swaps it in only after the write succeeded, so a failed publication
//! leaves both the file and the in-memory state as they were.

use std::fmt;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::{EnvId, ProjectEvent, ProjectView, TermId, TerminalRec, Worktree};

use super::workspace::{AddOutcome, RemoveOutcome, Workspace};
use crate::store::{Env, LoadError, LoadReport, PublishError, Schema, Source, Writer, load, to_bytes};

const SCHEMA: Schema = Schema::new(super::VERSION);

/// A handler result with the events to broadcast.
#[derive(Debug, PartialEq, Eq)]
pub struct Outcome<T> {
    pub value: T,
    pub events: Vec<ProjectEvent>,
}

#[derive(Debug)]
pub enum OpenError {
    Load(LoadError),
    Serialize(serde_json::Error),
    Publish(PublishError),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::Load(e) => e.fmt(f),
            OpenError::Serialize(e) => write!(f, "cannot serialize the initial workspace: {e}"),
            OpenError::Publish(e) => write!(f, "cannot publish the initial workspace: {e}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// Random id bits: every `RandomState` carries fresh random keys.
pub fn random_ids() -> impl FnMut() -> u32 {
    || fold(RandomState::new().build_hasher().finish())
}

/// Both halves of a 64-bit hash, so no entropy is dropped.
fn fold(bits: u64) -> u32 {
    (bits ^ (bits >> 32)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_mixes_both_halves() {
        assert_eq!(fold(0x1234_5678_9abc_def0), 0x1234_5678 ^ 0x9abc_def0);
        assert_eq!(fold(0x0000_0001_0000_0000), 1);
        assert_eq!(fold(0xffff_ffff_0000_0000), 0xffff_ffff);
        assert_eq!(fold(0xf0f0_f0f0_0f0f_0f0f), 0xffff_ffff);
    }

    #[test]
    fn random_ids_differ() {
        let mut ids = random_ids();
        let drawn: std::collections::HashSet<u32> = (0..8).map(|_| ids()).collect();
        assert!(drawn.len() > 1);
    }
}

/// Whether a change must be on disk before the call returns.
#[derive(Clone, Copy)]
enum Durability {
    Sync,
    Debounced,
}

pub struct Service<I> {
    ws: Workspace,
    writer: Arc<Writer>,
    ids: I,
}

fn internal(e: impl fmt::Display) -> ErrorBody {
    ErrorBody::new(ErrorCode::Internal, format!("cannot persist workspace.json: {e}"))
}

impl<I: FnMut() -> u32> Service<I> {
    /// Loads `file` (with `.bak` recovery). Nothing usable starts an empty workspace that is published at once,
    /// so `workspace.json` always exists afterwards; a clean primary or a `.bak` recovery writes nothing.
    pub fn open(
        env: Env,
        file: PathBuf,
        env_id: EnvId,
        windows_host: bool,
        ids: I,
    ) -> Result<(Self, LoadReport), OpenError> {
        let loaded = load::<Workspace>(&env, &file, &SCHEMA).map_err(OpenError::Load)?;
        let writer = Writer::new(env, file);
        let mut ws = loaded
            .value
            .unwrap_or_else(|| Workspace::new(env_id.clone(), windows_host));
        ws.adopt(env_id, windows_host);
        if loaded.report.source == Source::Empty {
            let bytes = to_bytes(&ws).map_err(OpenError::Serialize)?;
            writer.commit(&bytes).map_err(OpenError::Publish)?;
        }
        Ok((Self { ws, writer, ids }, loaded.report))
    }

    pub fn workspace(&self) -> &Workspace {
        &self.ws
    }

    pub fn writer(&self) -> &Arc<Writer> {
        &self.writer
    }

    /// Runs `f` on a copy; when it reports events, publishes the copy and only then adopts it.
    fn apply<T>(
        &mut self,
        durability: Durability,
        f: impl FnOnce(&mut Workspace, &mut I) -> Result<(T, Vec<ProjectEvent>), ErrorBody>,
    ) -> Result<Outcome<T>, ErrorBody> {
        let mut next = self.ws.clone();
        let (value, events) = f(&mut next, &mut self.ids)?;
        if !events.is_empty() {
            let bytes = to_bytes(&next).map_err(internal)?;
            match durability {
                Durability::Sync => self.writer.commit(&bytes).map_err(internal)?,
                Durability::Debounced => self.writer.schedule(bytes),
            }
            self.ws = next;
        }
        Ok(Outcome { value, events })
    }

    /// `project add`. The path must be an existing directory. Without `folder`, git detection is M2's: the
    /// request is refused with `not_a_repo` and the `--folder` hint.
    pub fn add_project(
        &mut self,
        path: &str,
        name: Option<&str>,
        folder: bool,
    ) -> Result<Outcome<ProjectView>, ErrorBody> {
        let root = self.ws.normalize_path(path)?;
        if !Path::new(root.as_str()).is_dir() {
            return Err(ErrorBody::new(
                ErrorCode::PathNotFound,
                format!("{root} is not an existing directory"),
            ));
        }
        if !folder {
            return Err(
                ErrorBody::new(ErrorCode::NotARepo, format!("{root} is not a git repository"))
                    .with_hint("pass --folder to add a plain folder"),
            );
        }
        self.apply(Durability::Sync, |ws, ids| {
            let AddOutcome { project, events, .. } = ws.add_folder(root.as_str(), name, ids)?;
            Ok((project, events))
        })
    }

    pub fn list_projects(&self) -> Vec<ProjectView> {
        self.ws.list()
    }

    pub fn remove_project(&mut self, reference: &str) -> Result<Outcome<Vec<TermId>>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| {
            let RemoveOutcome {
                terminals_closed,
                events,
            } = ws.remove(reference)?;
            Ok((terminals_closed, events))
        })
    }

    pub fn update_project_order(&mut self, reference: &str, position: u32) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| {
            Ok(((), ws.update_order(reference, position)?))
        })
    }

    pub fn worktrees(&self, reference: &str) -> Result<Vec<Worktree>, ErrorBody> {
        self.ws.worktrees(reference)
    }

    /// Terminal creation is resume-relevant: durable before it returns.
    pub fn add_terminal(&mut self, rec: TerminalRec) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| Ok(((), ws.add_terminal(rec)?)))
    }

    pub fn remove_terminal(&mut self, id: &TermId) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| Ok(((), ws.remove_terminal(id)?)))
    }

    /// Tab order is cosmetic: debounced.
    pub fn move_tab(&mut self, id: &TermId, index: usize) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Debounced, |ws, _| Ok(((), ws.move_tab(id, index)?)))
    }
}
