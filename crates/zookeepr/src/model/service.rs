//! IO around the pure model: filesystem checks and `workspace.json` persistence through [`crate::store`].
//!
//! Every handler works on a clone and swaps it in only after the write succeeded, so a failed publication
//! leaves both the file and the in-memory state as they were.

use std::fmt;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use zookeepr_proto::closed::ClosedLimits;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::{
    AgentStatus, EnvId, EnvPath, GitStatus, Group, ProjectEvent, ProjectView, TermId, TermKind, TermState, TerminalRec,
    WaitsFor, Worktree,
};
use zookeepr_proto::variables::Place;

use super::groups::Choices;
use super::path::{PathStyle, normalize};
use super::removed::Undone;
use super::tabs_file::{self, Tabs};
use super::workspace::{AddOutcome, RemoveOutcome, Workspace};
use super::worktrees::{Admitted, GitRoot, Listed, SyncOutcome};
use crate::agent::typed;
use crate::git::{find, resolve};
use crate::status::same_turn;
use crate::store::{DEBOUNCE_MS, Env, LoadError, LoadReport, PublishError, Schema, Source, Writer, load, to_bytes};

const SCHEMA: Schema = Schema {
    current: super::VERSION,
    ladder: super::migrate::LADDER,
};

/// The physical spelling of `path` (symlinks resolved), normalised in `style`; `None` when it cannot be resolved.
fn physical(style: PathStyle, path: &str) -> Option<String> {
    let real = std::fs::canonicalize(path).ok()?;
    normalize(style, &real.to_string_lossy()).ok()
}

/// The longest `workspace.json` waits for what an agent only says about the turn it is in ([`same_turn`]).
pub const MESSAGE_SAVE_MS: u64 = 60_000;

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
#[path = "service_tests.rs"]
mod tests;

/// Whether a change must be on disk before the call returns.
#[derive(Clone, Copy)]
enum Durability {
    Sync,
    Debounced,
}

pub struct Service<I> {
    ws: Workspace,
    writer: Arc<Writer>,
    /// `tabs.json`; none for one that did not load, which stays as it is.
    tabs: Option<Arc<Writer>>,
    ids: I,
}

fn internal(e: impl fmt::Display) -> ErrorBody {
    ErrorBody::new(ErrorCode::Internal, format!("cannot persist workspace.json: {e}"))
}

