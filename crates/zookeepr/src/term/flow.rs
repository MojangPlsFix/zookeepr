//! One attach stream's flow (M1.T9, M1.T10, D23, D46, PLAN §Attach): its paint phases, the 1 MiB live credit
//! window, the 4 MiB live backlog with its recovery repaint, the ordered `SIZE_APPLIED` markers and the final
//! `CLOSE`. Pure: `term::attach` keeps one [`Flow`] per attachment under the terminal's stream lock and sends what
//! it returns.
//!
//! - A new stream waits for its first paint ([`Phase::Waiting`]); the shell paints as soon as the VT is at a
//!   boundary with a continuation, and [`Flow::painted`] makes it [`Phase::Painting`].
//! - At most one paint is outstanding. Until the client's writer has written it ([`Flow::paint_written`]), live
//!   bytes wait in the backlog. Paint bytes are never credited and never count toward the backlog.
//! - Live bytes go out while fewer than [`CREDIT_WINDOW`] sent bytes are uncredited; the rest waits. More than
//!   [`LIVE_BACKLOG_MAX`] waiting bytes are dropped whole: a live stream then waits for a recovery paint (no
//!   history, which follows once the client has caught up, or the program has ended); during an outstanding paint the recovery follows once that paint is written.
//! - Uncredited bytes stay counted across paints: the client credits every live byte it received, also those its
//!   discarded mirror took before a `PAINT_BEGIN`.
//! - A resize puts `SIZE_APPLIED` behind the bytes parsed before it. A waiting stream gets none: its paint carries
//!   the new size.
//! - The program's end puts `CLOSE` behind the last live byte; a superseded stream gets it at once.

use std::collections::VecDeque;

use zookeepr_proto::frame::{CREDIT_WINDOW, CloseReason, LIVE_BACKLOG_MAX, SizeMsg};

use crate::pty::Exit;

/// Where a stream is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// No paint is outstanding and one is due; `recovery` after a dropped backlog (painted without history).
    Waiting { recovery: bool },
    /// Paint `seq` is queued and not yet written to the client.
    Painting { seq: u64 },
    /// Live bytes flow within the credit window.
    Live,
    /// `CLOSE` went out, or the client detached: nothing more is sent.
    Closed,
}

/// Something to send on the stream, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Emit {
    /// Live bytes (split into `DATA` frames of at most 64 KiB when encoded).
    Data(Vec<u8>),
    Size(SizeMsg),
    Close(CloseReason),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Held {
    Data(Vec<u8>),
    Size(SizeMsg),
}

/// One stream's state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flow {
    phase: Phase,
    /// The `paint_seq` of the last paint (paints count from 1).
    paint_seq: u64,
    backlog: VecDeque<Held>,
    /// Live bytes in `backlog`.
    held: usize,
    /// Live bytes sent and not yet credited.
    uncredited: usize,
    /// The backlog was dropped while a paint was outstanding: it overflowed, or a clear in it met a resize.
    overflowed: bool,
    /// The last paint had no history: the client gets it in a paint of its own once it has taken everything.
    short: bool,
    /// The terminal was cleared, and the client may not have taken that yet.
    cleared: bool,
    /// Why the stream ends once everything before it is out.
    closing: Option<CloseReason>,
}

impl Default for Flow {
    fn default() -> Self {
        Flow::new()
    }
}

