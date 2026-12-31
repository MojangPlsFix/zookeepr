//! The daemon's workspace model behind its lock: the `project.*` / `worktree.*` service, the terminals' records,
//! the debounced `workspace.json` writes and the fan-out of model changes as `upsert` / `remove` events.

use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;
use zookeepr_proto::closed::ClosedLimits;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::{AgentStatus, EnvPath, ProjectEvent, TermId, TermState, TerminalRec, Word};
use zookeepr_proto::msg::{EventBody, RecordKind, Reply, Response};
use zookeepr_proto::variables::Place;

use super::Shared;
use super::git::Git;
use crate::core::dispatch::{StopKind, shutting_down};
use crate::core::lifecycle::final_state;
use crate::ipc::clones::Clones;
use crate::ipc::hub::{ClientId, Hub};
use crate::model::{Outcome, Service};
use crate::notes::Shelf;
use crate::store::{Due, Env, to_bytes};
use crate::term::{Host, Records, control};

/// The daemon's workspace model (M1.D11), with random project ids.
pub type Projects = Service<Box<dyn FnMut() -> u32 + Send>>;

/// The timer key of the workspace's debounced writes (terminal keys start at 1).
pub(super) const WORKSPACE_FLUSH: u64 = 0;

impl Shared {
    /// Closes admission: from now on every request is answered `busy` and no program starts (one under way has
    /// started when this returns, so the hang-up ends it).
    pub(super) fn close_admission(&self) {
        self.hub.close_admission();
        self.projects.clones.stop();
        self.git.stop();
        self.terminals.close_starts();
        self.resumer.close();
    }

    /// Why there is no workspace model: the drain took it, or this server never had one (tests).
    pub(crate) fn no_model(&self) -> ErrorBody {
        if self.hub.draining() {
            return shutting_down();
        }
        ErrorBody::new(ErrorCode::Internal, "this server has no workspace model")
    }

    /// The reply to an accepted stop. `core.stop` is answered only once every terminal is `stopped` on disk, so a
    /// core killed right after the answer cannot bring one back (AC-PERSIST-14), or `lost`, so the next one resumes it
    /// (AC-RESUME-39); admission closes first, so the set stays whole and no exit overwrites it. A failed write answers
    /// with its error; the core stops anyway. The apps other than client `id` are told of a stop for good.
    pub(crate) fn before_stop(&self, id: ClientId, kind: StopKind, response: Response) -> Response {
        if !matches!(kind, StopKind::Stop { .. }) {
            return response;
        }
        self.close_admission();
        let committed = self
            .projects
            .lock()
            .as_mut()
            .map(|model| model.stop_terminals(|rec| final_state(kind, &rec.state, false)));
        if let StopKind::Stop {
            for_good: true,
            removed,
            ..
        } = kind
        {
            self.hub.to_apps_but(Some(id), &EventBody::CoreStopped { removed });
        }
        match committed {
            Some(Err(err)) => Response {
                id: response.id,
                reply: Reply::Err(err),
            },
            _ => response,
        }
    }
}

/// The workspace model `project.*` and the terminals' records run on: `None` without one (or once the drain took
/// it back), when nothing persists. Its events are published after its lock is released.
pub(crate) struct Model {
    slot: Mutex<Slot>,
    hub: Arc<Hub>,
    /// Told about the terminal events that trigger a git refresh (M2.G5).
    git: Arc<Git>,
    /// `core.settings` `closed`: how many closed tabs are kept, and how long.
    closed: Mutex<ClosedLimits>,
    /// The notes on the worktrees' changes, which go with their worktree.
    pub(crate) notes: Shelf,
    /// The clones that become projects.
    pub(crate) clones: Clones,
}

#[derive(Default)]
struct Slot {
    projects: Option<Projects>,
    /// The terminals' records as the drain took them with the model: a request still under way finds its terminal.
    ended: Vec<TerminalRec>,
    /// The deadline the timer was armed for, on the writer's clock.
    armed: Option<u64>,
}