/// What `tabs.json` beside `file` holds and where to write it; none when it cannot be read.
fn tabs_beside(env: &Env, file: &Path) -> Option<(Option<Tabs>, Arc<Writer>)> {
    let path = file.with_file_name(tabs_file::FILE);
    match load::<Tabs>(env, &path, &tabs_file::SCHEMA) {
        Ok(loaded) => Some((loaded.value, Writer::new(env.clone(), path))),
        Err(err) => {
            tracing::warn!(file = %path.display(), %err, "starting without closed tabs; the file stays as it is");
            None
        }
    }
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
        let tabs = tabs_beside(&env, &file);
        let writer = Writer::new(env, file);
        let mut ws = loaded
            .value
            .unwrap_or_else(|| Workspace::new(env_id.clone(), windows_host));
        ws.adopt(env_id, windows_host);
        if loaded.report.source == Source::Empty {
            let bytes = to_bytes(&ws).map_err(OpenError::Serialize)?;
            writer.commit(&bytes).map_err(OpenError::Publish)?;
        }
        let tabs = tabs.map(|(held, tabs)| {
            if let Some(held) = held {
                held.give(&mut ws);
            }
            tabs
        });
        let service = Self { ws, writer, tabs, ids };
        Ok((service, loaded.report))
    }

    /// The workspace in `file` as it is, for a change without a core (its caller holds `core.lock`); `None` when there is
    /// none. Only [`Service::open`] starts one or says whose it is.
    pub fn open_idle(env: Env, file: PathBuf, ids: I) -> Result<Option<Self>, LoadError> {
        let ws = load::<Workspace>(&env, &file, &SCHEMA)?.value;
        Ok(ws.map(|mut ws| {
            let tabs = tabs_beside(&env, &file).map(|(held, tabs)| {
                if let Some(held) = held {
                    held.give(&mut ws);
                }
                tabs
            });
            Self {
                ws,
                writer: Writer::new(env, file),
                tabs,
                ids,
            }
        }))
    }

    pub fn workspace(&self) -> &Workspace {
        &self.ws
    }

    /// Sets the home folder that `project add` paths starting with `~` or without a root begin at.
    pub fn set_home(&mut self, home: &str) {
        self.ws.set_home(home);
    }

    pub fn writer(&self) -> &Arc<Writer> {
        &self.writer
    }

    /// Runs `f` on a copy; when the document changed, publishes the copy, and only then adopts it (runtime git
    /// facts are adopted without a write).
    fn apply<T>(
        &mut self,
        durability: Durability,
        f: impl FnOnce(&mut Workspace, &mut I) -> Result<(T, Vec<ProjectEvent>), ErrorBody>,
    ) -> Result<Outcome<T>, ErrorBody> {
        let mut next = self.ws.clone();
        let (value, events) = f(&mut next, &mut self.ids)?;
        if !next.same_document(&self.ws) {
            self.write(durability, &next)?;
        }
        self.ws = next;
        Ok(Outcome { value, events })
    }

    /// Sees to it that the file follows `next`, which the caller adopts at once: durable ones are in it, with
    /// everything that waited.
    fn write(&self, durability: Durability, next: &Workspace) -> Result<(), ErrorBody> {
        // First, and at once: it changes seldom, and a closed tab's note is on disk before its record is gone.
        if let Some(tabs) = &self.tabs
            && tabs_file::changed(&self.ws, next)
        {
            let bytes = to_bytes(&Tabs::of(next)).map_err(internal)?;
            tabs.commit(&bytes).map_err(internal)?;
        }
        match durability {
            Durability::Sync => {
                let bytes = to_bytes(next).map_err(internal)?;
                self.writer.commit(&bytes).map_err(internal)
            }
            Durability::Debounced => {
                self.writer.expect_within(DEBOUNCE_MS);
                Ok(())
            }
        }
    }

    /// Publishes everything that waits.
    pub fn flush(&self) -> Result<(), PublishError> {
        self.writer.flush(|| to_bytes(&self.ws))
    }

    /// [`Workspace::resolve_path`] against the real filesystem.
    pub fn resolve_path(&self, raw: &str) -> Result<EnvPath, ErrorBody> {
        let style = self.ws.style();
        self.ws.resolve_path(raw, |p| physical(style, p))
    }

    /// [`Workspace::in_a_worktree`] against the real filesystem.
    pub fn in_a_worktree(&self, dir: &str) -> Option<Admitted> {
        let style = self.ws.style();
        self.ws.in_a_worktree(dir, |p| physical(style, p))
    }

    /// The folders by which the user's variables know where `dir` is.
    pub fn place_of(&self, dir: &str) -> Place {
        let Some(admitted) = self.in_a_worktree(dir) else {
            return Place::default();
        };
        let mut projects = self.ws.projects.iter();
        let project =
            projects.find(|p| p.root == admitted.worktree || p.worktrees.iter().any(|w| w.path == admitted.worktree));
        Place {
            project: project.map(|p| p.root.as_str().to_owned()),
            worktree: Some(admitted.worktree.as_str().to_owned()),
        }
    }

    /// `project add`. The path (relative to home or `~/…` as typed, [`Workspace::resolve_path`]) must be an
    /// existing directory. Without `folder`, the caller resolves the
    /// repository first ([`Service::add_git_project`]); here the request is refused with `not_a_repo` and the
    /// `--folder` hint. A repository added as a folder stays one.
    pub fn add_project(
        &mut self,
        path: &str,
        name: Option<&str>,
        folder: bool,
    ) -> Result<Outcome<ProjectView>, ErrorBody> {
        let root = self.resolve_path(path)?;
        if !Path::new(root.as_str()).is_dir() {
            return Err(ErrorBody::new(
                ErrorCode::PathNotFound,
                format!("{root} is not an existing directory"),
            ));
        }
        if !folder {
            return Err(resolve::no_repository(root.as_str()));
        }
        let waits_for = (!find::has_git(Path::new(root.as_str()))).then_some(WaitsFor::Repository);
        self.add_folder(root.as_str(), name, waits_for)
    }

    /// The folder at `root` as a project that lacks `waits_for` to be a git project. One that lacks something is added under
    /// its physical path, by which git will know it.
    pub fn add_folder(
        &mut self,
        root: &str,
        name: Option<&str>,
        waits_for: Option<WaitsFor>,
    ) -> Result<Outcome<ProjectView>, ErrorBody> {
        let style = self.ws.style();
        // Windows gives a mapped drive as `\\server\share`, where `cmd.exe` does not start.
        let real = waits_for
            .and_then(|_| physical(style, root))
            .filter(|real| !real.starts_with(r"\\"));
        let root = real.as_deref().unwrap_or(root);
        self.apply(Durability::Sync, |ws, ids| {
            let AddOutcome { project, events, .. } =
                ws.add_waiting_folder(root, waits_for, name, ids, |p| physical(style, p))?;
            Ok((project, events))
        })
    }

    /// `project add` of a repository that project resolution (M2.G2) found: idempotent on its main checkout,
    /// physically compared.
    pub fn add_git_project(&mut self, repo: &GitRoot, name: Option<&str>) -> Result<Outcome<ProjectView>, ErrorBody> {
        let style = self.ws.style();
        self.apply(Durability::Sync, |ws, ids| {
            let AddOutcome { project, events, .. } = ws.add_git(repo, name, ids, |p| physical(style, p))?;
            Ok((project, events))
        })
    }

    /// [`Workspace::settle_folder`].
    pub fn settle_folder(
        &mut self,
        root: &str,
        said: &Result<GitRoot, Option<WaitsFor>>,
    ) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| Ok(((), ws.settle_folder(root, said))))
    }

    pub fn list_projects(&self) -> Vec<ProjectView> {
        self.ws.list()
    }

    /// `project remove`: [`Workspace::remove`], refused with `busy` while one of its agents works or waits
    /// unless `force`.
    pub fn remove_project(&mut self, reference: &str, force: bool) -> Result<Outcome<Vec<TermId>>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| {
            let RemoveOutcome {
                terminals_closed,
                events,
            } = ws.remove(reference, force)?;
            Ok((terminals_closed, events))
        })
    }

    /// `project.undo_remove`: durable as the removal was; `now_ms` and `limits` are for the notes of its tabs.
    pub fn undo_remove(&mut self, id: &str, now_ms: u64, limits: ClosedLimits) -> Result<Outcome<Undone>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| ws.undo_remove(id, now_ms, limits))
    }

    pub fn update_project_order(&mut self, reference: &str, position: u32) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| {
            Ok(((), ws.update_order(reference, position)?))
        })
    }

    /// `worktree list [--project P]`.
    pub fn worktrees(&self, reference: Option<&str>) -> Result<Vec<Worktree>, ErrorBody> {
        self.ws.worktrees(reference)
    }

    /// `worktree.update {id, order}`, durable like `project.update`.
    pub fn update_worktree_order(&mut self, reference: &str, position: u32) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| {
            Ok(((), ws.update_worktree_order(reference, position)?))
        })
    }

    /// A successful git listing of a project (M2.G3). Dropping vanished worktrees forgets their terminal records,
    /// which decides resume: durable before it returns. Facts alone are not written.
    pub fn sync_worktrees(&mut self, reference: &str, listed: &[Listed]) -> Result<Outcome<Vec<TermId>>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| {
            let SyncOutcome {
                terminals_closed,
                events,
            } = ws.sync_worktrees(reference, listed)?;
            Ok((terminals_closed, events))
        })
    }

    /// `worktree.hide` / unhide: durable before it returns (hiding forgets terminal records, which decides resume).
    pub fn set_worktree_hidden(&mut self, reference: &str, hidden: bool) -> Result<Outcome<Vec<TermId>>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| {
            let SyncOutcome {
                terminals_closed,
                events,
            } = ws.set_worktree_hidden(reference, hidden)?;
            Ok((terminals_closed, events))
        })
    }

    /// A worktree's git status (M2.G4): runtime only, never written.
    pub fn set_worktree_status(
        &mut self,
        reference: &str,
        status: Option<GitStatus>,
    ) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| {
            Ok(((), ws.set_worktree_status(reference, status)?))
        })
    }

    /// Terminal creation is resume-relevant: durable before it returns.
    pub fn add_terminal(&mut self, rec: TerminalRec) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| Ok(((), ws.add_terminal(rec)?)))
    }

    pub fn remove_terminal(&mut self, id: &TermId) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| Ok(((), ws.remove_terminal(id)?)))
    }

    /// Drops the note of the closed tab `id` that was opened again.
    pub fn forget_closed(&mut self, id: &TermId) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| {
            ws.closed.retain(|note| note.terminal.id != *id);
            Ok(((), Vec::new()))
        })
    }

    /// Lifecycle transitions (start reconcile, stop, restart, shutdown): every record for which `next` returns a
    /// new state takes it. State changes decide resume eligibility, so they are durable before this returns; on
    /// a failed write neither the file nor the records change. Returns the ids that changed, in record order. A
    /// record that stops running ends its agent's working or blocked turn as an exit (D38) at its last known time.
    pub fn set_terminal_states(
        &mut self,
        next: impl FnMut(&TerminalRec) -> Option<TermState>,
    ) -> Result<Vec<TermId>, ErrorBody> {
        self.transition(next, false)
    }

    /// [`Service::set_terminal_states`] of a stop, restart or shutdown: what ends here was ended on purpose, so a resume
    /// still in its early window is not taken for one that was lost in it, and the next start resumes it. The start
    /// reconcile keeps the mark: ending in a crash is what the mark is for.
    pub fn stop_terminals(
        &mut self,
        next: impl FnMut(&TerminalRec) -> Option<TermState>,
    ) -> Result<Vec<TermId>, ErrorBody> {
        self.transition(next, true)
    }

    fn transition(
        &mut self,
        mut next: impl FnMut(&TerminalRec) -> Option<TermState>,
        on_purpose: bool,
    ) -> Result<Vec<TermId>, ErrorBody> {
        self.update_terminals(|rec| {
            let Some(state) = next(rec).filter(|state| *state != rec.state) else {
                return false;
            };
            if rec.state == TermState::Running {
                let at = rec.status.since_ms;
                crate::status::apply(&mut rec.status, crate::status::Event::Exited, true, at);
                if on_purpose && let Some(typed) = &mut rec.typed_agent {
                    typed.resumed = false;
                }
            }
            rec.state = state;
            true
        })
    }

    /// Resume-relevant changes to many records in one durable write: `change` says whether it changed the record.
    /// On a failed write neither the file nor the records change. Returns the ids that changed, in record order.
    pub fn update_terminals(
        &mut self,
        mut change: impl FnMut(&mut TerminalRec) -> bool,
    ) -> Result<Vec<TermId>, ErrorBody> {
        let mut ws = self.ws.clone();
        let mut changed = Vec::new();
        for rec in &mut ws.terminals {
            if change(rec) {
                changed.push(rec.id.clone());
            }
        }
        if !changed.is_empty() {
            self.swap_in(Durability::Sync, ws)?;
        }
        Ok(changed)
    }

    /// A resume-relevant change to one record (state, retry, argv, process): durable before it returns; an
    /// unchanged record writes nothing.
    pub fn update_terminal(&mut self, id: &TermId, change: impl FnOnce(&mut TerminalRec)) -> Result<(), ErrorBody> {
        let at = self.terminal_at(id)?;
        let mut next = self.ws.clone();
        change(&mut next.terminals[at]);
        if next.terminals[at] == self.ws.terminals[at] {
            return Ok(());
        }
        self.swap_in(Durability::Sync, next)
    }

    /// Tab order is cosmetic: debounced.
    pub fn move_tab(&mut self, id: &TermId, index: usize) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Debounced, |ws, _| Ok(((), ws.move_tab(id, index)?)))
    }

    /// `project rename` (M2.P8): alias, icon and colour are cosmetic, so debounced like every metadata change
    /// below. An image icon must be an existing file.
    pub fn rename_project(
        &mut self,
        reference: &str,
        name: Option<&str>,
        choices: Choices<'_>,
    ) -> Result<Outcome<ProjectView>, ErrorBody> {
        self.apply(Durability::Debounced, |ws, _| {
            ws.rename_project(reference, name, choices, is_file)
        })
    }

    /// `worktree rename`.
    pub fn rename_worktree(&mut self, reference: &str, name: &str) -> Result<Outcome<Worktree>, ErrorBody> {
        self.apply(Durability::Debounced, |ws, _| ws.rename_worktree(reference, name))
    }

    /// `worktree move --group`.
    pub fn move_worktree(&mut self, reference: &str, group: &str) -> Result<Outcome<Worktree>, ErrorBody> {
        self.apply(Durability::Debounced, |ws, _| ws.move_worktree(reference, group))
    }

    /// `group create`.
    pub fn create_group(
        &mut self,
        project: &str,
        name: &str,
        choices: Choices<'_>,
    ) -> Result<Outcome<Group>, ErrorBody> {
        self.apply(Durability::Debounced, |ws, _| {
            ws.create_group(project, name, choices, is_file)
        })
    }

    /// `group rename`: the members follow in the same write.
    pub fn rename_group(
        &mut self,
        project: &str,
        group: &str,
        name: Option<&str>,
        choices: Choices<'_>,
    ) -> Result<Outcome<Group>, ErrorBody> {
        self.apply(Durability::Debounced, |ws, _| {
            ws.rename_group(project, group, name, choices, is_file)
        })
    }

    /// `group remove`: the members stay, unassigned.
    pub fn remove_group(&mut self, project: &str, group: &str) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Debounced, |ws, _| {
            Ok(((), ws.remove_group(project, group)?))
        })
    }
}

