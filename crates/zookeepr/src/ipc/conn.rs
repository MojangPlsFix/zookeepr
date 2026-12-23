//! One client connection: its outbound queue, its reader thread (frames → dispatch) and its writer thread
//! (queue → socket) (PLAN §Threading model). A frame error closes only this connection; a queue past its cap
//! shuts the socket down, which also unblocks a writer stuck on a full socket buffer.
//!
//! Attach streams (M1.T9) share the queue: their frames do not count toward the stream-0 cap (their own flow
//! bounds them), and a paint is followed by a notice the writer runs once the paint is on the socket. Stream
//! frames from the client go to the terminal registry; the connection's end detaches its streams.

use std::io::{BufReader, BufWriter, Write};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use serde::Serialize;
use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::frame::{Kind, Origin, encode_msg, read_frame};
use zookeepr_proto::handshake::Role;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::ProjectView;
use zookeepr_proto::msg::{EventBody, Response, ResumedAll, TERMINAL_LIST};

use super::agent_ops;
use super::agent_update;
use super::agent_verbs;
use super::fs_list;
use super::hub::{ClientId, Work};
use super::platform::{self, Stream};
use super::server::{CLOSE_WAIT, Shared};
use super::term_ops;
use crate::core::app;
use crate::core::dispatch::{
    Action, Conn, Ctx, Outbound, PROJECT_LIST, ProjectAdd, ProjectOp, ProjectRemoved, TermOp, activate_reply, aged,
    aged_one, clock_reply, decode, done, notify_reply, on_msg, prefs_reply, result, snapshot,
};
use crate::core::fs_complete;
use crate::core::list_order::{List, RecordReply};
use crate::core::queue::{OutQueue, Pop, Push};
use crate::git::resolve;
use crate::model::{Choices, Outcome};
use crate::term::attach::Outlet;
use crate::term::{ExitWait, control};

/// Stack size of every client thread (PLAN §Threading model).
pub(crate) const CLIENT_STACK: usize = 128 << 10;

/// Socket read buffer: one syscall usually covers many small requests.
const READ_BUF: usize = 64 << 10;

/// Encodes one `MSG` frame. Fails only for a message over the 16 MiB payload cap.
pub(crate) fn encode<T: Serialize>(msg: &T) -> Option<Arc<[u8]>> {
    let mut out = Vec::new();
    match encode_msg(&mut out, msg) {
        Ok(()) => Some(out.into()),
        Err(err) => {
            tracing::error!(%err, "cannot encode a stream-0 message");
            None
        }
    }
}

/// One item for the writer.
pub(crate) enum Out {
    /// A stream-0 frame, counted toward the cap.
    Msg(Arc<[u8]>),
    /// Attach-stream frames.
    Frames(Vec<u8>),
    /// Runs once everything before it is written and flushed.
    Written(Box<dyn FnOnce() + Send>),
}

impl AsRef<[u8]> for Out {
    fn as_ref(&self) -> &[u8] {
        match self {
            Out::Msg(frame) => frame,
            Out::Frames(frames) => frames,
            Out::Written(_) => &[],
        }
    }
}

/// The outbound queue of one client plus the socket handle used to shut it down.
pub(crate) struct ClientQueue {
    queue: Mutex<OutQueue<Out>>,
    ready: Condvar,
    sock: Stream,
}

impl ClientQueue {
    pub(crate) fn new(cap: usize, sock: Stream) -> Self {
        Self {
            queue: Mutex::new(OutQueue::new(cap)),
            ready: Condvar::new(),
            sock,
        }
    }

    fn lock(&self) -> MutexGuard<'_, OutQueue<Out>> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues one encoded stream-0 frame; `false` when the client is gone or was just shut down for passing the
    /// cap.
    pub(crate) fn push(&self, frame: Arc<[u8]>) -> bool {
        let pushed = self.lock().push(Out::Msg(frame));
        self.queued(pushed)
    }

    /// Queues an item outside the cap; `false` when the client is gone.
    fn push_free(&self, item: Out) -> bool {
        let pushed = self.lock().push_free(item);
        self.queued(pushed)
    }

