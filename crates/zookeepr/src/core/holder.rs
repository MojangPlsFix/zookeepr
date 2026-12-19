//! The PTY holder's decisions (PLAN §PTY holder; user decision "PTY holder now", 2026-12-19): the output tail it
//! keeps per terminal, how a controller's leave is remembered, when a holder takes terminals, drains and exits,
//! which holder a core uses, how a core rebuilds an adopted terminal's screen, and the core's handover steps.
//! Pure; the IO shells are `ipc::holder` (the holder process and the core's links to it).

use std::collections::VecDeque;

use zookeepr_proto::model::TermState;

use super::holder_proto::Previous;

/// The output a holder keeps per terminal, for a core that comes back after a crash (~1 MiB).
pub const TAIL_BYTES: usize = 1 << 20;

/// The last [`TAIL_BYTES`] (or `cap`) bytes of a terminal's output and where they start in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tail {
    bytes: VecDeque<u8>,
    /// Output position of `bytes[0]`.
    start: u64,
    cap: usize,
}

impl Default for Tail {
    fn default() -> Self {
        Tail::with_cap(TAIL_BYTES)
    }
}

impl Tail {
    pub fn with_cap(cap: usize) -> Tail {
        Tail {
            bytes: VecDeque::new(),
            start: 0,
            cap,
        }
    }

    /// Appends output, dropping the oldest bytes over the cap.
    pub fn push(&mut self, chunk: &[u8]) {
        let keep = &chunk[chunk.len().saturating_sub(self.cap)..];
        let excess = (self.bytes.len() + keep.len()).saturating_sub(self.cap);
        self.bytes.drain(..excess);
        self.start += (excess + chunk.len() - keep.len()) as u64;
        self.bytes.extend(keep);
    }

    /// Output position of the first byte kept.
    pub fn start(&self) -> u64 {
        self.start
    }

    /// Output position after the last byte: all output so far.
    pub fn end(&self) -> u64 {
        self.start + self.bytes.len() as u64
    }

    /// The bytes kept.
    pub fn to_vec(&self) -> Vec<u8> {
        let (a, b) = self.bytes.as_slices();
        [a, b].concat()
    }
}

/// What a holder remembers of a controller that left: a handover only once its screens were stored.
pub fn left(stored: bool) -> Previous {
    if stored { Previous::Handover } else { Previous::Crash }
}

/// Whether a holder exits: it runs no terminal and either drains or has no controller (a core that left with
/// nothing running, a draining build whose last terminal was released).
pub fn exits(draining: bool, controller: bool, terminals: usize) -> bool {
    terminals == 0 && (draining || !controller)
}

/// Why a holder refuses a new terminal, if it does.
pub fn spawn_refusal(draining: bool, stopping: bool) -> Option<&'static str> {
    if stopping {
        Some("the holder is stopping")
    } else if draining {
        Some("the holder is draining; start the terminal through a current holder")
    } else {
        None
    }
}

/// What a core does with a holder it reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// New terminals start there.
    Current,
    /// Its terminals are adopted, but it takes no new ones and exits once they end: another build, already
    /// draining, or a second holder of this build.
    Drain,
}

/// A holder of `holder_build` serves new terminals only while it is of the core's own build, not draining and the
/// first such one (`have_current`: the core already uses one). A new build never ends an old holder: it drains.
pub fn holder_use(holder_build: &str, own_build: &str, draining: bool, have_current: bool) -> Use {
    if holder_build == own_build && !draining && !have_current {
        Use::Current
    } else {
        Use::Drain
    }
}

/// What a held terminal the core finds at its start becomes, by the state of its record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Adopt {
    /// Its record is running: it shows again with the program it runs.
    Adopt,
    /// Nobody can address it (no record, or one that ended, was stopped or closed): it is killed and released.
    Kill,
}

pub fn adopt(record: Option<&TermState>) -> Adopt {
    match record {
        Some(TermState::Running) => Adopt::Adopt,
        _ => Adopt::Kill,
    }
}

/// How an adopted terminal's screen is rebuilt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replay {
    /// The handed-over screen, then the tail from `from` (output nobody parsed yet): exact, live.
    Exact { from: usize },
    /// The whole tail, quietly (its replies and reports came long ago), then a nudge so full-screen programs
    /// repaint: inexact.
    Inexact,
    /// A blank screen and a nudge: a safe-mode start never replays a tail, which may be what crashed the core.
    Blank,
}

/// The replay of a held terminal: exact when the previous core handed over and its screen is here (from where the
/// screen ends within the tail), else the tail, unless in `safe_mode`.
pub fn replay(
    previous: Previous,
    screen: bool,
    raw_offset: u64,
    saved_offset: u64,
    tail: usize,
    safe_mode: bool,
) -> Replay {
    if previous == Previous::Handover && screen {
        let from = usize::try_from(saved_offset.saturating_sub(raw_offset)).unwrap_or(usize::MAX);
        return Replay::Exact { from: from.min(tail) };
    }
    if safe_mode { Replay::Blank } else { Replay::Inexact }
}

/// A core's handover with one holder, step by step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handover {
    /// Not handing over.
    Open,
    /// `goodbye` sent: output still comes until `bye`.
    Leaving,
    /// `bye` came: every output frame of this controller was read.
    Bye,
    /// The screens and `done` were sent.
    Sent,
    /// The holder keeps the screens: the next core's screens are exact.
    Stored,
    /// The link ended (or timed out) before `stored`.
    Failed,
}

/// What happened on the link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Goodbye,
    Bye,
    Sent,
    Stored,
    /// The link ended or the wait for the next frame timed out.
    Lost,
}

impl Handover {
    /// The next step; an out-of-order event fails the handover (the next core then rebuilds from the tail).
    pub fn on(self, step: Step) -> Handover {
        match (self, step) {
            (Handover::Open, Step::Goodbye) => Handover::Leaving,
            (Handover::Leaving, Step::Bye) => Handover::Bye,
            (Handover::Bye, Step::Sent) => Handover::Sent,
            (Handover::Sent, Step::Stored) => Handover::Stored,
            (Handover::Stored, Step::Lost) => Handover::Stored,
            _ => Handover::Failed,
        }
    }

    /// Whether the core is leaving this holder: its exits are no longer released, its terminals never killed.
    pub fn leaving(self) -> bool {
        self != Handover::Open
    }
}

/// Compares a `hello`'s token with the holder's in time independent of where they differ.
pub fn token_matches(given: &str, expected: &str) -> bool {
    let (a, b) = (given.as_bytes(), expected.as_bytes());
    let mut diff = u8::from(a.len() != b.len());
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0 && !expected.is_empty()
}

#[cfg(test)]
#[path = "holder_tests.rs"]
mod tests;