/// Whether `path` names an existing file (symlinks followed): an image icon's check.
fn is_file(path: &str) -> bool {
    Path::new(path).is_file()
}

/// Whether `path` is `root` or below it, component-wise in `style`: `\` separates only on Windows, where case
/// does not matter. Both are absolute and normalised.
pub(crate) fn contains(style: PathStyle, root: &str, path: &str) -> bool {
    let absolute = |s: &str| match style {
        PathStyle::Posix => s.starts_with('/'),
        PathStyle::Windows => true,
    };
    if !absolute(root) || !absolute(path) {
        return false;
    }
    fn parts(style: PathStyle, s: &str) -> Vec<&str> {
        s.split(|c| style.is_sep(c)).filter(|p| !p.is_empty()).collect()
    }
    let (root, path) = (parts(style, root), parts(style, path));
    path.len() >= root.len()
        && root.iter().zip(&path).all(|(a, b)| match style {
            PathStyle::Posix => a == b,
            PathStyle::Windows => a
                .chars()
                .flat_map(char::to_lowercase)
                .eq(b.chars().flat_map(char::to_lowercase)),
        })
}

fn terminal_not_found(id: &TermId) -> ErrorBody {
    ErrorBody::new(ErrorCode::TerminalNotFound, format!("no terminal {id}"))
}