    fn queued(&self, pushed: Push) -> bool {
        match pushed {
            Push::Queued => {
                self.ready.notify_one();
                true
            }
            Push::Overflow => {
                tracing::warn!("client outbound queue passed its cap; shutting the client down");
                self.shut();
                false
            }
            Push::Closed => false,
        }
    }

    /// The next item to write; blocks while the queue is open and empty when `block` is set.
    pub(crate) fn next(&self, block: bool) -> Pop<Out> {
        let mut queue = self.lock();
        loop {
            match queue.pop() {
                Pop::Empty if block => queue = self.ready.wait(queue).unwrap_or_else(PoisonError::into_inner),
                pop => return pop,
            }
        }
    }

    /// Graceful close: the writer flushes what is queued, then shuts the socket down.
    pub(crate) fn close(&self) {
        self.lock().close();
        self.ready.notify_all();
    }

    /// Drops what is queued and shuts the socket down now.
    pub(crate) fn kill(&self) {
        self.lock().kill();
        self.shut();
    }

    fn shut(&self) {
        self.ready.notify_all();
        // An already shut-down or reset socket is the state we want.
        let _ = platform::sys_shutdown(&self.sock);
    }
}

impl Outlet for ClientQueue {
    fn send(&self, frames: Vec<u8>) -> bool {
        self.push_free(Out::Frames(frames))
    }

    fn after_written(&self, done: Box<dyn FnOnce() + Send>) -> bool {
        self.push_free(Out::Written(done))
    }
}

/// Registers an accepted client and starts its writer and reader threads.
pub(crate) fn spawn(stream: Stream, shared: &Arc<Shared>) -> std::io::Result<()> {
    let read_half = platform::sys_try_clone(&stream)?;
    let write_half = platform::sys_try_clone(&stream)?;
    let queue = Arc::new(ClientQueue::new(shared.cap, stream));
    let id = shared.hub.add(Arc::clone(&queue));
    // `just dogfood-check` counts these: a canary core must see no connection while dev workflows run beside it.
    tracing::debug!(client = id, "client connected");
    let started = start_threads(id, read_half, write_half, &queue, shared);
    if started.is_err() {
        queue.kill();
        shared.hub.remove(id);
    }
    started
}

fn start_threads(
    id: ClientId,
    read_half: Stream,
    write_half: Stream,
    queue: &Arc<ClientQueue>,
    shared: &Arc<Shared>,
) -> std::io::Result<()> {
    let writer = {
        let queue = Arc::clone(queue);
        thread::Builder::new()
            .name(format!("zk-client-{id}-w"))
            .stack_size(CLIENT_STACK)
            .spawn(move || write_loop(write_half, &queue))?
    };
    let queue = Arc::clone(queue);
    let shared = Arc::clone(shared);
    // On error the caller kills the queue, which ends the writer.
    thread::Builder::new()
        .name(format!("zk-client-{id}-r"))
        .stack_size(CLIENT_STACK)
        .spawn(move || {
            read_loop(id, read_half, &queue, &shared);
            queue.close();
            if writer.join().is_err() {
                tracing::error!(client = id, "client writer panicked");
            }
            shared.hub.remove(id);
            // The app may be the one that left (EOF clears its `app.view`).
            shared.git.view_changed(&shared);
            shared.usage_view_changed();
            tracing::debug!(client = id, "client disconnected");
        })
        .map(drop)
}

fn write_loop(sock: Stream, queue: &ClientQueue) {
    let mut out = BufWriter::with_capacity(READ_BUF, sock);
    let written = (|| -> std::io::Result<()> {
        loop {
            let item = match queue.next(false) {
                Pop::Item(item) => item,
                Pop::Empty => {
                    out.flush()?;
                    match queue.next(true) {
                        Pop::Item(item) => item,
                        Pop::Empty | Pop::Done => return Ok(()),
                    }
                }
                Pop::Done => return Ok(()),
            };
            match item {
                Out::Msg(frame) => out.write_all(&frame)?,
                Out::Frames(frames) => out.write_all(&frames)?,
                Out::Written(done) => {
                    out.flush()?;
                    done();
                }
            }
        }
    })();
    if written.is_ok() {
        // Graceful close: what was queued goes out before the shutdown.
        let _ = out.flush();
    }
    queue.kill();
}

