//! IO shell of `worktree.create`, `worktree.remove` (long operations, M2.P1, P6, P9) and `worktree.branches`: the
//! project and target come from the workspace model, the flows in `worktree::{create, remove, branches}` run git
//! through the daemon's runner under the project's mutation lock, the resulting listing is applied to the model,
//! and the final result goes to the requester (if it is still connected), to `op.result` and as `op.done`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use zookeepr_proto::msg::Activate;

use serde::Serialize;
use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::ids::{OpId, ProjectId, TerminalId};
use zookeepr_proto::model::{Creator, EnvPath, ProjectKind, Worktree, worktree_id};
use zookeepr_proto::msg::{EventBody, OpDone, OpOutcome, Reply, Response, TerminalNew};
use zookeepr_proto::worktree::{
    Branches, WorktreeBranches, WorktreeCreate, WorktreeCreated, WorktreeRemove, WorktreeRemoved,
};

use super::{Git, Scope, folders, lock};
use crate::core::dispatch::LongOp;
use crate::core::list_order::RecordReply;
use crate::exec::{ExecError, ExecOutput, ExecRequest};
use crate::git::porcelain;
use crate::git::run::GitIo;
use crate::git::{Runner, list};
use crate::ipc::agent_ops;
use crate::ipc::agent_update;
use crate::ipc::clones;
use crate::ipc::conn::{ClientQueue, encode};
use crate::ipc::hub::{ClientId, Focused, Work};
use crate::ipc::server::Shared;
use crate::model::{PathStyle, Workspace, contains, no_worktrees, normalize};
use crate::term::ExitWait;
use crate::worktree::{self, branches, create, remove, select};

/// The daemon's git for the flows: its runner, and real pauses.
struct Live<'a>(&'a Runner);

impl GitIo for Live<'_> {
    fn run(&mut self, req: ExecRequest) -> Result<ExecOutput, ExecError> {
        (self.0)(req)
    }

    fn pause(&mut self, wait: Duration) {
        thread::sleep(wait);
    }
}