/// Terminal records of the daemon's terminals, inside a project's worktree or not.
impl<I: FnMut() -> u32> Service<I> {
    /// Publishes `next` and only then adopts it.
    fn swap_in(&mut self, durability: Durability, next: Workspace) -> Result<(), ErrorBody> {
        self.write(durability, &next)?;
        self.ws = next;
        Ok(())
    }

    fn terminal_at(&self, id: &TermId) -> Result<usize, ErrorBody> {
        self.ws
            .terminals
            .iter()
            .position(|t| t.id == *id)
            .ok_or_else(|| terminal_not_found(id))
    }

    /// `terminal.new`: records the terminal, durable before it returns. It belongs to the worktree that admits its
    /// start cwd ([`Service::in_a_worktree`], the same physical judgement as admission; appended to that
    /// worktree's tab order, whose project is upserted); outside every project its start cwd stands for the
    /// worktree.
    pub fn record_terminal(&mut self, mut rec: TerminalRec) -> Result<Outcome<()>, ErrorBody> {
        if let Some(admitted) = self.in_a_worktree(rec.start_cwd.as_str()) {
            rec.worktree = admitted.worktree;
            return self.add_terminal(rec);
        }
        let cwd = self
            .ws
            .normalize_path(rec.start_cwd.as_str())
            .unwrap_or_else(|_| rec.start_cwd.clone());
        if self.ws.terminals.iter().any(|t| t.id == rec.id) {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                format!("terminal {} exists", rec.id),
            ));
        }
        rec.worktree = cwd;
        let mut next = self.ws.clone();
        next.terminals.push(rec);
        self.swap_in(Durability::Sync, next)?;
        Ok(Outcome {
            value: (),
            events: Vec::new(),
        })
    }

    /// `terminal.close`: forgets the record and its place in the tab order, durable before it returns.
    pub fn forget_terminal(&mut self, id: &TermId) -> Result<Outcome<()>, ErrorBody> {
        let mut next = self.ws.clone();
        let events = next.remove_terminal(id)?;
        self.swap_in(Durability::Sync, next)?;
        Ok(Outcome { value: (), events })
    }

    /// [`Service::forget_terminal`] of a tab that is closed at `now_ms`: the same one write keeps a note of it
    /// ([`Workspace::close_terminal`]).
    pub fn close_terminal(&mut self, id: &TermId, now_ms: u64, limits: ClosedLimits) -> Result<Outcome<()>, ErrorBody> {
        let mut next = self.ws.clone();
        let events = next.close_terminal(id, now_ms, limits)?;
        self.swap_in(Durability::Sync, next)?;
        Ok(Outcome { value: (), events })
    }

    /// The shell's last reported cwd (cosmetic, debounced). Returns whether it changed.
    pub fn set_terminal_cwd(&mut self, id: &TermId, cwd: &str) -> Result<bool, ErrorBody> {
        let at = self.terminal_at(id)?;
        if self.ws.terminals[at]
            .last_cwd
            .as_ref()
            .is_some_and(|last| last.as_str() == cwd)
        {
            return Ok(false);
        }
        let mut next = self.ws.clone();
        next.terminals[at].last_cwd = Some(EnvPath(cwd.to_owned()));
        self.swap_in(Durability::Debounced, next)?;
        Ok(true)
    }

    /// The terminal's agent status (M3.A1, debounced; within one turn at most [`MESSAGE_SAVE_MS`]). It comes with every
    /// report of a working agent, so the document is neither copied nor serialized for it. Returns whether it changed.
    pub fn set_terminal_status(&mut self, id: &TermId, status: &AgentStatus) -> Result<bool, ErrorBody> {
        let at = self.terminal_at(id)?;
        let stored = &mut self.ws.terminals[at].status;
        if stored == status {
            return Ok(false);
        }
        let wait = if same_turn(stored, status) {
            MESSAGE_SAVE_MS
        } else {
            DEBOUNCE_MS
        };
        stored.clone_from(status);
        self.writer.expect_within(wait);
        Ok(true)
    }

    /// An agent's captured session id (Codex, M3.A7), durable: resume reads it. An id another record already holds
    /// is never bound twice (D40): this record's id is cleared instead. A bound id is no guess: the record loses
    /// its `session_ambiguous` label. What its hook reported before of another session is over. Returns whether it changed.
    pub fn set_agent_session(&mut self, id: &TermId, session: &str) -> Result<bool, ErrorBody> {
        let at = self.terminal_at(id)?;
        let holds = |rec: &TerminalRec| {
            matches!(rec.kind, TermKind::Agent { .. }) && typed::session(rec).is_some_and(|held| held.id == session)
        };
        let taken = self.ws.terminals.iter().any(|rec| rec.id != *id && holds(rec));
        let wanted = if taken { "" } else { session };
        let rec = &self.ws.terminals[at];
        let ambiguous = rec.session_ambiguous && wanted.is_empty();
        let left = rec
            .typed_agent
            .as_ref()
            .is_some_and(|reported| reported.session_id != wanted);
        match &rec.kind {
            TermKind::Agent { session_id, .. }
                if session_id != wanted || rec.session_ambiguous != ambiguous || left => {}
            _ => return Ok(false),
        }
        let mut next = self.ws.clone();
        let rec = &mut next.terminals[at];
        if let TermKind::Agent { session_id, .. } = &mut rec.kind {
            wanted.clone_into(session_id);
        }
        rec.session_ambiguous = ambiguous;
        if left {
            rec.typed_agent = None;
        }
        self.swap_in(Durability::Sync, next)?;
        Ok(true)
    }

    /// `terminal.update {title}` (cosmetic, debounced); `None` clears it. Returns whether it changed.
    pub fn rename_terminal(&mut self, id: &TermId, title: Option<&str>) -> Result<bool, ErrorBody> {
        let at = self.terminal_at(id)?;
        if self.ws.terminals[at].title_user.as_deref() == title {
            return Ok(false);
        }
        let mut next = self.ws.clone();
        next.terminals[at].title_user = title.map(str::to_owned);
        self.swap_in(Durability::Debounced, next)?;
        Ok(true)
    }

    /// `terminal.update {order}` (cosmetic, debounced): moves the terminal to `order` (clamped) among the records of
    /// its worktree, which keep the slots they had in the record list. A project worktree's tab order follows,
    /// and its project is upserted. `value` says whether anything moved.
    pub fn move_terminal(&mut self, id: &TermId, order: usize) -> Result<Outcome<bool>, ErrorBody> {
        let at = self.terminal_at(id)?;
        let worktree = self.ws.terminals[at].worktree.clone();
        let slots: Vec<usize> = (0..self.ws.terminals.len())
            .filter(|&i| self.ws.terminals[i].worktree == worktree)
            .collect();
        let from = slots.iter().position(|&i| i == at).unwrap_or_default();
        let to = order.min(slots.len() - 1);
        if from == to {
            return Ok(Outcome {
                value: false,
                events: Vec::new(),
            });
        }
        let mut next = self.ws.clone();
        let mut group: Vec<TerminalRec> = slots.iter().map(|&i| next.terminals[i].clone()).collect();
        let moved = group.remove(from);
        group.insert(to, moved);
        let ids: Vec<TermId> = group.iter().map(|t| t.id.clone()).collect();
        for (&slot, rec) in slots.iter().zip(group) {
            next.terminals[slot] = rec;
        }
        let mut events = Vec::new();
        let env = next.env.clone();
        for project in &mut next.projects {
            if let Some(meta) = project.worktrees.iter_mut().find(|w| w.path == worktree) {
                meta.tab_order.clone_from(&ids);
                events.push(ProjectEvent::Upsert {
                    project: Box::new(ProjectView {
                        env: env.clone(),
                        project: project.clone(),
                    }),
                });
            }
        }
        self.swap_in(Durability::Debounced, next)?;
        Ok(Outcome { value: true, events })
    }

    /// `terminal.update {worktree}`: the terminal goes behind the tabs of the project worktree at `worktree`. Durable: which
    /// tabs a removed worktree closes hangs on it.
    pub fn move_to_worktree(&mut self, id: &TermId, worktree: &EnvPath) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| Ok(((), ws.move_to_worktree(id, worktree)?)))
    }
}