impl Model {
    pub(super) fn new(hub: Arc<Hub>, git: Arc<Git>) -> Model {
        Model {
            slot: Mutex::default(),
            hub,
            git,
            closed: Mutex::default(),
            notes: Shelf::default(),
            clones: Clones::default(),
        }
    }

    /// Drops the note of the closed tab `id` that was opened again.
    pub(crate) fn forget_closed(&self, id: &TermId) -> Result<(), ErrorBody> {
        self.change(|model| model.forget_closed(id)).unwrap_or(Ok(()))
    }

    pub(crate) fn keep_closed(&self, limits: ClosedLimits) {
        *self.closed.lock().unwrap_or_else(PoisonError::into_inner) = limits;
    }

    pub(crate) fn closed_limits(&self) -> ClosedLimits {
        *self.closed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn lock(&self) -> Held<'_> {
        Held {
            slot: self.slot.lock().unwrap_or_else(PoisonError::into_inner),
            hub: &self.hub,
        }
    }

    /// Takes the model for the drain. The terminals' records can still be read; nothing changes them any more.
    pub(super) fn take(&self) -> Option<Projects> {
        let mut guard = self.lock();
        let taken = guard.slot.projects.take();
        if let Some(model) = &taken {
            guard.slot.ended.clone_from(&model.workspace().terminals);
        }
        taken
    }

    /// Broadcasts model changes as `upsert` / `remove` events. Callers hold the model lock: events built under it
    /// and published after it are released could overtake each other (a status scan's stale record after a
    /// `worktree.hide`), so they go out in the order the changes were made. The hub lock nests inside the model's
    /// and never the other way round.
    pub(crate) fn publish(&self, events: &[ProjectEvent]) {
        for event in events {
            self.hub.publish(&upsert_or_remove(event));
            if let ProjectEvent::RemoveWorktree { id } = event
                && self.notes.forget(id.as_str())
            {
                self.hub.to_apps_but(None, &EventBody::Notes { worktree: id.clone() });
            }
        }
    }

    /// Runs `change` on the model, publishes its events; `None` without a model.
    fn change<T>(
        &self,
        change: impl FnOnce(&mut Projects) -> Result<Outcome<T>, ErrorBody>,
    ) -> Option<Result<T, ErrorBody>> {
        let mut guard = self.lock();
        let model = guard.as_mut()?;
        let done = change(model);
        if let Ok(done) = &done {
            self.publish(&done.events);
        }
        Some(done.map(|done| done.value))
    }

    /// Changes to many records in one durable write (the resume plan, [`Projects::update_terminals`]).
    pub(crate) fn update_all(&self, change: impl FnMut(&mut TerminalRec) -> bool) -> Result<(), ErrorBody> {
        self.change(|model| model.update_terminals(change).map(unchanged))
            .map_or(Ok(()), |done| done.map(drop))
    }

    /// Removing worktree `path` (`worktree.remove`): checks its terminals ([`control::removal_set`]) and forgets
    /// the ones it chose in the same lock, so no terminal joins or reports a status between the check and the
    /// choice. Returns the forgotten ids, for the caller to stop; empty without a model.
    pub(crate) fn take_for_removal(&self, path: &EnvPath, stop_busy: bool) -> Result<Vec<TermId>, ErrorBody> {
        self.change(|model| {
            let style = model.workspace().style();
            let gone = |folder: &EnvPath| crate::model::contains(style, path.as_str(), folder.as_str());
            let ids = control::removal_set(&model.workspace().terminals, path, gone, stop_busy)?;
            let mut events = Vec::new();
            for id in &ids {
                match model.forget_terminal(id) {
                    Ok(done) => events.extend(done.events),
                    Err(err) => {
                        tracing::warn!(terminal = %id, error = %err.message, "cannot forget a removed worktree's terminal");
                    }
                }
            }
            Ok(Outcome { value: ids, events })
        })
        .unwrap_or(Ok(Vec::new()))
    }