fn read_loop(id: ClientId, sock: Stream, queue: &Arc<ClientQueue>, shared: &Arc<Shared>) {
    let mut input = BufReader::with_capacity(READ_BUF, sock);
    let mut conn = Conn::default();
    read_frames(id, &mut input, &mut conn, queue, shared);
    // EOF, an error or a close: the connection's attach streams end.
    shared.terminals.disconnect(id);
}

fn read_frames(
    id: ClientId,
    input: &mut BufReader<Stream>,
    conn: &mut Conn,
    queue: &Arc<ClientQueue>,
    shared: &Arc<Shared>,
) {
    loop {
        let frame = match read_frame(input, Origin::Client) {
            Ok(Some(frame)) => frame,
            Ok(None) => return,
            Err(err) => {
                tracing::debug!(client = id, %err, "closing client after a read or protocol error");
                queue.kill();
                return;
            }
        };
        if frame.kind() != Kind::Msg {
            // DATA, CREDIT, RESIZE, FOCUS and CLOSE address this connection's attach streams.
            shared.terminals.frame(id, frame, shared.cell());
            continue;
        }
        let msg = decode(frame.payload());
        let (action, work) = shared.hub.decide(id, |live, draining, app| {
            let ctx = Ctx {
                info: &shared.info,
                harnesses: &|| shared.agents.harnesses(),
                live,
                draining,
                test_clock: shared.test_clock(),
                app,
            };
            let action = on_msg(conn, msg, &ctx);
            let admission = action.admission();
            (action, conn.role(), admission)
        });
        if !perform(id, conn.role(), action, work, queue, shared) {
            queue.kill();
            return;
        }
    }
}

fn reply(queue: &ClientQueue, response: Response) -> bool {
    encode(&Outbound::Response(response)).is_some_and(|frame| queue.push(frame))
}

/// Queues `response` for client `id`, one with a `record` in the order of the events.
fn answer(shared: &Shared, id: ClientId, queue: &ClientQueue, record: Option<RecordReply>, response: Response) -> bool {
    match record {
        Some(record) => shared.reply_record(id, record, response, None),
        None => reply(queue, response),
    }
}

/// Answers request `request` with what `run` returns, on a [`worker`] thread. The reply goes through the client's
/// queue; the admitted `work` stays pending until just before it.
fn offload(
    (id, request): (ClientId, u64),
    queue: &Arc<ClientQueue>,
    shared: &Arc<Shared>,
    work: Option<Work>,
    run: impl FnOnce(&Shared) -> Response + Send + 'static,
) -> bool {
    worker((id, request), queue, shared, move |server, theirs| {
        let response = run(server);
        drop(work);
        reply(theirs, response);
    })
}

/// Runs `job`, which answers request `request`, on a worker thread: git and filesystem waits never hold up the
/// reader, so the link's attach streams keep flowing (M2.G5).
fn worker(
    (id, request): (ClientId, u64),
    queue: &Arc<ClientQueue>,
    shared: &Arc<Shared>,
    job: impl FnOnce(&Shared, &ClientQueue) + Send + 'static,
) -> bool {
    let (theirs, server) = (Arc::clone(queue), Arc::clone(shared));
    let spawned = thread::Builder::new()
        .name(format!("zk-client-{id}-work"))
        .stack_size(CLIENT_STACK)
        .spawn(move || job(&server, &theirs));
    match spawned {
        Ok(_) => true,
        Err(err) => reply(
            queue,
            result::<Value>(
                request,
                Err(ErrorBody::new(
                    ErrorCode::Internal,
                    format!("cannot start a worker: {err}"),
                )),
            ),
        ),
    }
}