#[cfg(test)]
mod worktree_tests {
    use super::{PathStyle, contains};

    #[test]
    fn a_worktree_contains_itself_and_what_is_below_it_only() {
        let (p, w) = (PathStyle::Posix, PathStyle::Windows);
        assert!(contains(p, "/r", "/r"));
        assert!(contains(p, "/r", "/r/src"));
        assert!(!contains(p, "/r", "/rs"));
        assert!(!contains(p, "/r/src", "/r"));
        // A relative side is never inside, whichever side it is.
        assert!(!contains(p, "/r", "r/src"));
        assert!(!contains(p, "r", "/r/src"));
        assert!(contains(p, "/", "/r"));
        assert!(contains(w, r"C:\", r"C:\r"));
        assert!(contains(w, r"C:\r", r"C:\r\src"));
        assert!(!contains(w, r"C:\r", r"C:\rs"));
    }

    #[test]
    fn a_backslash_separates_only_on_windows() {
        assert!(!contains(PathStyle::Posix, "/src/repo", r"/src/repo\other"));
        assert!(contains(PathStyle::Windows, r"C:\src\repo", r"C:\src\repo\other"));
    }

    #[test]
    fn windows_paths_compare_ignoring_case() {
        assert!(contains(PathStyle::Windows, r"C:\Src\Repo", r"c:\src\REPO\x"));
        assert!(!contains(PathStyle::Posix, "/Src", "/src/x"));
    }
}
