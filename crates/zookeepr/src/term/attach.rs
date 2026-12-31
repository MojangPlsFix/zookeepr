//! The attach streams of one terminal (M1.T9, M1.T10, D46, PLAN §Attach): who is attached, painting at a byte
//! boundary, live bytes, `SIZE_APPLIED` markers and `CLOSE`, encoded into frames for each client's [`Outlet`].
//!
//! The session holds one [`Streams`] under its own mutex and calls in while it holds the VT lock for everything
//! that depends on the byte stream (attach, output, resize, the program's end, a written paint), so a paint, its
//! continuation and the first live byte after it all come from the same boundary. Lock order: VT → streams →
//! client queue. A client queue never blocks a push, so the PTY reader is never held up by a viewer.
//!
//! The per-stream decisions are in [`super::flow`], the ownership ones in [`super::owner`].

use std::sync::Arc;

use zookeepr_proto::frame::{CloseReason, DATA_CHUNK, Frame, HEADER_LEN, PaintBegin, PaintEnd, SizeMsg, encode_data};
use zookeepr_vt::{SCROLLBACK_MAX_LINES, Terminal};

use super::flow::{Emit, Flow};
use super::owner::{self, Displace};

/// Where a client's frames go: its outbound queue.
pub trait Outlet: Send + Sync {
    /// Queues encoded frames after everything queued before; `false` once the client is gone.
    fn send(&self, frames: Vec<u8>) -> bool;
    /// Runs `done` on the client's writer once everything queued before it is written to the socket; `false`
    /// (and `done` dropped) once the client is gone.
    fn after_written(&self, done: Box<dyn FnOnce() + Send>) -> bool;
    /// Live bytes went out: the client answers with their `CREDIT` once it has taken them.
    fn owes_credit(&self) {}
    /// A stream ended, and with it the credit still due on it.
    fn owes_nothing(&self) {}
}

/// One attachment: the client connection and the stream id the daemon gave it there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub conn: u64,
    pub stream: u32,
}

/// Called on a client's writer once paint `seq` of `key` was written; the session takes its locks and calls
/// [`Streams::written`].
pub type OnWritten = Arc<dyn Fn(Key, u64) + Send + Sync>;

struct Attachment {
    key: Key,
    outlet: Arc<dyn Outlet>,
    /// Whether it owns the terminal's size.
    owner: bool,
    flow: Flow,
}

/// Every attachment of one terminal.
pub struct Streams {
    list: Vec<Attachment>,
    on_written: OnWritten,
    /// How the program ended, once it has: later attachments get their paint, then this `CLOSE`.
    ended: Option<CloseReason>,
}

impl Streams {
    pub fn new(on_written: OnWritten) -> Streams {
        Streams {
            list: Vec::new(),
            on_written,
            ended: None,
        }
    }

    /// Attaches `key` (`owner` as [`owner::is_owner`] decided): a stale owner on another connection is superseded,
    /// one on the same connection demoted. The paint goes out now if `vt` is at a boundary, else at the next one.
    /// Returns the connections it was taken from.
    pub fn attach(&mut self, vt: &Terminal, key: Key, outlet: Arc<dyn Outlet>, owner: bool) -> Vec<u64> {
        let mut taken = Vec::new();
        for old in &mut self.list {
            match owner::displace(key.conn, owner, old.key.conn, old.owner) {
                Displace::Keep => {}
                Displace::Demote => old.owner = false,
                Displace::Supersede => {
                    let emit = old.flow.abort(CloseReason::Superseded);
                    send(old, emit.into_iter().collect());
                    taken.push(old.key.conn);
                }
            }
        }
        let mut new = Attachment {
            key,
            outlet,
            owner,
            flow: Flow::new(),
        };
        if let Some(reason) = &self.ended {
            new.flow.close(reason.clone());
        }
        paint(vt, &mut new, &self.on_written);
        self.list.push(new);
        self.prune();
        taken
    }

    /// `bytes` were just parsed into `vt`: live streams get them within their window; waiting streams are painted
    /// if `vt` is now at a boundary.
    pub fn output(&mut self, vt: &Terminal, bytes: &[u8]) {
        for att in &mut self.list {
            let n = att.flow.output(bytes);
            if n > 0 {
                let mut frames = Vec::with_capacity(n + n.div_ceil(DATA_CHUNK) * HEADER_LEN);
                encode_data(&mut frames, att.key.stream, &bytes[..n]);
                push(att, frames);
                att.outlet.owes_credit();
            }
            paint(vt, att, &self.on_written);
        }
        self.prune();
    }

    /// The output just given cleared the terminal.
    pub fn cleared(&mut self) {
        for att in &mut self.list {
            att.flow.cleared();
        }
    }

    /// The program ended with `reason` (after its last output): each stream closes after its last live byte.
    pub fn ended(&mut self, vt: &Terminal, reason: CloseReason) {
        self.ended.get_or_insert_with(|| reason.clone());
        for att in &mut self.list {
            let emits = att.flow.close(reason.clone());
            send(att, emits);
            paint(vt, att, &self.on_written);
        }
        self.prune();
    }