impl Flow {
    /// A new stream, waiting for its first (history) paint.
    pub fn new() -> Flow {
        Flow {
            phase: Phase::Waiting { recovery: false },
            paint_seq: 0,
            backlog: VecDeque::new(),
            held: 0,
            uncredited: 0,
            overflowed: false,
            short: false,
            cleared: false,
            closing: None,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The paint due now: `Some(recovery)`.
    pub fn due_paint(&self) -> Option<bool> {
        match self.phase {
            // The last paint of an ended program has the history: none follows it.
            Phase::Waiting { recovery } => Some(recovery && self.closing.is_none()),
            _ => None,
        }
    }

    /// Whether a due paint must wait for a boundary with a continuation. Once the program has ended no byte
    /// follows, so an unfinished sequence cannot be orphaned and the paint goes out without one.
    pub fn waits_for_boundary(&self) -> bool {
        self.closing.is_none()
    }

    /// A paint was queued for the client: returns its `paint_seq`. The backlog it covers is dropped.
    pub fn painted(&mut self) -> u64 {
        self.paint_seq += 1;
        self.short = self.due_paint() == Some(true);
        self.phase = Phase::Painting { seq: self.paint_seq };
        self.drop_backlog();
        self.overflowed = false;
        self.cleared = false;
        self.paint_seq
    }

    /// The client's writer has written paint `seq`: the stream goes live, or waits for the recovery paint its
    /// dropped backlog asks for. A stale `seq` changes nothing.
    pub fn paint_written(&mut self, seq: u64) -> Vec<Emit> {
        if self.phase != (Phase::Painting { seq }) {
            return Vec::new();
        }
        if self.overflowed {
            self.overflowed = false;
            self.phase = Phase::Waiting { recovery: true };
            return Vec::new();
        }
        self.phase = Phase::Live;
        let out = self.drain();
        self.caught_up();
        out
    }

    /// A client that took everything after a paint without history is due one with it.
    fn caught_up(&mut self) {
        if self.short && self.phase == Phase::Live && self.uncredited == 0 && self.backlog.is_empty() {
            self.phase = Phase::Waiting { recovery: false };
        }
    }

    /// Live bytes the VT just parsed: returns how many of them (a prefix) go out now; the rest is held. A waiting
    /// stream takes none (they are in the screen its paint will capture).
    pub fn output(&mut self, bytes: &[u8]) -> usize {
        match self.phase {
            Phase::Waiting { .. } | Phase::Closed => 0,
            Phase::Painting { .. } => {
                self.hold(bytes);
                0
            }
            Phase::Live => {
                let send = if self.backlog.is_empty() {
                    bytes.len().min(self.window())
                } else {
                    0
                };
                self.uncredited += send;
                self.hold(&bytes[send..]);
                send
            }
        }
    }

    /// The client consumed `n` live bytes.
    pub fn credit(&mut self, n: u32) -> Vec<Emit> {
        self.uncredited = self.uncredited.saturating_sub(n as usize);
        let out = self.drain();
        self.cleared &= self.uncredited > 0 || !self.backlog.is_empty();
        self.caught_up();
        out
    }

    /// The bytes just given to [`Flow::output`] clear the terminal.
    pub fn cleared(&mut self) {
        self.cleared = matches!(self.phase, Phase::Painting { .. } | Phase::Live);
    }

    /// The terminal was resized at this point of its byte stream. The client's window changed first: a clear that was under way
    /// met rows that stood elsewhere, so a paint replaces what became of them.
    pub fn resized(&mut self, size: SizeMsg) -> Vec<Emit> {
        match self.phase {
            Phase::Live if self.cleared => {
                self.drop_backlog();
                self.phase = Phase::Waiting { recovery: false };
                Vec::new()
            }
            // The clear waits behind a paint: another one follows that.
            Phase::Painting { .. } if self.cleared => {
                self.drop_backlog();
                self.overflowed = true;
                Vec::new()
            }
            Phase::Painting { .. } | Phase::Live => {
                self.backlog.push_back(Held::Size(size));
                self.drain()
            }
            Phase::Waiting { .. } | Phase::Closed => Vec::new(),
        }
    }

    /// The program ended: `CLOSE` follows the last live byte (and a due paint, which no longer waits).
    pub fn close(&mut self, reason: CloseReason) -> Vec<Emit> {
        if self.phase == Phase::Closed {
            return Vec::new();
        }
        self.closing.get_or_insert(reason);
        self.drain()
    }

    /// Ends the stream now with `reason` (superseded, closed tab): whatever waits is dropped.
    pub fn abort(&mut self, reason: CloseReason) -> Option<Emit> {
        if self.phase == Phase::Closed {
            return None;
        }
        self.detach();
        Some(Emit::Close(reason))
    }

    /// The client detached (or is gone): nothing more is sent.
    pub fn detach(&mut self) {
        self.phase = Phase::Closed;
        self.drop_backlog();
    }

    pub fn is_closed(&self) -> bool {
        self.phase == Phase::Closed
    }

    /// Live bytes sent and not yet credited.
    pub fn uncredited(&self) -> usize {
        self.uncredited
    }

    /// Live bytes waiting in the backlog.
    pub fn held(&self) -> usize {
        self.held
    }

    fn window(&self) -> usize {
        CREDIT_WINDOW.saturating_sub(self.uncredited)
    }

    fn hold(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.held += bytes.len();
        if self.held > LIVE_BACKLOG_MAX {
            self.drop_backlog();
            match self.phase {
                Phase::Painting { .. } => self.overflowed = true,
                _ => self.phase = Phase::Waiting { recovery: true },
            }
            return;
        }
        match self.backlog.back_mut() {
            Some(Held::Data(last)) => last.extend_from_slice(bytes),
            _ => self.backlog.push_back(Held::Data(bytes.to_vec())),
        }
    }

    fn drop_backlog(&mut self) {
        self.backlog.clear();
        self.held = 0;
    }

    /// What a live stream sends now: held bytes up to the window and the markers between them, then `CLOSE` once
    /// nothing waits. A client whose last paint had no history gets one with it first, which covers what waits.
    fn drain(&mut self) -> Vec<Emit> {
        let mut out = Vec::new();
        if self.phase != Phase::Live {
            return out;
        }
        if self.short && self.closing.is_some() {
            self.phase = Phase::Waiting { recovery: false };
            return out;
        }
        loop {
            let window = self.window();
            let Some(front) = self.backlog.front_mut() else {
                break;
            };
            let data = match front {
                Held::Size(size) => {
                    out.push(Emit::Size(*size));
                    self.backlog.pop_front();
                    continue;
                }
                Held::Data(bytes) => {
                    let take = bytes.len().min(window);
                    if take == 0 {
                        break;
                    }
                    if take < bytes.len() {
                        bytes.drain(..take).collect()
                    } else {
                        let all = std::mem::take(bytes);
                        self.backlog.pop_front();
                        all
                    }
                }
            };
            self.held -= data.len();
            self.uncredited += data.len();
            out.push(Emit::Data(data));
        }
        if self.backlog.is_empty()
            && let Some(reason) = self.closing.take()
        {
            self.phase = Phase::Closed;
            out.push(Emit::Close(reason));
        }
        out
    }
}

/// The `CLOSE` reason of an ended program: `lost` after a reader failure, `killed` after `terminal.kill`, else
/// `exited` with its code (128 + the signal for a signal death, -1 when the status could not be collected).
pub fn ended(exit: Exit, lost: bool, killed: bool) -> CloseReason {
    if lost {
        CloseReason::Lost
    } else if killed {
        CloseReason::Killed
    } else {
        let code = exit
            .code
            .unwrap_or_else(|| exit.signal.map_or(-1, |signal| 128 + signal));
        CloseReason::Exited { code }
    }
}

#[cfg(test)]
#[path = "flow_tests.rs"]
mod tests;