/// Whether anything (a file, a directory, a dangling link) is at `path`.
fn exists(path: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn internal(err: impl std::fmt::Display) -> ErrorBody {
    ErrorBody::new(ErrorCode::Internal, err.to_string())
}

fn value<T: Serialize>(v: &T) -> Result<Value, ErrorBody> {
    serde_json::to_value(v).map_err(internal)
}

fn style(ws: &Workspace) -> PathStyle {
    PathStyle::of(&ws.env, cfg!(windows))
}

/// The caller's place in `ws`: its terminal's worktree, else its cwd.
fn place(ws: &Workspace, caller: &Caller) -> Option<EnvPath> {
    caller
        .terminal
        .as_ref()
        .and_then(|t| ws.terminals.iter().find(|r| r.id == *t))
        .map(|r| r.worktree.clone())
        .or_else(|| caller.cwd.as_deref().and_then(|cwd| ws.normalize_path(cwd).ok()))
}

/// The git project a create targets: `project`, else the one holding the caller. A folder project is refused with
/// what it lacks (R13).
fn target_project(ws: &Workspace, project: Option<&str>, caller: &Caller) -> Result<(ProjectId, String), ErrorBody> {
    let at = match project {
        Some(reference) => ws.resolve(reference)?,
        None => {
            let place = place(ws, caller);
            let records = ws.worktrees(None)?;
            let held = place.and_then(|p| select::holding(style(ws), &records, p.as_str()).map(|w| w.project.clone()));
            let id = held.ok_or_else(|| {
                ErrorBody::new(
                    ErrorCode::ProjectNotFound,
                    "no project given, and the caller is in none",
                )
                .with_hint("pass --project")
            })?;
            ws.resolve(id.as_str())?
        }
    };
    let p = &ws.projects[at];
    if p.kind != ProjectKind::Git {
        return Err(no_worktrees(p));
    }
    Ok((p.id.clone(), p.root.as_str().to_owned()))
}

impl Git {
    /// The mutation lock of the project at `root` (PLAN "Git command table": one mutation per project).
    fn mutation(&self, root: &str) -> Arc<Mutex<()>> {
        let mut locks = lock(&self.mutations);
        Arc::clone(locks.entry(root.to_owned()).or_default())
    }

    /// Applies a fresh listing of the project at `root` to the model (terminals of vanished worktrees end) and
    /// returns the record of the worktree at `path` (git's or the model's spelling).
    fn adopt(
        &self,
        shared: &Shared,
        root: &str,
        listing: &[porcelain::Worktree],
        path: &str,
    ) -> Result<Worktree, ErrorBody> {
        let mut guard = shared.projects.lock();
        let model = guard.as_mut().ok_or_else(|| shared.no_model())?;
        let ws = model.workspace();
        let id = ws
            .projects
            .iter()
            .find(|p| p.root.as_str() == root)
            .map(|p| p.id.as_str().to_owned())
            .ok_or_else(|| ErrorBody::new(ErrorCode::ProjectNotFound, format!("the project at {root} was removed")))?;
        let wanted = normalize(style(ws), path).map(|p| worktree_id(&ws.env, &EnvPath(p)));
        let synced = model.sync_worktrees(&id, &list::listed(listing))?;
        // Refreshes asked for before this listing may have listed before it (`Git::apply`).
        *lock(&self.adopted).entry(root.to_owned()).or_default() += 1;
        let record = model
            .worktrees(Some(&id))?
            .into_iter()
            .find(|w| wanted.as_ref().is_ok_and(|want| w.id == *want));
        // Published under the model lock, so every client sees model changes in the order they were made.
        shared.projects.publish(&synced.events);
        drop(guard);
        shared.terminals.discard(&synced.value, ExitWait::real(Duration::ZERO));
        lock(&self.listed).insert(root.to_owned());
        self.refresh(root, Scope::Project, None);
        record.ok_or_else(|| internal(format!("git does not list {path}")))
    }

    /// `worktree.create`. An `--agent` is planned before git is touched (a missing harness creates nothing, R8) and
    /// started in its own tab in the new or reused worktree (M3.A12), recorded as created by `by`.
    fn create(
        &self,
        shared: &Shared,
        params: &WorktreeCreate,
        caller: &Caller,
        by: &Creator,
        from: ClientId,
    ) -> Result<Value, ErrorBody> {
        self.settle(shared, &folders::waiting(shared, params.project.as_deref()));
        let (project, root, style) = {
            let guard = shared.projects.lock();
            let ws = guard.as_ref().ok_or_else(|| shared.no_model())?.workspace();
            let (project, root) = target_project(ws, params.project.as_deref(), caller)?;
            (project, root, style(ws))
        };
        create::requested(params)?;
        let agent = match &params.agent {
            Some(key) => Some(agent_ops::plan(
                shared,
                key,
                params.prompt.as_deref(),
                &[],
                Some(root.as_str()),
            )?),
            None => None,
        };
        shared.holds.before_create();
        let mutation = self.mutation(&root);
        let held = lock(&mutation);
        let repo = create::Repo { root: &root, style };
        let made = create::create(&mut Live(&self.run), exists, repo, params)?;
        let worktree = self.adopt(shared, &root, &made.listing, &made.path);
        drop(held);
        let mut worktree = worktree?;
        // A worktree removed from the list comes back when it is picked as an existing checkout (user 2026-12-15).
        if worktree.hidden {
            let mut guard = shared.projects.lock();
            let model = guard.as_mut().ok_or_else(|| shared.no_model())?;
            let done = model.set_worktree_hidden(worktree.id.as_str(), false)?;
            shared.projects.publish(&done.events);
            drop(guard);
            worktree.hidden = false;
        }
        // The preflight planned against the project root; the injection (a Claude statusline reads the checkout's own
        // settings) and the command line are decided again for the checkout the agent really starts in.
        let agent_terminal = match (&agent, &params.agent) {
            (Some(_), Some(key)) => {
                let path = worktree.path.as_str();
                let (harness, plan) = agent_ops::plan(shared, key, params.prompt.as_deref(), &[], Some(path))?;
                let new = TerminalNew {
                    cwd: Some(path.to_owned()),
                    ..TerminalNew::default()
                };
                Some(agent_ops::start(shared, harness, &plan, new, false, by.clone())?.id)
            }
            _ => None,
        };
        let focused = if params.focus {
            let target = Activate {
                project: Some(project),
                worktree: Some(worktree.id.clone()),
                terminal: agent_terminal.clone(),
            };
            shared.hub.focus(from, &shared.info.env.id, target)
        } else {
            Focused::default()
        };
        value(&WorktreeCreated {
            created: made.created,
            branch_created: made.branch_created,
            base: made.base,
            fetched: made.fetched,
            worktree,
            agent_terminal,
            persistence: shared.info.persistence(shared.hub.live()),
            focused: focused.focused,
            focus: focused.outcome,
        })
    }

    /// Forgets the terminal records of the worktree at `path` and ends their programs, waiting at most `wait` on
    /// the daemon clock (the `worktree.remove.wait_exit` hold counts them as running); whether every program
    /// exited. The closed ids go to `closed`.
    fn close_terminals(
        shared: &Shared,
        path: &EnvPath,
        stop_busy: bool,
        wait: Duration,
        closed: &mut Vec<TerminalId>,
    ) -> Result<bool, ErrorBody> {
        let ids = shared.projects.take_for_removal(path, stop_busy)?;
        let now = || shared.clock.mono_ms();
        let held = || shared.holds.exit_wait_held();
        let wait = ExitWait {
            within: wait,
            clock: Some(&now),
            held: Some(&held),
        };
        let exited = shared.terminals.discard(&ids, wait);
        *closed = ids;
        Ok(exited)
    }

    /// `worktree.remove`.
    fn remove(&self, shared: &Shared, params: &WorktreeRemove, caller: &Caller) -> Result<Value, ErrorBody> {
        self.read_branches(shared, Some(&params.id), caller);
        let (root, path, default_branch, style, inside, main) = {
            let guard = shared.projects.lock();
            let ws = guard.as_ref().ok_or_else(|| shared.no_model())?.workspace();
            let records = ws.worktrees(None)?;
            let place = place(ws, caller);
            let cwd = caller.cwd.as_deref().and_then(|c| ws.normalize_path(c).ok());
            let resolve_project = |r: &str| ws.resolve(r).ok().map(|at| ws.projects[at].id.clone());
            let scope = select::Scope {
                records: &records,
                style: style(ws),
                project: &resolve_project,
                place: place.as_ref().map(EnvPath::as_str),
                cwd: caller.cwd.as_deref(),
            };
            let w = select::select(&scope, &params.id)?;
            let p = ws.resolve(w.project.as_str())?;
            let in_terminal = caller
                .terminal
                .as_ref()
                .and_then(|t| ws.terminals.iter().find(|r| r.id == *t))
                .is_some_and(|r| r.worktree == w.path);
            let in_cwd = cwd.is_some_and(|c| contains(ws.style(), w.path.as_str(), c.as_str()));
            let p = &ws.projects[p];
            (
                p.root.as_str().to_owned(),
                w.path.clone(),
                p.default_branch.clone(),
                style(ws),
                in_terminal || in_cwd,
                w.main,
            )
        };
        if main {
            // Folder projects never reach git (D37); a git main checkout is refused the same way.
            return Err(ErrorBody::new(
                ErrorCode::IsMainWorktree,
                format!("{path} is the main checkout", path = path.as_str()),
            ));
        }
        let mutation = self.mutation(&root);
        let held = lock(&mutation);
        let target = remove::Target {
            root: &root,
            path: path.as_str(),
            style,
            default_branch: default_branch.as_deref(),
            caller_inside: inside,
        };
        let mut closed = Vec::new();
        // Its terminals stop with it once git's guards pass: `busy` while one of its agents works or waits, unless
        // `stop_busy`.
        let done = remove::remove(&mut Live(&self.run), exists, target, params, |wait| {
            Self::close_terminals(shared, &path, params.stop_busy, wait, &mut closed)
        });
        let removed = match done {
            Ok(removed) => removed,
            Err(err) => {
                drop(held);
                if !closed.is_empty() {
                    self.refresh(&root, Scope::Project, None);
                }
                return Err(err);
            }
        };
        match &removed.listing {
            Some(listing) => {
                // The removed worktree is no longer listed, so no record comes back.
                let _ = self.adopt(shared, &root, listing, path.as_str());
            }
            None => self.refresh(&root, Scope::Project, None),
        }
        drop(held);
        value(&WorktreeRemoved {
            removed: true,
            terminals_closed: closed,
            branch: removed.branch,
            branch_deleted: removed.branch_deleted,
            branch_kept_reason: removed.branch_kept_reason,
            warnings: removed.warnings,
            leftover_path: removed.leftover_path.map(EnvPath),
        })
    }

    /// `worktree.branches`: G3 and G4 now, and the default base without fetching.
    pub(crate) fn branches(&self, shared: &Shared, params: &WorktreeBranches) -> Result<Value, ErrorBody> {
        let (root, env, style) = {
            let guard = shared.projects.lock();
            let ws = guard.as_ref().ok_or_else(|| shared.no_model())?.workspace();
            let (_, root) = target_project(ws, Some(&params.project), &Caller::default())?;
            (root, ws.env.clone(), style(ws))
        };
        let mut io = Live(&self.run);
        let listing = worktree::listing(&mut io, &root)?;
        let out = io
            .run(crate::git::script::refs_request(&root))
            .map_err(|e| crate::git::resolve::failure("for-each-ref", &e))?;
        let refs =
            crate::git::script::refs_result(&out).ok_or_else(|| crate::git::resolve::exited("for-each-ref", &out))?;
        let base = create::default_base(create::probe(&mut io, &root).as_deref(), &listing)
            .map_or_else(|| "HEAD".to_owned(), |b| b.name());
        // The model takes this fresher listing too (a worktree listed midway through `git worktree add` is
        // complete now); the main checkout's record is always there.
        if let Err(err) = self.adopt(shared, &root, &listing, &root) {
            tracing::warn!(%root, error = %err.message, "cannot apply the listing of worktree.branches");
        }
        let id_of = |p: &str| normalize(style, p).ok().map(|p| worktree_id(&env, &EnvPath(p)));
        value(&Branches {
            base,
            branches: branches::branches(&listing, &refs, id_of),
        })
    }

    /// Starts long operation `op` for request `request` of the client behind `queue`: the op id goes out now, the
    /// result when the operation ends, on its own thread; the admitted `work` is pending until then. `false` when
    /// the client is gone.
    pub(crate) fn start_long(
        &self,
        (client_id, request): (ClientId, u64),
        op: LongOp,
        work: Option<Work>,
        queue: &Arc<ClientQueue>,
    ) -> bool {
        let send = move |queue: &ClientQueue, reply: Reply| {
            encode(&crate::core::dispatch::Outbound::Response(Response {
                id: request,
                reply,
            }))
            .is_some_and(|frame| queue.push(frame))
        };
        let Some(shared) = self.shared() else {
            return send(queue, Reply::Err(crate::core::dispatch::shutting_down()));
        };
        let id = lock(&shared.ops).start(op.method(), shared.clock.wall_ms());
        let sent = send(queue, Reply::Op(id.clone()));
        let client = Arc::clone(queue);
        let worker = Arc::clone(&shared);
        let op_id = id.clone();
        let started = thread::Builder::new().name("zk-op".to_owned()).spawn(move || {
            let outcome = match &op {
                LongOp::WorktreeCreate { params, caller, by } => {
                    worker.git.create(&worker, params, caller, by, client_id)
                }
                LongOp::WorktreeRemove { params, caller } => worker.git.remove(&worker, params, caller),
                LongOp::ProjectClone(params, by) => clones::clone(&worker, &op_id, params, *by == Creator::App),
                LongOp::AgentUpdate(params) => agent_update::update(&worker, params).and_then(|done| value(&done)),
            };
            drop(work);
            match outcome {
                Ok(value) if matches!(op, LongOp::WorktreeCreate { .. }) => {
                    recorded(
                        &worker,
                        (client_id, request),
                        RecordReply::CreatedWorktree,
                        &op_id,
                        value,
                    );
                }
                Ok(value) if matches!(op, LongOp::ProjectClone(..)) => {
                    recorded(&worker, (client_id, request), RecordReply::AddedProject, &op_id, value);
                }
                outcome => finish(&worker, &op_id, outcome, &|reply| send(&client, reply)),
            }
        });
        if let Err(err) = started {
            tracing::error!(%err, "cannot start a long operation");
            let failed = Err(internal(format!("cannot start the operation: {err}")));
            finish(&shared, &id, failed, &|reply| send(queue, reply));
        }
        sent
    }
}

/// A created worktree or a cloned project: the requester's reply and then `op.done`, both with the record as it is when they
/// are queued ([`Shared::reply_record`]).
fn recorded(shared: &Shared, (id, request): (ClientId, u64), record: RecordReply, op: &OpId, value: Value) {
    let response = Response {
        id: request,
        reply: Reply::Ok(value),
    };
    // The requester may have left; `op.done` is told all the same.
    shared.reply_record(id, record, response, Some(op));
}

/// Records `op`'s outcome, tells subscribers (`op.done`) and answers the requester.
pub(in crate::ipc::server) fn finish(
    shared: &Shared,
    op: &OpId,
    outcome: Result<Value, ErrorBody>,
    answer: &dyn Fn(Reply) -> bool,
) {
    let (stored, reply) = match outcome {
        Ok(v) => (OpOutcome::Ok(v.clone()), Reply::Ok(v)),
        Err(e) => (OpOutcome::Err(e.clone()), Reply::Err(e)),
    };
    lock(&shared.ops).finish(op, stored.clone(), shared.clock.wall_ms());
    shared.hub.publish(&EventBody::OpDone(OpDone {
        op: op.clone(),
        outcome: stored,
    }));
    // The requester may have left; the result stays fetchable with `op.result`.
    let _ = answer(reply);
}

/// The per-project mutation locks, keyed by project root.
pub(super) type Mutations = Mutex<HashMap<String, Arc<Mutex<()>>>>;