    /// The terminal was resized at this point of its byte stream: `SIZE_APPLIED` follows the bytes before it.
    pub fn resized(&mut self, vt: &Terminal, size: SizeMsg) {
        for att in &mut self.list {
            let emits = att.flow.resized(size);
            send(att, emits);
            paint(vt, att, &self.on_written);
        }
        self.prune();
    }

    /// `CREDIT` from `key`; whether a paint is due now ([`Streams::paint_due`]).
    pub fn credit(&mut self, key: Key, n: u32) -> bool {
        let mut due = false;
        if let Some(att) = self.list.iter_mut().find(|att| att.key == key) {
            let emits = att.flow.credit(n);
            due = att.flow.due_paint().is_some();
            send(att, emits);
        }
        self.prune();
        due
    }

    /// Paints `key` if that is still due.
    pub fn paint_due(&mut self, vt: &Terminal, key: Key) {
        if let Some(att) = self.list.iter_mut().find(|att| att.key == key) {
            paint(vt, att, &self.on_written);
        }
        self.prune();
    }

    /// The client's writer has written paint `seq` of `key`.
    pub fn written(&mut self, vt: &Terminal, key: Key, seq: u64) {
        if let Some(att) = self.list.iter_mut().find(|att| att.key == key) {
            let emits = att.flow.paint_written(seq);
            send(att, emits);
            paint(vt, att, &self.on_written);
        }
        self.prune();
    }

    /// The client detached `key` (its `CLOSE`): nothing more is sent on it. Returns whether it was attached.
    pub fn detach(&mut self, key: Key) -> bool {
        let before = self.list.len();
        self.list.retain(|att| att.key != key);
        self.list.len() != before
    }

    /// Connection `conn` is gone: all its streams end silently.
    pub fn detach_conn(&mut self, conn: u64) {
        self.list.retain(|att| att.key.conn != conn);
    }

    /// Ends every stream now with `reason` (the tab was closed, the daemon stops).
    pub fn abort_all(&mut self, reason: &CloseReason) {
        for att in &mut self.list {
            let emit = att.flow.abort(reason.clone());
            send(att, emit.into_iter().collect());
        }
        self.list.clear();
    }

    /// Whether `key` is attached, and if so whether it owns the size.
    pub fn owner(&self, key: Key) -> Option<bool> {
        self.list.iter().find(|att| att.key == key).map(|att| att.owner)
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    fn prune(&mut self) {
        self.list.retain(|att| !att.flow.is_closed());
    }
}

/// Queues `frames` for `att`; a client that is gone detaches.
fn push(att: &mut Attachment, frames: Vec<u8>) {
    if !att.outlet.send(frames) {
        att.flow.detach();
    }
}

fn send(att: &mut Attachment, emits: Vec<Emit>) {
    if emits.is_empty() {
        return;
    }
    let stream = att.key.stream;
    let mut frames = Vec::new();
    let (mut live, mut closed) = (false, false);
    for emit in emits {
        match emit {
            Emit::Data(bytes) => {
                live = true;
                encode_data(&mut frames, stream, &bytes);
            }
            Emit::Size(size) => Frame::size_applied(stream, size).encode_into(&mut frames),
            Emit::Close(reason) => {
                closed = true;
                Frame::close(stream, Some(&reason)).encode_into(&mut frames);
            }
        }
    }
    push(att, frames);
    if closed {
        att.outlet.owes_nothing();
    } else if live {
        att.outlet.owes_credit();
    }
}

/// Paints `att` if a paint is due and `vt` is at a boundary with a continuation (or the program ended): an initial
/// paint and the one after a recovery with the full history, a recovery paint with none.
fn paint(vt: &Terminal, att: &mut Attachment, on_written: &OnWritten) {
    let Some(recovery) = att.flow.due_paint() else {
        return;
    };
    let history = if recovery { 0 } else { SCROLLBACK_MAX_LINES };
    let painted = if att.flow.waits_for_boundary() {
        vt.repaint(history)
    } else {
        vt.repaint_final(history).map(Some)
    };
    let paint = match painted {
        Ok(Some(paint)) => paint,
        // An unfinished sequence over the continuation bound: the next output chunk may end it.
        Ok(None) => return,
        Err(err) => {
            tracing::error!(%err, "cannot paint a terminal; closing its stream");
            let emit = att.flow.abort(CloseReason::Lost);
            send(att, emit.into_iter().collect());
            return;
        }
    };
    let seq = att.flow.painted();
    let stream = att.key.stream;
    let mut frames =
        Vec::with_capacity(paint.bytes.len() + (paint.bytes.len().div_ceil(DATA_CHUNK) + 2) * HEADER_LEN + 128);
    let begin = PaintBegin {
        paint_seq: seq,
        cols: paint.cols,
        rows: paint.rows,
        history_lines: paint.history_lines,
        recovery,
    };
    Frame::paint_begin(stream, &begin).encode_into(&mut frames);
    encode_data(&mut frames, stream, &paint.bytes);
    Frame::paint_end(stream, &PaintEnd { paint_seq: seq }).encode_into(&mut frames);
    let (key, done) = (att.key, Arc::clone(on_written));
    if !att.outlet.send(frames) || !att.outlet.after_written(Box::new(move || done(key, seq))) {
        att.flow.detach();
    }
}
