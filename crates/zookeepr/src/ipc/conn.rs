//! One client connection: its outbound queue, its reader thread (frames → dispatch) and its writer thread
//! (queue → socket) (PLAN §Threading model). A frame error closes only this connection; a queue past its cap
//! shuts the socket down, which also unblocks a writer stuck on a full socket buffer.
//!
//! Attach streams (M1.T9) share the queue: their frames do not count toward the stream-0 cap (their own flow
//! bounds them), and a paint is followed by a notice the writer runs once the paint is on the socket. Stream
//! frames from the client go to the terminal registry; the connection's end detaches its streams.

use std::io::{BufReader, BufWriter, Write};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use serde::Serialize;
use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::frame::{Kind, Origin, encode_msg, read_frame};
use zookeepr_proto::handshake::Role;
use zookeepr_proto::model::ProjectEvent;
use zookeepr_proto::msg::{EventBody, RecordKind, Response};

use super::hub::ClientId;
use super::platform::{self, Stream};
use super::server::Shared;
use crate::core::app;
use crate::core::dispatch::{
    Action, Conn, Ctx, Outbound, ProjectOp, ProjectRemoved, TermOp, activate_reply, clock_reply, decode, done, on_msg,
    prefs_reply, result, snapshot,
};
use crate::core::queue::{OutQueue, Pop, Push};
use crate::term::attach::Outlet;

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
    fn new(cap: usize, sock: Stream) -> Self {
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
    fn next(&self, block: bool) -> Pop<Out> {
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

fn read_loop(id: ClientId, sock: Stream, queue: &Arc<ClientQueue>, shared: &Shared) {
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
    shared: &Shared,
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
        let action = shared.hub.decide(id, |live, app| {
            let ctx = Ctx {
                info: &shared.info,
                live,
                draining: shared.draining.load(Ordering::Acquire),
                test_clock: shared.test_clock(),
                app,
            };
            let action = on_msg(conn, msg, &ctx);
            (action, conn.role())
        });
        if !perform(id, conn.role(), action, queue, shared) {
            queue.kill();
            return;
        }
    }
}

fn reply(queue: &ClientQueue, response: Response) -> bool {
    encode(&Outbound::Response(response)).is_some_and(|frame| queue.push(frame))
}

/// Performs a decided action; `false` closes the connection.
fn perform(id: ClientId, role: Option<Role>, action: Action, queue: &Arc<ClientQueue>, shared: &Shared) -> bool {
    match action {
        Action::Terminal { id: request, op } => terminal(id, role, request, op, queue, shared),
        Action::Project { id: request, op } => reply(queue, project(request, op, shared)),
        Action::Send(out) => encode(&out).is_some_and(|frame| queue.push(frame)),
        Action::Prefs { id: request, push } => reply(queue, prefs_reply(request, shared.apply_prefs(push))),
        Action::View { id: request, view } => {
            shared.hub.set_view(id, view);
            reply(queue, done(request))
        }
        Action::Activate { id: request, target } => {
            let shown = shared.hub.to_app(&EventBody::AppActivate(target));
            reply(queue, activate_reply(request, shown))
        }
        Action::Subscribe { id: request } => {
            shared.hub.subscribe(id, |seq| {
                encode(&Outbound::Response(snapshot(request, seq, &shared.info)))
            });
            true
        }
        Action::Stop { reply: response, kind } => {
            let sent = reply(queue, response);
            shared.request_stop(kind);
            sent
        }
        Action::AdvanceClock { id: request, ms } => {
            let now = shared.clock.advance(ms);
            shared.sync_timers();
            reply(queue, clock_reply(request, now))
        }
        Action::Close(reason) => {
            tracing::debug!(client = id, %reason, "closing client after a protocol error");
            false
        }
    }
}

/// Performs a `project.*` request on the workspace model; its events are published before the reply, so a
/// subscriber sees the change no later than the caller.
fn project(request: u64, op: ProjectOp, shared: &Shared) -> Response {
    let mut guard = shared.projects.lock().unwrap_or_else(PoisonError::into_inner);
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
        ProjectOp::Add(params) => model
            .add_project(&params.path, params.name.as_deref(), params.folder)
            .map(|done| {
                let focused = params.focus
                    && shared.hub.to_app(&app::focus_requested(
                        &shared.info.env.id,
                        Some(done.value.project.id.clone()),
                        None,
                        None,
                    ));
                let value = serde_json::to_value(&done.value).map(|mut value| {
                    value["focused"] = Value::Bool(focused);
                    value
                });
                (value, done.events)
            }),
        ProjectOp::Remove(params) => model.remove_project(&params.id).map(|done| {
            let removed = ProjectRemoved {
                removed: true,
                terminals_closed: done.value,
            };
            (serde_json::to_value(removed), done.events)
        }),
        ProjectOp::Update(params) => model
            .update_project_order(&params.id, params.order)
            .map(|done| (Ok(Value::Object(serde_json::Map::new())), done.events)),
    };
    drop(guard);
    match outcome {
        Ok((value, events)) => {
            for event in &events {
                shared.hub.publish(&upsert_or_remove(event));
            }
            result(
                request,
                value.map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string())),
            )
        }
        Err(err) => result::<Value>(request, Err(err)),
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
    }
}

/// Performs a `terminal.*` request of connection `id` on the registry.
fn terminal(
    id: ClientId,
    role: Option<Role>,
    request: u64,
    op: TermOp,
    queue: &Arc<ClientQueue>,
    shared: &Shared,
) -> bool {
    let terminals = &shared.terminals;
    match op {
        TermOp::New(params) => {
            let focus = params.focus;
            let (settings, display) = shared.prefs_now();
            let created = terminals.create(params, &settings, display.as_ref());
            if focus && let Ok(info) = &created {
                let body = app::focus_requested(&shared.info.env.id, None, None, Some(info.id.clone()));
                shared.hub.to_app(&body);
            }
            reply(queue, result(request, created))
        }
        TermOp::List => reply(queue, result(request, Ok(terminals.list()))),
        TermOp::Read(params) => reply(queue, result(request, terminals.read(&params))),
        TermOp::Kill(params) => match terminals.kill(&params) {
            Ok(()) => reply(queue, done(request)),
            Err(err) => reply(queue, result::<Value>(request, Err(err))),
        },
        TermOp::Close(params) => reply(queue, result(request, terminals.close(&params))),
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
