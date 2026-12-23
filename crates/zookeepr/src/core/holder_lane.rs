//! One terminal's way from its PTY reader to the holder's controller (PLAN §PTY holder): the output is kept in its
//! [`Tail`] alone, and the [`Lane`] knows up to where the controller was given it. The terminals take turns on the one
//! socket, [`TURN_BYTES`] at a time and in a round ([`Turns`]); one that had nothing to send goes before the round, so what
//! it prints never waits behind another's flood. A terminal whose controller is [`UNSENT_MAX`] behind waits by itself, and one whose output the core is slow with gets no turn until the core
//! gives credit ([`proto::CREDIT`]). Pure; the locks and the socket are in `ipc::holder::serve`.

use std::collections::VecDeque;

use super::holder::{TAIL_BYTES, Tail};
use super::holder_proto::{self as proto, ExitMsg};
use crate::pty::READ_BUFFER;

/// The most output of one terminal in one turn: what a PTY gives at once. With 8 floods an echo took half as long as with
/// 16 KiB, at the same throughput.
pub const TURN_BYTES: usize = 4 << 10;
/// The output the controller may be behind before the terminal's reader waits for it.
pub const UNSENT_MAX: usize = 256 << 10;

// The reader waits after a chunk, so the tail never drops output that was not sent.
const _: () = assert!(UNSENT_MAX + READ_BUFFER <= TAIL_BYTES);

/// Whose turn it is. Whoever had nothing to send comes first, once: after that turn it takes its place at the end of the
/// round, also with nothing left, and is new again only when a turn of the round finds nothing. So a flood that is sent
/// as fast as it comes passes nobody, and the round always goes on.
#[derive(Debug)]
pub struct Turns<T> {
    new: VecDeque<T>,
    round: VecDeque<T>,
}

impl<T> Default for Turns<T> {
    fn default() -> Turns<T> {
        Turns {
            new: VecDeque::new(),
            round: VecDeque::new(),
        }
    }
}

impl<T> Turns<T> {
    /// `who` has something to send and no place yet.
    pub fn add(&mut self, who: T) {
        self.new.push_back(who);
    }

    /// `who` had a turn and keeps its place ([`Lane::turn`]).
    pub fn again(&mut self, who: T) {
        self.round.push_back(who);
    }

    /// The next one, and whether it is new.
    pub fn next(&mut self) -> Option<(T, bool)> {
        let new = self.new.pop_front().map(|who| (who, true));
        new.or_else(|| self.round.pop_front().map(|who| (who, false)))
    }

    pub fn clear(&mut self) {
        self.new.clear();
        self.round.clear();
    }
}

/// A terminal's output, how much of it the controller was given, and its program's end until the controller heard it.
#[derive(Debug, Default)]
pub struct Lane {
    tail: Tail,
    /// Output position up to which the controller was given it (while `open`).
    sent: u64,
    /// A controller takes the output.
    open: bool,
    /// It has a place in the [`Turns`].
    queued: bool,
    /// How much the controller takes before it gives credit; `None`: no end.
    window: Option<usize>,
    /// What it was sent and gave no credit for ([`proto::cost`]).
    owed: usize,
    end: Option<ExitMsg>,
}

impl Lane {
    /// A lane whose controller (if `open`) gets everything from the first byte on, as far as its `window` allows.
    pub fn new(open: bool, window: Option<usize>) -> Lane {
        Lane {
            open,
            window,
            ..Lane::default()
        }
    }

    /// Output came. Returns whether the lane is to be queued for a turn now.
    pub fn push(&mut self, bytes: &[u8]) -> bool {
        self.tail.push(bytes);
        self.queue()
    }

    /// The program ended: the controller hears it after the last output. Returns as [`Lane::push`] does.
    pub fn end(&mut self, exit: ExitMsg) -> bool {
        self.end = self.open.then_some(exit);
        self.queue()
    }

    /// The controller is done with output of this [`proto::cost`]. Returns as [`Lane::push`] does.
    pub fn credit(&mut self, done: usize) -> bool {
        self.owed = self.owed.saturating_sub(done);
        self.queue()
    }

    fn queue(&mut self) -> bool {
        let now = !self.queued && self.sends();
        self.queued |= now;
        now
    }

    /// Whether a turn would send something.
    fn sends(&self) -> bool {
        if self.unsent() > 0 {
            self.window.is_none_or(|window| self.owed < window)
        } else {
            self.end.is_some()
        }
    }

    fn unsent(&self) -> usize {
        if self.open {
            usize::try_from(self.tail.end() - self.sent).unwrap_or(usize::MAX)
        } else {
            0
        }
    }

    /// Whether the reader has to wait for the controller.
    pub fn full(&self) -> bool {
        self.unsent() > UNSENT_MAX
    }

    /// Whether a reader that waits goes on: half is sent, so it is not woken for every turn.
    pub fn roomy(&self) -> bool {
        self.unsent() <= UNSENT_MAX / 2
    }

    /// The lane's turn, a `new` one or one of the round: writes terminal `id`'s next frames to `out`. Returns whether it
    /// keeps its place ([`Turns::again`]); without one it is queued again by what comes next.
    pub fn turn(&mut self, id: u32, new: bool, out: &mut Vec<u8>) -> bool {
        if self.sends() {
            self.give(id, TURN_BYTES, out);
        }
        self.queued = new || self.sends();
        self.queued
    }

    /// Writes at most `max` bytes of output and, after the last, the end.
    fn give(&mut self, id: u32, max: usize, out: &mut Vec<u8>) {
        let n = self.unsent().min(max);
        if n > 0 {
            proto::header(proto::OUTPUT, id, n, out);
            self.tail.copy(self.sent, n, out);
            self.sent += n as u64;
            self.owed += proto::cost(n);
        }
        if self.unsent() == 0
            && let Some(end) = self.end.take()
        {
            out.extend(proto::json(proto::EXITED, id, &end));
            // What a program left behind still prints is no output of the terminal any more.
            self.open = false;
        }
    }

    /// The controller leaves: writes all it still gets to `out`; later output stays here. Returns where the output
    /// stands.
    pub fn seal(&mut self, id: u32, out: &mut Vec<u8>) -> u64 {
        self.give(id, usize::MAX, out);
        self.close();
        self.tail.end()
    }

    /// Nobody takes the output any more.
    pub fn close(&mut self) {
        self.open = false;
        self.end = None;
    }

    /// A new controller takes over: it gets the tail (returned with the position of its first byte) and then what
    /// comes, and it knows the program's end when there was one (`ended`).
    pub fn open(&mut self, ended: bool, window: Option<usize>) -> (u64, Vec<u8>) {
        self.sent = self.tail.end();
        (self.window, self.owed) = (window, 0);
        self.open = !ended;
        self.queued = false;
        self.end = None;
        (self.tail.start(), self.tail.to_vec())
    }
}

#[cfg(test)]
#[path = "holder_lane_tests.rs"]
mod tests;