/// Performs a decided action, its admitted `work` pending until done; `false` closes the connection.
fn perform(
    id: ClientId,
    role: Option<Role>,
    action: Action,
    work: Option<Work>,
    queue: &Arc<ClientQueue>,
    shared: &Arc<Shared>,
) -> bool {
    match action {
        Action::Terminal { id: request, op } => terminal((id, request), role, op, work, queue, shared),
        Action::Project {
            id: request,
            op: ProjectOp::List,
        } => shared.hub.reply_list(id, List::Projects, || {
            let listed = project(request, ProjectOp::List, shared);
            shared.holds.listed(PROJECT_LIST);
            listed
        }),
        // Git lists first, once; only the model is read again.
        Action::Project {
            id: request,
            op: ProjectOp::WorktreeList(params),
        } => worker((id, request), queue, shared, move |shared, _| {
            shared
                .git
                .before_list(shared, params.project.as_deref(), params.refresh);
            shared.hub.reply_list(id, List::Worktrees, || {
                project(request, ProjectOp::WorktreeList(params.clone()), shared)
            });
        }),
        Action::Project { id: request, op } if op.blocks() => {
            worker((id, request), queue, shared, move |shared, queue| {
                let record = RecordReply::of(&op);
                let response = project(request, op, shared);
                drop(work);
                answer(shared, id, queue, record, response);
            })
        }
        Action::Project { id: request, op } => {
            let record = RecordReply::of(&op);
            answer(shared, id, queue, record, project(request, op, shared))
        }
        Action::Long { id: request, op } => shared.git.start_long((id, request), op, work, queue),
        Action::OpResult { id: request, op } => {
            let poll = shared
                .ops
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .poll(&op, shared.clock.wall_ms());
            reply(queue, result(request, poll))
        }
        // A `core.status` here was read under the lock already released: a `core` event published since reaches the
        // client first, so a subscriber takes what those events carry from them, never from this reply. Queuing under
        // that lock would send `welcome` before its role is recorded.
        Action::Send(out) => encode(&out).is_some_and(|frame| queue.push(frame)),
        Action::Prefs { id: request, push } => reply(queue, prefs_reply(request, shared.apply_prefs(push))),
        Action::View { id: request, view } => {
            // The view first: a completion arriving between the two judges the terminal watched, not unseen.
            shared.hub.set_view(id, view.clone());
            shared.terminals.viewed(&view);
            shared.git.view_changed(shared);
            shared.usage_view_changed();
            shared.agents_viewed();
            reply(queue, done(request))
        }
        Action::Activate { id: request, target } => {
            let shown = shared.hub.to_app(&EventBody::AppActivate(target));
            reply(queue, activate_reply(request, shown))
        }
        Action::Notify { id: request, notify } => {
            let shown = shared.hub.to_app(&EventBody::Notify(notify));
            reply(queue, notify_reply(request, shown))
        }
        Action::Status {
            id: request,
            mut status,
            caller,
        } => {
            if let Some(model) = shared.projects.lock().as_ref()
                && let Ok(worktree) = model.workspace().select_worktree("current", &caller)
            {
                status.caller.worktree = Some(worktree.id);
                status.caller.project = Some(worktree.project);
            }
            status.ops = shared
                .ops
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .summaries(shared.clock.wall_ms());
            reply(queue, result(request, Ok(status)))
        }
        Action::Subscribe { id: request } => {
            shared.hub.subscribe(id, |seq, live, resuming| {
                encode(&Outbound::Response(snapshot(
                    request,
                    seq,
                    &shared.info,
                    live,
                    resuming,
                    shared.usage.snapshot(),
                )))
            });
            true
        }
        Action::Stop { reply: response, kind } => {
            let sent = reply(queue, shared.before_stop(kind, response));
            shared.request_stop(kind);
            sent
        }
        Action::AdvanceClock { id: request, ms } => reply(queue, clock_reply(request, shared.advance_clock(ms))),
        Action::Release(request, point) => {
            let released = shared.holds.release(&point);
            reply(queue, result(request, Ok(super::hold::ReleaseResult { released })))
        }
        Action::Complete { id: request, prefix } => offload((id, request), queue, shared, work, move |shared| {
            let home = shared
                .projects
                .lock()
                .as_ref()
                .map(|model| model.workspace().home().to_owned())
                .unwrap_or_default();
            result(
                request,
                fs_complete::plan(cfg!(windows), &home, &prefix).map(|listing| fs_list::complete(&listing)),
            )
        }),
        Action::Skill { id: request, op } => offload((id, request), queue, shared, work, move |shared| {
            result(request, shared.setup.skill(op))
        }),
        Action::Setup { id: request, op } => offload((id, request), queue, shared, work, move |shared| {
            result(request, shared.setup.perform(op))
        }),
        Action::Versions { id: request, params } => offload((id, request), queue, shared, work, move |shared| {
            result(request, agent_update::versions(shared, &params))
        }),
        Action::Usage { id: request, op } => shared.usage_op((id, request), op, queue),
        Action::Errors { id: request, op } => offload((id, request), queue, shared, work, move |shared| {
            result(request, crate::errors::perform(op, &shared.hub))
        }),
        Action::SessionReport { id: request, report } => reply(
            queue,
            result(
                request,
                shared
                    .terminals
                    .typed_report(&report)
                    .map(|()| Value::Object(Default::default())),
            ),
        ),
        Action::Close(reason) => {
            tracing::debug!(client = id, %reason, "closing client after a protocol error");
            false
        }
    }
}

