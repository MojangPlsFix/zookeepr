//! The way out to one controller: its [`Outbox`] and every terminal's [`Flow`]. A terminal's reader touches only its own
//! flow, and the outbox's lock just when the flow had nothing under way; the outbox's one writer thread takes the flows
//! in turn ([`Lane`]) and alone touches the socket. Locks nest in the order holder state, flow, outbox.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use crate::core::holder_lane::{Lane, Turns};
use crate::core::holder_proto::{self as proto, ExitMsg};

/// What the writer sends next.
pub(super) enum Next {
    Frame(Vec<u8>),
    /// This terminal's turn, a new one or one of the round ([`Flow::turn`]).
    Turn(Arc<Flow>, bool),
}

/// The frames on their way to one controller.
#[derive(Default)]
pub(super) struct Outbox {
    state: Mutex<Out>,
    /// The writer waits here.
    work: Condvar,
    /// [`Outbox::drained`] waits here.
    idle: Condvar,
    /// [`proto::Hello::window`].
    window: Option<usize>,
}

#[derive(Default)]
struct Out {
    /// Answers and whole screens: never more than the controller asked for. They go before any output.
    frames: VecDeque<Vec<u8>>,
    /// The terminals with output.
    ready: Turns<Arc<Flow>>,
    /// The writer has written everything and waits.
    waiting: bool,
    closed: bool,
}

impl Outbox {
    pub(super) fn new(hello: &proto::Hello) -> Outbox {
        Outbox {
            window: hello.window.map(|window| window as usize),
            ..Outbox::default()
        }
    }

    fn lock(&self) -> MutexGuard<'_, Out> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, add: impl FnOnce(&mut Out)) {
        let mut out = self.lock();
        if out.closed {
            return;
        }
        add(&mut out);
        if std::mem::take(&mut out.waiting) {
            self.work.notify_one();
        }
    }

    /// Queues `frame` (never blocks); dropped once closed.
    pub(super) fn push(&self, frame: Vec<u8>) {
        self.add(|out| out.frames.push_back(frame));
    }

    /// `flow` has something to send.
    fn queue(&self, flow: Arc<Flow>) {
        self.add(|out| out.ready.add(flow));
    }

    /// `flow` keeps its place in the round.
    fn again(&self, flow: Arc<Flow>) {
        self.add(|out| out.ready.again(flow));
    }

    /// What to write next, once what it returned before is written; `None` once closed.
    pub(super) fn next(&self) -> Option<Next> {
        let mut out = self.lock();
        loop {
            if out.closed {
                return None;
            }
            if let Some(frame) = out.frames.pop_front() {
                return Some(Next::Frame(frame));
            }
            if let Some((flow, new)) = out.ready.take() {
                return Some(Next::Turn(flow, new));
            }
            out.waiting = true;
            self.idle.notify_all();
            out = self.work.wait(out).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Waits until everything queued was written, at most until `deadline`.
    pub(super) fn drained(&self, deadline: Instant) {
        let mut out = self.lock();
        while !out.closed && !out.waiting {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            out = self
                .idle
                .wait_timeout(out, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    pub(super) fn close(&self) {
        let mut out = self.lock();
        out.closed = true;
        // They refer back to this outbox.
        out.ready.clear();
        self.work.notify_all();
        self.idle.notify_all();
    }
}

/// One terminal's output on its way out.
pub(super) struct Flow {
    id: u32,
    state: Mutex<Way>,
    /// The terminal's reader waits here for its controller.
    room: Condvar,
}

struct Way {
    lane: Lane,
    /// The terminal's reader waits for room.
    waiting: bool,
    /// Who takes the output.
    out: Option<Arc<Outbox>>,
}

impl Flow {
    /// The flow of a new terminal `id` whose output goes to `out`.
    pub(super) fn new(id: u32, out: Option<Arc<Outbox>>) -> Arc<Flow> {
        let window = out.as_ref().and_then(|out| out.window);
        Arc::new(Flow {
            id,
            state: Mutex::new(Way {
                lane: Lane::new(out.is_some(), window),
                waiting: false,
                out,
            }),
            room: Condvar::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Way> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the lane; when it says so, the flow is queued for a turn.
    fn change(self: &Arc<Self>, change: impl FnOnce(&mut Lane) -> bool) -> MutexGuard<'_, Way> {
        let mut way = self.lock();
        if change(&mut way.lane)
            && let Some(out) = &way.out
        {
            out.queue(Arc::clone(self));
        }
        way
    }

    /// A chunk of output (the PTY reader thread): waits while the controller is too far behind.
    pub(super) fn output(self: &Arc<Self>, bytes: &[u8]) {
        let mut way = self.change(|lane| lane.push(bytes));
        if way.lane.full() {
            while !way.lane.roomy() {
                way.waiting = true;
                way = self.room.wait(way).unwrap_or_else(PoisonError::into_inner);
            }
            way.waiting = false;
        }
    }

    /// Whether the terminal's reader waits for its controller.
    #[cfg(test)]
    pub(super) fn waits(&self) -> bool {
        self.lock().waiting
    }

    /// The controller is done with this much output.
    pub(super) fn credit(self: &Arc<Self>, done: usize) {
        drop(self.change(|lane| lane.credit(done)));
    }

    /// The program ended, after its last output.
    pub(super) fn end(self: &Arc<Self>, exit: ExitMsg) {
        drop(self.change(|lane| lane.end(exit)));
    }

    /// Its turn in `out` (`new`: before the round): fills `frames` with what the writer sends next, nothing when another controller took over.
    pub(super) fn turn(self: &Arc<Self>, new: bool, out: &Arc<Outbox>, frames: &mut Vec<u8>) {
        frames.clear();
        let mut way = self.lock();
        if !way.out.as_ref().is_some_and(|to| Arc::ptr_eq(to, out)) {
            return;
        }
        let again = way.lane.turn(self.id, new, frames);
        if way.waiting && way.lane.roomy() {
            way.waiting = false;
            self.room.notify_all();
        }
        drop(way);
        if again {
            out.again(Arc::clone(self));
        }
    }

    /// `out` takes the output from here on, none from before: that is in the tail, returned with the position of its
    /// first byte.
    pub(super) fn open(&self, out: &Arc<Outbox>, ended: bool) -> (u64, Vec<u8>) {
        let mut way = self.lock();
        way.out = Some(Arc::clone(out));
        self.room.notify_all();
        way.lane.open(ended, out.window)
    }

    /// The controller leaves: it still gets all output until now, and none after it. Returns where the output stands.
    pub(super) fn seal(&self) -> u64 {
        let mut way = self.lock();
        let mut rest = Vec::new();
        let stands = way.lane.seal(self.id, &mut rest);
        if let Some(out) = way.out.take().filter(|_| !rest.is_empty()) {
            out.push(rest);
        }
        self.room.notify_all();
        stands
    }

    /// Nobody takes the output any more.
    pub(super) fn close(&self) {
        let mut way = self.lock();
        way.lane.close();
        way.out = None;
        self.room.notify_all();
    }
}
