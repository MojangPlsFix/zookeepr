//! One client connection: its outbound queue ([`queue`]), its reader thread (frames → dispatch) and its writer thread
//! (queue → socket) (PLAN §Threading model). A frame error closes only this connection.
//!
//! Attach streams (M1.T9) share the queue: their frames do not count toward the stream-0 cap (their own flow
//! bounds them), and a paint is followed by a notice the writer runs once the paint is on the socket. Stream
//! frames from the client go to the terminal registry; the connection's end detaches its streams. What a request does
//! is in [`perform`].

mod perform;
mod projects;
mod queue;

use std::io::{BufReader, BufWriter, Write};
use std::sync::Arc;
use std::thread;

use zookeepr_proto::app_ask::ANSWERS;
use zookeepr_proto::frame::{Kind, Origin, read_frame};
use zookeepr_proto::handshake::{Handshake, LOCAL_APP, Role};
use zookeepr_proto::msg::ClientMsg;

use super::hub::ClientId;
use super::platform::{self, Stream};
use super::server::Shared;
use crate::core::dispatch::{Action, Conn, Ctx, Outbound, decode, on_msg};
use crate::core::queue::Pop;

use perform::perform;
pub(crate) use queue::{ClientQueue, Out, encode};

/// Stack size of every client thread (PLAN §Threading model).
pub(crate) const CLIENT_STACK: usize = 128 << 10;

/// Socket read buffer: one syscall usually covers many small requests.
const READ_BUF: usize = 64 << 10;

/// Registers an accepted client and starts its writer and reader threads.
pub(crate) fn spawn(stream: Stream, shared: &Arc<Shared>) -> std::io::Result<()> {
    let read_half = platform::sys_try_clone(&stream)?;
    let write_half = platform::sys_try_clone(&stream)?;
    let queue = Arc::new(ClientQueue::new(shared.cap, stream, Arc::clone(&shared.clock)));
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
            if shared.hub.remove(id) {
                shared.hub.publish_core(&shared.info);
            }
            // The app may be the one that left (EOF clears its `app.view`).
            shared.view_changed();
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
        let back = queue.heard();
        if frame.kind() != Kind::Msg {
            // DATA, CREDIT, RESIZE, FOCUS and CLOSE address this connection's attach streams.
            let cell = if frame.kind() == Kind::Resize {
                shared.cell(id)
            } else {
                (0, 0)
            };
            shared.terminals.frame(id, frame, cell);
            if back {
                shared.looks_again(id);
            }
            continue;
        }
        let msg = decode(frame.payload());
        let app = match &msg {
            Ok(ClientMsg::Hello(hello)) if hello.client == Role::App => {
                if hello.features.iter().any(|f| f == ANSWERS) {
                    shared.hub.answers(id);
                }
                if hello.features.iter().any(|f| f == LOCAL_APP) {
                    shared.hub.local(id);
                }
                hello.app.clone()
            }
            _ => None,
        };
        let decided = shared.hub.decide(id, |live, draining, app| {
            let ctx = Ctx {
                info: &shared.info,
                harnesses: &|| shared.agents.harnesses(),
                live,
                now_ms: shared.clock.mono_ms(),
                draining,
                test_clock: shared.test_clock(),
                app,
            };
            let action = on_msg(conn, msg, &ctx);
            let admission = action.admission();
            (action, conn.role(), admission)
        });
        // A newer connection of its app took over: nothing it still sends is carried out.
        let Some((action, work)) = decided else {
            queue.kill();
            return;
        };
        // Before the answer goes out, so nothing of the app's older connection happens after it.
        if let Some(app) = app
            && !take_over(id, &app, shared)
        {
            queue.kill();
            return;
        }
        let keepalive = matches!(&action, Action::Send(Outbound::Handshake(Handshake::Welcome(_))))
            && conn.role() == Some(Role::Keepalive);
        if !perform(id, conn.role(), action, work, queue, shared) {
            queue.kill();
            return;
        }
        if back {
            shared.looks_again(id);
        }
        if keepalive {
            super::linger::login_came(shared);
        }
    }
}

/// Client `id` said hello as the running app `app`: that app's older connections are closed, their streams first.
/// `false` when a newer one of it is there already, so `id` is the late one.
fn take_over(id: ClientId, app: &str, shared: &Shared) -> bool {
    let Some(older) = shared.hub.claim(id, app) else {
        tracing::info!(client = id, "closing a late connection of the app");
        return false;
    };
    for (old, queue) in older {
        tracing::info!(client = old, by = id, "closing the app's older connection");
        shared.terminals.disconnect(old);
        queue.kill();
    }
    true
}