    /// The paths of every project worktree.
    pub(crate) fn worktree_paths(&self) -> Vec<String> {
        self.lock()
            .as_ref()
            .map(|model| {
                model
                    .workspace()
                    .projects
                    .iter()
                    .flat_map(|p| p.worktrees.iter().map(|w| w.path.as_str().to_owned()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The timer reached the deadline: what waits is published (a failure is retried after another window).
    pub(super) fn flush_due(&self) {
        let mut guard = self.lock();
        // That timer is used up.
        guard.slot.armed = None;
        let Some(model) = guard.as_ref() else { return };
        let writer = Arc::clone(model.writer());
        let due = writer.take_due(|| to_bytes(model.workspace()));
        drop(guard);
        if let Some(Err(err)) = due.map(|due| due.and_then(Due::publish)) {
            tracing::warn!(%err, "cannot publish workspace.json; retrying");
            // Arms the timer for that.
            drop(self.lock());
        }
    }
}

impl super::Server {
    /// Takes the notes of `notes.json` in the state directory `state`, and keeps them there.
    pub fn attach_notes(&self, env: &Env, state: &Path) {
        self.shared.projects.notes.open(env, &state.join(crate::notes::FILE));
    }

    /// Takes `clones.json` there, and what the core before this one left of its clones goes.
    pub fn attach_clones(&self, env: &Env, state: &Path) {
        Clones::open(&self.shared, env, state);
    }
}

/// The model behind its lock ([`Model::lock`]). Whoever changed it, and whether that worked or not, the timer is armed
/// for what waits before the lock is released: there is no way to leave a change without one.
pub(crate) struct Held<'a> {
    slot: MutexGuard<'a, Slot>,
    hub: &'a Hub,
}

impl Deref for Held<'_> {
    type Target = Option<Projects>;

    fn deref(&self) -> &Option<Projects> {
        &self.slot.projects
    }
}

impl DerefMut for Held<'_> {
    fn deref_mut(&mut self) -> &mut Option<Projects> {
        &mut self.slot.projects
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let Some(writer) = self.slot.projects.as_ref().map(|model| model.writer()) else {
            return;
        };
        let deadline = writer.deadline_ms();
        if deadline != self.slot.armed {
            if let Some(wait) = writer.wait_ms() {
                let at = Instant::now() + Duration::from_millis(wait);
                self.hub.flush_at(WORKSPACE_FLUSH, at);
            }
            self.slot.armed = deadline;
        }
    }
}

/// A cosmetic change's outcome: logged, never an answer.
fn cosmetic<T>(what: &str, id: &TermId, done: Option<Result<T, ErrorBody>>) {
    if let Some(Err(err)) = done {
        tracing::warn!(terminal = %id, error = %err.message, "cannot record the terminal {what}");
    }
}

/// Whether a status record moving from word `before` to `after` is a state transition (a working agent has edited
/// the checkout by the time it is done or blocked, D36); a message or generation update within one word is not.
fn transition(before: Option<Word>, after: Option<Word>) -> bool {
    before != after
}

fn unchanged<T>(value: T) -> Outcome<T> {
    Outcome {
        value,
        events: Vec::new(),
    }
}

impl Records for Model {
    fn terminals(&self) -> Vec<TerminalRec> {
        let guard = self.lock();
        let ended = &guard.slot.ended;
        guard
            .as_ref()
            .map_or(ended, |model| &model.workspace().terminals)
            .clone()
    }

    fn add(&self, rec: TerminalRec) -> Result<EnvPath, ErrorBody> {
        let (id, start) = (rec.id.clone(), rec.worktree.clone());
        self.change(|model| {
            let added = model.record_terminal(rec)?;
            let joined = model.workspace().terminals.iter().find(|t| t.id == id);
            Ok(Outcome {
                value: joined.map_or_else(|| start.clone(), |t| t.worktree.clone()),
                events: added.events,
            })
        })
        .unwrap_or(Ok(start))
    }

    fn place(&self, folder: &str) -> Place {
        let guard = self.lock();
        guard.as_ref().map(|model| model.place_of(folder)).unwrap_or_default()
    }

    fn remove(&self, id: &TermId) -> Result<(), ErrorBody> {
        self.change(|model| model.forget_terminal(id)).unwrap_or(Ok(()))
    }

    fn close(&self, id: &TermId, now_ms: u64) -> Result<(), ErrorBody> {
        let limits = self.closed_limits();
        self.change(|model| model.close_terminal(id, now_ms, limits))
            .unwrap_or(Ok(()))
    }

    fn end(&self, id: &TermId, state: TermState) -> Result<(), ErrorBody> {
        self.change(|model| {
            model
                .set_terminal_states(|rec| (rec.id == *id && rec.state == TermState::Running).then(|| state.clone()))
                .map(|_| unchanged(()))
        })
        .unwrap_or(Ok(()))
    }

    fn update(&self, id: &TermId, change: &mut dyn FnMut(&mut TerminalRec)) -> Result<(), ErrorBody> {
        self.change(|model| model.update_terminal(id, change)).unwrap_or(Ok(()))
    }

    fn update_all(&self, change: &mut dyn FnMut(&mut TerminalRec) -> bool) -> Result<(), ErrorBody> {
        Model::update_all(self, change)
    }

    fn set_cwd(&self, id: &TermId, cwd: &str) {
        let done = self.change(|model| model.set_terminal_cwd(id, cwd).map(unchanged));
        cosmetic("cwd", id, done);
        self.git.cwd(id, cwd);
    }

    fn command_finished(&self, id: &TermId) {
        self.git.command_finished(id);
    }

    fn set_title(&self, id: &TermId, title: Option<&str>) -> Result<(), ErrorBody> {
        self.change(|model| model.rename_terminal(id, title).map(unchanged))
            .map_or(Ok(()), |done| done.map(drop))
    }

    fn move_to(&self, id: &TermId, order: usize) -> Result<(), ErrorBody> {
        self.change(|model| model.move_terminal(id, order))
            .map_or(Ok(()), |done| done.map(drop))
    }

    fn move_to_worktree(&self, id: &TermId, worktree: &EnvPath) -> Result<(), ErrorBody> {
        self.change(|model| model.move_to_worktree(id, worktree))
            .map_or(Ok(()), |done| done.map(drop))
    }

    fn set_status(&self, id: &TermId, status: &AgentStatus) {
        let done = self.change(|model| {
            let before = model
                .workspace()
                .terminals
                .iter()
                .find(|t| t.id == *id)
                .map(|t| t.status.word);
            let changed = model.set_terminal_status(id, status)?;
            Ok(unchanged(
                changed && before.is_some_and(|word| transition(word, status.word)),
            ))
        });
        if matches!(done, Some(Ok(true))) {
            self.git.command_finished(id);
        }
        cosmetic("status", id, done);
    }

    fn set_session(&self, id: &TermId, session: &str) {
        let done = self.change(|model| model.set_agent_session(id, session).map(unchanged));
        cosmetic("session id", id, done);
    }
}

/// The wire event of a model change.
fn upsert_or_remove(event: &ProjectEvent) -> EventBody {
    match event {
        ProjectEvent::Upsert { project } => EventBody::Upsert {
            kind: RecordKind::Project,
            value: serde_json::to_value(project).unwrap_or(Value::Null),
        },
        ProjectEvent::Remove { id } => EventBody::Remove {
            kind: RecordKind::Project,
            id: id.as_str().to_owned(),
        },
        ProjectEvent::UpsertWorktree { worktree } => EventBody::Upsert {
            kind: RecordKind::Worktree,
            value: serde_json::to_value(worktree).unwrap_or(Value::Null),
        },
        ProjectEvent::RemoveWorktree { id } => EventBody::Remove {
            kind: RecordKind::Worktree,
            id: id.as_str().to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_word_change_is_a_transition() {
        assert!(transition(Some(Word::Working), Some(Word::Done)));
        assert!(transition(Some(Word::Done), None));
        assert!(!transition(Some(Word::Working), Some(Word::Working)));
        assert!(!transition(None, None));
    }
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod flush_tests;

#[cfg(test)]
#[path = "model_random_tests.rs"]
mod random_tests;