/// The answer to `project.add` once performed: the project plus `focused` (whether the attached app was asked to
/// show it); its events were published by the caller, under the model lock.
fn added(
    request: u64,
    params: &ProjectAdd,
    done: Result<Outcome<ProjectView>, ErrorBody>,
    shared: &Shared,
) -> Response {
    let done = match done {
        Ok(done) => done,
        Err(err) => return result::<Value>(request, Err(err)),
    };
    let focused = params.focus
        && shared.hub.to_app(&app::focus_requested(
            &shared.info.env.id,
            Some(done.value.project.id.clone()),
            None,
            None,
        ));
    let value = serde_json::to_value(&done.value)
        .map(|mut value| {
            value["focused"] = Value::Bool(focused);
            value
        })
        .map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()));
    result(request, value)
}

/// Performs a `project.*` request on the workspace model; its events are published before the reply, so a
/// subscriber sees the change no later than the caller.
fn project(request: u64, op: ProjectOp, shared: &Shared) -> Response {
    // Git runs with no model lock held (M2.G2, G3); a WSL UNC path is refused on every daemon (R6).
    if let ProjectOp::Add(params) = &op {
        if let Some(refused) = resolve::refuse_wsl_unc(&params.path) {
            return result::<Value>(request, Err(refused));
        }
        if !params.folder {
            return added(
                request,
                params,
                shared.git.add(shared, &params.path, params.name.as_deref()),
                shared,
            );
        }
    }
    // A removed project's terminals end once its removal is durable (M2.P7).
    let mut ended: Option<(String, Vec<TerminalId>)> = None;
    // A hidden worktree's terminals end once the change is durable.
    let mut hidden_closed: Vec<TerminalId> = Vec::new();
    let mut guard = shared.projects.lock();
    let Some(model) = guard.as_mut() else {
        return result::<Value>(
            request,
            Err(ErrorBody::new(
                ErrorCode::Internal,
                "this server has no workspace model",
            )),
        );
    };
    let outcome = match op {
        ProjectOp::List => return result(request, Ok(model.list_projects())),
        ProjectOp::Add(params) => {
            let mut done = model.add_project(&params.path, params.name.as_deref(), params.folder);
            if let Ok(done) = &mut done {
                shared.projects.publish(&std::mem::take(&mut done.events));
            }
            drop(guard);
            return added(request, &params, done, shared);
        }
        ProjectOp::Remove(params) => model
            .workspace()
            .resolve(&params.id)
            .map(|at| model.workspace().projects[at].root.as_str().to_owned())
            .and_then(|root| Ok((root, model.remove_project(&params.id, params.force)?)))
            .map(|(root, done)| {
                ended = Some((root, done.value.clone()));
                let removed = ProjectRemoved {
                    removed: true,
                    terminals_closed: done.value,
                };
                (serde_json::to_value(removed), done.events)
            }),
        ProjectOp::Update(params) => model
            .update_project_order(&params.id, params.order)
            .map(|done| (Ok(Value::Object(serde_json::Map::new())), done.events)),
        ProjectOp::WorktreeList(params) => {
            let now = shared.clock.wall_ms();
            let terminals = &model.workspace().terminals;
            return result(
                request,
                model
                    .worktrees(params.project.as_deref())
                    .map(|list| aged(&list, terminals, now)),
            );
        }
        ProjectOp::WorktreeUpdate(params) => model
            .update_worktree_order(&params.id, params.order)
            .map(|done| (Ok(Value::Object(serde_json::Map::new())), done.events)),
        ProjectOp::Rename(params) => model
            .rename_project(
                &params.id,
                params.name.as_deref(),
                Choices {
                    icon: params.icon.as_deref(),
                    color: params.color.as_deref(),
                },
            )
            .map(|done| (serde_json::to_value(done.value), done.events)),
        ProjectOp::WorktreeCurrent(caller) => {
            let now = shared.clock.wall_ms();
            return result(
                request,
                model
                    .workspace()
                    .select_worktree("current", &caller)
                    .map(|w| aged_one(&w, &model.workspace().terminals, now)),
            );
        }
        ProjectOp::WorktreeRename(params, caller) => model
            .workspace()
            .select_worktree(&params.id, &caller)
            .and_then(|w| model.rename_worktree(w.id.as_str(), &params.name))
            .map(|done| (serde_json::to_value(done.value), done.events)),
        ProjectOp::WorktreeMove(params, caller) => model
            .workspace()
            .select_worktree(&params.id, &caller)
            .and_then(|w| model.move_worktree(w.id.as_str(), &params.group))
            .map(|done| (serde_json::to_value(done.value), done.events)),
        ProjectOp::WorktreeHide(params, caller) => {
            model.workspace().select_worktree(&params.id, &caller).and_then(|w| {
                // Hiding stops the worktree's terminals: `busy` while one of its agents works or waits, unless
                // `force`; checked in the lock that hides it, so the set it stops is the set it checked.
                if params.hidden {
                    control::removal_set(&model.workspace().terminals, &w.path, params.force)?;
                }
                let done = model.set_worktree_hidden(w.id.as_str(), params.hidden)?;
                hidden_closed = done.value;
                let record = model.worktrees(None)?.into_iter().find(|r| r.id == w.id);
                Ok((serde_json::to_value(record), done.events))
            })
        }
        ProjectOp::GroupCreate(params, caller) => model
            .workspace()
            .project_or_caller(&params.project, &caller)
            .and_then(|project| {
                model.create_group(
                    &project,
                    &params.name,
                    Choices {
                        icon: params.icon.as_deref(),
                        color: params.color.as_deref(),
                    },
                )
            })
            .map(|done| (serde_json::to_value(done.value), done.events)),
        ProjectOp::GroupRename(params, caller) => model
            .workspace()
            .project_or_caller(&params.project, &caller)
            .and_then(|project| {
                model.rename_group(
                    &project,
                    &params.group,
                    params.name.as_deref(),
                    Choices {
                        icon: params.icon.as_deref(),
                        color: params.color.as_deref(),
                    },
                )
            })
            .map(|done| (serde_json::to_value(done.value), done.events)),
        ProjectOp::GroupRemove(params, caller) => model
            .workspace()
            .project_or_caller(&params.project, &caller)
            .and_then(|project| model.remove_group(&project, &params.group))
            .map(|done| (Ok(serde_json::json!({"removed": true})), done.events)),
        ProjectOp::WorktreeBranches(params) => {
            // Git runs with no model lock held.
            drop(guard);
            return result(request, shared.git.branches(shared, &params));
        }
    };
    // Metadata changes are debounced: the timer publishes them.
    let pending = model.writer().wait_ms();
    if let Ok((_, events)) = &outcome {
        shared.projects.publish(events);
    }
    drop(guard);
    shared.projects.arm_flush(pending);
    if !hidden_closed.is_empty() {
        shared.terminals.discard(&hidden_closed, ExitWait::real(CLOSE_WAIT));
    }
    if let Some((root, terminals)) = ended {
        shared.terminals.discard(&terminals, ExitWait::real(CLOSE_WAIT));
        shared.git.forget(shared, &root);
    }
    match outcome {
        Ok((value, _)) => result(
            request,
            value.map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string())),
        ),
        Err(err) => result::<Value>(request, Err(err)),
    }
}

