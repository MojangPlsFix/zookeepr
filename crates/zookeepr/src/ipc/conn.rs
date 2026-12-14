//! One client connection: its outbound queue, its reader thread (frames → dispatch) and its writer thread
//! (queue → socket) (PLAN §Threading model). A frame error closes only this connection; a queue past its cap
//! shuts the socket down, which also unblocks a writer stuck on a full socket buffer.

use std::io::{BufReader, BufWriter, Write};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use serde::Serialize;
use zookeepr_proto::frame::{Kind, Origin, encode_msg, read_frame};

use super::hub::ClientId;
use super::platform::{self, Stream};
use super::server::Shared;
use crate::core::dispatch::{Action, Conn, Ctx, Outbound, clock_reply, decode, on_msg, snapshot};
use crate::core::queue::{OutQueue, Pop, Push};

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

/// The outbound queue of one client plus the socket handle used to shut it down.
pub(crate) struct ClientQueue {
    queue: Mutex<OutQueue<Arc<[u8]>>>,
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

    fn lock(&self) -> MutexGuard<'_, OutQueue<Arc<[u8]>>> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues one encoded frame; `false` when the client is gone or was just shut down for passing the cap.
    pub(crate) fn push(&self, frame: Arc<[u8]>) -> bool {
        let pushed = self.lock().push(frame);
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

    /// The next frame to write; blocks while the queue is open and empty when `block` is set.
    fn next(&self, block: bool) -> Pop<Arc<[u8]>> {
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
            let frame = match queue.next(false) {
                Pop::Item(frame) => frame,
                Pop::Empty => {
                    out.flush()?;
                    match queue.next(true) {
                        Pop::Item(frame) => frame,
                        Pop::Empty | Pop::Done => return Ok(()),
                    }
                }
                Pop::Done => return Ok(()),
            };
            out.write_all(&frame)?;
        }
    })();
    if written.is_ok() {
        // Graceful close: what was queued goes out before the shutdown.
        let _ = out.flush();
    }
    queue.kill();
}

fn read_loop(id: ClientId, sock: Stream, queue: &ClientQueue, shared: &Shared) {
    let mut input = BufReader::with_capacity(READ_BUF, sock);
    let mut conn = Conn::default();
    loop {
        let frame = match read_frame(&mut input, Origin::Client) {
            Ok(Some(frame)) => frame,
            Ok(None) => return,
            Err(err) => {
                tracing::debug!(client = id, %err, "closing client after a read or protocol error");
                queue.kill();
                return;
            }
        };
        if frame.kind() != Kind::Msg {
            // Stream frames (DATA, CREDIT, …) address attachments, which arrive with the terminal subsystem;
            // until then no stream is open and they are dropped.
            continue;
        }
        let msg = decode(frame.payload());
        let action = shared.hub.decide(id, |live| {
            let ctx = Ctx {
                info: &shared.info,
                live,
                draining: shared.draining.load(Ordering::Acquire),
                test_clock: shared.test_clock(),
            };
            let action = on_msg(&mut conn, msg, &ctx);
            (action, conn.role())
        });
        if !perform(id, action, queue, shared) {
            queue.kill();
            return;
        }
    }
}

/// Performs a decided action; `false` closes the connection.
fn perform(id: ClientId, action: Action, queue: &ClientQueue, shared: &Shared) -> bool {
    match action {
        Action::Send(out) => encode(&out).is_some_and(|frame| queue.push(frame)),
        Action::Subscribe { id: request } => {
            shared.hub.subscribe(id, |seq| {
                encode(&Outbound::Response(snapshot(request, seq, &shared.info)))
            });
            true
        }
        Action::Stop { reply, kind } => {
            let sent = encode(&Outbound::Response(reply)).is_some_and(|frame| queue.push(frame));
            shared.request_stop(kind);
            sent
        }
        Action::AdvanceClock { id: request, ms } => {
            let now = shared.clock.advance(ms);
            shared.sync_timers();
            encode(&Outbound::Response(clock_reply(request, now))).is_some_and(|frame| queue.push(frame))
        }
        Action::Close(reason) => {
            tracing::debug!(client = id, %reason, "closing client after a protocol error");
            false
        }
    }
}