/// Performs a `terminal.*` request of connection `id` on the registry, its admitted `work` pending until done.
fn terminal(
    (id, request): (ClientId, u64),
    role: Option<Role>,
    op: TermOp,
    work: Option<Work>,
    queue: &Arc<ClientQueue>,
    shared: &Arc<Shared>,
) -> bool {
    let terminals = &shared.terminals;
    match op {
        TermOp::New {
            params,
            by,
            worktree,
            caller,
        } => {
            let focus = params.focus;
            let (settings, display) = shared.prefs_now();
            let created = term_ops::placed(shared, params, worktree.as_deref(), &caller)
                .and_then(|params| terminals.create(params, by, &settings, display.as_ref()));
            // The result carries `focused`: whether the attached app was asked to show the tab (D44).
            let created = created.and_then(|info| {
                let focused = focus
                    && shared.hub.to_app(&app::focus_requested(
                        &shared.info.env.id,
                        None,
                        None,
                        Some(info.id.clone()),
                    ));
                let mut value =
                    serde_json::to_value(info).map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))?;
                value["focused"] = Value::Bool(focused);
                Ok(value)
            });
            shared.reply_record(id, RecordReply::NewTerminal, result(request, created), None)
        }
        TermOp::List(scope, caller) => shared.hub.reply_list(id, List::Terminals, || {
            let listed = result(request, term_ops::listed(shared, &scope, &caller));
            shared.holds.listed(TERMINAL_LIST);
            listed
        }),
        // Off the reader: the plan may wait for the login shell's PATH and run `codex --help` once.
        TermOp::Spawn { params, by, caller } => worker((id, request), queue, shared, move |shared, _| {
            let spawned = result(request, agent_ops::spawn(shared, params, by, &caller));
            drop(work);
            shared.reply_record(id, RecordReply::SpawnedAgent, spawned, None);
        }),
        TermOp::Send(params) => offload((id, request), queue, shared, work, move |shared| {
            result(request, term_ops::send(shared, &params))
        }),
        // Off the reader: up to 8 MiB decoded and written.
        TermOp::PutFile(params) => offload((id, request), queue, shared, work, move |shared| {
            result(request, shared.terminals.put_file(&params))
        }),
        TermOp::Read(params) => reply(queue, result(request, terminals.read(&params))),
        TermOp::AgentList(params, caller) => shared.hub.reply_list(id, List::Agents, || {
            result(request, agent_verbs::list(shared, &params, &caller))
        }),
        TermOp::AgentSend(params) => offload((id, request), queue, shared, work, move |shared| {
            result(request, agent_verbs::send(shared, &params))
        }),
        TermOp::AgentOutput(params) => reply(queue, result(request, agent_verbs::output(shared, &params))),
        // Off the reader: a waiter blocks until the turn ends, its timeout or its client leaves.
        TermOp::AgentWait(params) => offload((id, request), queue, shared, work, move |shared| {
            result(request, agent_verbs::wait(shared, id, &params))
        }),
        // Off the reader: an agent's resume plan may wait for the login shell's PATH, and both wait for a launch
        // round under way.
        TermOp::Resume(params) => offload((id, request), queue, shared, work, move |shared| {
            result(request, shared.resumer.resume_one(shared, &params.id))
        }),
        TermOp::ResumeAll => offload((id, request), queue, shared, work, move |shared| {
            result(
                request,
                shared.resumer.resume_all(shared).map(|resumed| ResumedAll { resumed }),
            )
        }),
        TermOp::Kill(params) => match terminals.kill(&params) {
            Ok(()) => reply(queue, done(request)),
            Err(err) => reply(queue, result::<Value>(request, Err(err))),
        },
        TermOp::Close(params) => reply(queue, result(request, terminals.close_guarded(&params))),
        TermOp::MarkUnread(params) => reply(queue, result(request, terminals.mark_unread(&params.id))),
        TermOp::Update(params) => match terminals.update(&params) {
            Ok(()) => reply(queue, done(request)),
            Err(err) => reply(queue, result::<Value>(request, Err(err))),
        },
        TermOp::Attach(params) => {
            let mut sent = true;
            let outlet: Arc<dyn Outlet> = Arc::clone(queue) as Arc<dyn Outlet>;
            let attached = terminals.attach(id, role, outlet, &params, shared.cell(), |ok| {
                sent = reply(queue, result(request, Ok(ok)));
                sent
            });
            match attached {
                Ok(()) => sent,
                Err(err) => reply(queue, result::<Value>(request, Err(err))),
            }
        }
    }
}
