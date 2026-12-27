//! The PTY input queue's deciding logic (D46, PLAN §Threading model, `_conflicts.md` C30): pure data, no threads or
//! IO. [`super::session`] wraps one [`Queue`] per terminal in a mutex and feeds the PTY writer from it.
//!
//! Two lanes with independent budgets:
//! - **input**: logical inputs (one attach `DATA` frame, one `terminal.send`), each admitted whole or refused
//!   whole: at most [`MAX_INPUT`] bytes per input and [`INPUT_CAP`] bytes in total. A refused input leaves no byte
//!   behind, so a bracketed paste is never cut between its markers. Every input of a terminal (sends, `agent send`,
//!   the app's keystrokes) goes through this one ordered lane.
//! - **reply**: the VT's answers to the program's queries (DA, DSR, `OSC 7501;?`, …), within their own
//!   [`REPLY_RESERVE`]. A full input lane never refuses a reply.
//!
//! The writer takes replies first, then inputs, always one whole item at a time. An item's bytes stay counted
//! until the writer asks for the next one, so the budget covers what is queued plus what is being written. An
//! input may carry a tail (`terminal.send`'s Enter) written a delay after its head was written, counted from the
//! writer's next ask: no other input goes between the two (replies still do), and the tail's bytes are counted
//! from the admission, so it is never refused once its head was admitted.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use zookeepr_proto::error::ErrorCode;
pub use zookeepr_proto::frame::MAX_INPUT;
use zookeepr_proto::msg::RejectReason;

/// Input bytes queued or being written, across all admitted inputs (8 MiB).
pub const INPUT_CAP: usize = 8 << 20;

/// Reply bytes queued or being written, beside [`INPUT_CAP`] (64 KiB). A program that floods queries without
/// reading its input loses the replies past this, not the user's input.
pub const REPLY_RESERVE: usize = 64 << 10;

/// What the writer does next.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    /// Write this item whole.
    Write(Vec<u8>),
    /// Nothing queued: wait for an input, a reply or the close.
    Wait,
    /// An input's tail is due at this time: wait until then, or for a reply or the close.
    Until(Instant),
    /// The queue is closed: the writer stops.
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lane {
    Input,
    Reply,
}

/// The later parts of an input, each written `delay` after the one before it was.
#[derive(Debug)]
struct Tail {
    parts: VecDeque<Vec<u8>>,
    delay: Duration,
}

/// The tail of the input whose head the writer took.
#[derive(Debug)]
enum Held {
    /// The head is being written; the delay starts once the writer asks for the next item.
    Writing(Tail),
    /// Its next part is due at this time.
    Due(Tail, Instant),
}

/// One terminal's input queue.
#[derive(Debug, Default)]
pub struct Queue {
    inputs: VecDeque<(Vec<u8>, Option<Tail>)>,
    replies: VecDeque<Vec<u8>>,
    /// Input bytes queued (with their tails) plus the input being written and its held tail.
    input_bytes: usize,
    /// Reply bytes queued plus the reply being written.
    reply_bytes: usize,
    /// The item the writer holds, counted until its next [`Queue::take_next`].
    writing: Option<(Lane, usize)>,
    /// The tail of the input taken last; no other input is taken until it was.
    held: Option<Held>,
    closed: bool,
}

impl Queue {
    pub fn new() -> Queue {
        Queue::default()
    }

    /// Admits one logical input whole, or refuses it with nothing queued.
    pub fn admit(&mut self, bytes: Vec<u8>) -> Result<(), RejectReason> {
        self.push(bytes, None)
    }

    /// Admits one logical input of `bytes`, then `tail` written `delay` after `bytes` were (with no other input
    /// between them), whole or refused whole with nothing queued.
    pub fn admit_then(&mut self, bytes: Vec<u8>, tail: Vec<u8>, delay: Duration) -> Result<(), RejectReason> {
        self.admit_parts(vec![bytes, tail], delay)
    }

    /// [`Queue::admit_then`] of any number of parts, each `delay` after the one before it.
    pub fn admit_parts(&mut self, parts: Vec<Vec<u8>>, delay: Duration) -> Result<(), RejectReason> {
        let mut parts = VecDeque::from(parts);
        let head = parts.pop_front().unwrap_or_default();
        let tail = (!parts.is_empty()).then_some(Tail { parts, delay });
        self.push(head, tail)
    }

    fn push(&mut self, bytes: Vec<u8>, tail: Option<Tail>) -> Result<(), RejectReason> {
        if self.closed {
            return Err(RejectReason::NotRunning);
        }
        if bytes.len() > MAX_INPUT {
            return Err(RejectReason::TooLarge);
        }
        let len = bytes.len() + tail.as_ref().map_or(0, |tail| tail.parts.iter().map(Vec::len).sum());
        if len > INPUT_CAP - self.input_bytes {
            return Err(RejectReason::Overflow);
        }
        if len > 0 {
            self.input_bytes += len;
            self.inputs.push_back((bytes, tail));
        }
        Ok(())
    }

    /// Queues a VT reply within [`REPLY_RESERVE`]; `false` when it does not fit or the queue is closed.
    pub fn reply(&mut self, bytes: &[u8]) -> bool {
        if self.closed || bytes.len() > REPLY_RESERVE - self.reply_bytes {
            return false;
        }
        if !bytes.is_empty() {
            self.reply_bytes += bytes.len();
            self.replies.push_back(bytes.to_vec());
        }
        true
    }

    /// The writer finished its previous item (if any) and asks for the next at `now`: replies, then a held tail
    /// once due, then inputs.
    pub fn take_next(&mut self, now: Instant) -> Next {
        match self.writing.take() {
            Some((Lane::Input, len)) => self.input_bytes -= len,
            Some((Lane::Reply, len)) => self.reply_bytes -= len,
            None => {}
        }
        if self.closed {
            return Next::End;
        }
        self.held = match self.held.take() {
            Some(Held::Writing(tail)) => {
                let at = now + tail.delay;
                Some(Held::Due(tail, at))
            }
            held => held,
        };
        if let Some(reply) = self.replies.pop_front() {
            self.writing = Some((Lane::Reply, reply.len()));
            return Next::Write(reply);
        }
        let item = match self.held.take() {
            Some(Held::Due(mut tail, at)) if now >= at => {
                let part = tail.parts.pop_front().unwrap_or_default();
                if !tail.parts.is_empty() {
                    self.held = Some(Held::Writing(tail));
                }
                part
            }
            Some(held @ Held::Due(_, at)) => {
                self.held = Some(held);
                return Next::Until(at);
            }
            None | Some(Held::Writing(_)) => match self.inputs.pop_front() {
                Some((head, tail)) => {
                    self.held = tail.map(Held::Writing);
                    head
                }
                None => return Next::Wait,
            },
        };
        self.writing = Some((Lane::Input, item.len()));
        Next::Write(item)
    }

    /// Ends the queue for good: queued items are dropped, later inputs get `not_running`, the writer gets
    /// [`Next::End`].
    pub fn close(&mut self) {
        self.closed = true;
        self.inputs = VecDeque::new();
        self.replies = VecDeque::new();
        self.input_bytes = 0;
        self.reply_bytes = 0;
        self.writing = None;
        self.held = None;
    }

    /// Input bytes queued plus the input being written.
    pub fn input_bytes(&self) -> usize {
        self.input_bytes
    }

    /// Reply bytes queued plus the reply being written.
    pub fn reply_bytes(&self) -> usize {
        self.reply_bytes
    }
}

/// The error a refused `terminal.send` / `agent.send` returns (PLAN §Attach): a too-large input and a full queue
/// are both `input_overflow`.
pub fn send_error(reason: RejectReason) -> ErrorCode {
    match reason {
        RejectReason::TooLarge | RejectReason::Overflow | RejectReason::Unknown => ErrorCode::InputOverflow,
        RejectReason::NotRunning => ErrorCode::NotRunning,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(queue: &mut Queue) -> Vec<u8> {
        match queue.take_next(Instant::now()) {
            Next::Write(item) => item,
            other => panic!("expected an item, got {other:?}"),
        }
    }

    #[test]
    fn input_cap_is_per_input_and_inclusive() {
        let mut queue = Queue::new();
        assert_eq!(queue.admit(vec![b'a'; MAX_INPUT + 1]), Err(RejectReason::TooLarge));
        assert_eq!(queue.input_bytes(), 0);
        assert_eq!(queue.admit(vec![b'a'; MAX_INPUT]), Ok(()));
        assert_eq!(queue.input_bytes(), MAX_INPUT);
        assert_eq!(write(&mut queue).len(), MAX_INPUT);
    }

    #[test]
    fn full_queue_refuses_whole_and_admits_exact_fit() {
        let mut queue = Queue::new();
        for _ in 0..7 {
            queue.admit(vec![b'a'; MAX_INPUT]).unwrap();
        }
        queue.admit(vec![b'b'; MAX_INPUT / 2]).unwrap();
        // 7.5 MiB queued: a 1 MiB input is refused whole and nothing of it is queued.
        assert_eq!(queue.admit(vec![b'c'; MAX_INPUT]), Err(RejectReason::Overflow));
        assert_eq!(queue.input_bytes(), INPUT_CAP - MAX_INPUT / 2);
        // The exact remainder fits; one more byte does not.
        queue.admit(vec![b'd'; MAX_INPUT / 2]).unwrap();
        assert_eq!(queue.input_bytes(), INPUT_CAP);
        assert_eq!(queue.admit(vec![b'e']), Err(RejectReason::Overflow));
        let mut drained = Vec::new();
        while let Next::Write(item) = queue.take_next(Instant::now()) {
            drained.push(item);
        }
        assert_eq!(drained.len(), 9);
        assert!(drained[..7].iter().all(|item| item == &vec![b'a'; MAX_INPUT]));
        assert_eq!(drained[7], vec![b'b'; MAX_INPUT / 2]);
        assert_eq!(drained[8], vec![b'd'; MAX_INPUT / 2]);
        assert_eq!(queue.input_bytes(), 0);
    }

    #[test]
    fn item_being_written_stays_counted_until_next() {
        let mut queue = Queue::new();
        for _ in 0..8 {
            queue.admit(vec![b'a'; MAX_INPUT]).unwrap();
        }
        assert_eq!(write(&mut queue).len(), MAX_INPUT);
        // The writer still holds that item: the queue is still full.
        assert_eq!(queue.admit(vec![b'b']), Err(RejectReason::Overflow));
        assert_eq!(write(&mut queue).len(), MAX_INPUT);
        assert_eq!(queue.input_bytes(), INPUT_CAP - MAX_INPUT);
        queue.admit(vec![b'b'; MAX_INPUT]).unwrap();
    }

    #[test]
    fn a_tail_follows_its_head_after_the_delay_with_no_input_between() {
        let delay = Duration::from_millis(100);
        let t0 = Instant::now();
        let mut queue = Queue::new();
        queue.admit_then(b"text".to_vec(), b"\r".to_vec(), delay).unwrap();
        queue.admit(b"next".to_vec()).unwrap();
        assert_eq!(queue.input_bytes(), 9);
        assert_eq!(queue.take_next(t0), Next::Write(b"text".to_vec()));
        assert_eq!(queue.input_bytes(), 9);
        // The head took 3 s to write: the delay counts from the writer's next ask, not from the admission.
        let written = t0 + Duration::from_secs(3);
        assert_eq!(queue.take_next(written), Next::Until(written + delay));
        assert_eq!(queue.input_bytes(), 5, "the tail stays counted");
        // A reply still goes out meanwhile; the next input waits for the tail.
        assert!(queue.reply(b"r"));
        let early = written + delay - Duration::from_millis(1);
        assert_eq!(queue.take_next(early), Next::Write(b"r".to_vec()));
        assert_eq!(queue.take_next(early), Next::Until(written + delay));
        assert_eq!(queue.take_next(early), Next::Until(written + delay));
        assert_eq!(queue.take_next(written + delay), Next::Write(b"\r".to_vec()));
        assert_eq!(queue.take_next(written + delay), Next::Write(b"next".to_vec()));
        assert_eq!(queue.take_next(written + delay), Next::Wait);
        assert_eq!(queue.input_bytes(), 0);
        // An empty head still holds the tail back by the delay.
        queue.admit_then(Vec::new(), b"\r".to_vec(), delay).unwrap();
        assert_eq!(queue.take_next(t0), Next::Write(Vec::new()));
        assert_eq!(queue.take_next(t0), Next::Until(t0 + delay));
        // Nothing at all is no input.
        let mut empty = Queue::new();
        empty.admit_then(Vec::new(), Vec::new(), delay).unwrap();
        assert_eq!(empty.take_next(t0), Next::Wait);
    }

    #[test]
    fn a_head_and_its_tail_are_admitted_or_refused_together() {
        let delay = Duration::from_millis(100);
        let mut queue = Queue::new();
        for _ in 0..7 {
            queue.admit(vec![b'a'; MAX_INPUT]).unwrap();
        }
        // Room for the head plus its tail exactly; the tail holds the last byte against other inputs.
        queue
            .admit_then(vec![b'h'; MAX_INPUT - 1], b"\r".to_vec(), delay)
            .unwrap();
        assert_eq!(queue.input_bytes(), INPUT_CAP);
        assert_eq!(queue.admit(b"x".to_vec()), Err(RejectReason::Overflow));
        // A head whose tail would not fit is refused whole.
        let mut queue = Queue::new();
        for _ in 0..7 {
            queue.admit(vec![b'a'; MAX_INPUT]).unwrap();
        }
        assert_eq!(
            queue.admit_then(vec![b'h'; MAX_INPUT], b"\r".to_vec(), delay),
            Err(RejectReason::Overflow)
        );
        assert_eq!(queue.input_bytes(), 7 * MAX_INPUT);
        queue.admit(vec![b'h'; MAX_INPUT]).unwrap();
        // The input cap is the head's; the Enter rides along.
        let mut queue = Queue::new();
        assert_eq!(
            queue.admit_then(vec![b'h'; MAX_INPUT + 1], b"\r".to_vec(), delay),
            Err(RejectReason::TooLarge)
        );
        queue.admit_then(vec![b'h'; MAX_INPUT], b"\r".to_vec(), delay).unwrap();
        assert_eq!(queue.input_bytes(), MAX_INPUT + 1);
        // A closed queue drops a held tail and refuses the next.
        assert_eq!(write(&mut queue).len(), MAX_INPUT);
        queue.close();
        assert_eq!(queue.take_next(Instant::now()), Next::End);
        assert_eq!(
            queue.admit_then(b"h".to_vec(), b"\r".to_vec(), delay),
            Err(RejectReason::NotRunning)
        );
    }

    #[test]
    fn replies_have_their_own_reserve_and_go_first() {
        let mut queue = Queue::new();
        for _ in 0..8 {
            queue.admit(vec![b'a'; MAX_INPUT]).unwrap();
        }
        assert_eq!(queue.admit(vec![b'a']), Err(RejectReason::Overflow));
        assert!(queue.reply(b"\x1b[?62;22c"));
        assert_eq!(queue.reply_bytes(), 9);
        assert_eq!(queue.input_bytes(), INPUT_CAP);
        assert_eq!(write(&mut queue), b"\x1b[?62;22c");
        assert_eq!(write(&mut queue).len(), MAX_INPUT);
        assert_eq!(queue.reply_bytes(), 0);
        // A reply arriving while an input is being written is next, ahead of the queued inputs.
        assert!(queue.reply(b"\x1b[0n"));
        assert_eq!(write(&mut queue), b"\x1b[0n");
        // Taking the reply released the input written before it.
        assert_eq!(queue.input_bytes(), INPUT_CAP - MAX_INPUT);
    }

    #[test]
    fn reply_reserve_is_bounded_and_exact() {
        let mut queue = Queue::new();
        assert!(queue.reply(&vec![b'r'; REPLY_RESERVE - 1]));
        assert!(queue.reply(b"x"));
        assert!(!queue.reply(b"y"));
        assert_eq!(queue.reply_bytes(), REPLY_RESERVE);
        // A full reply lane never refuses input.
        assert_eq!(queue.admit(vec![b'a'; MAX_INPUT]), Ok(()));
        assert_eq!(write(&mut queue).len(), REPLY_RESERVE - 1);
        // Still counted while being written.
        assert!(!queue.reply(b"y"));
        assert_eq!(write(&mut queue), b"x");
        assert!(queue.reply(&vec![b'r'; REPLY_RESERVE - 1]));
        assert!(!queue.reply(b"yy"));
    }

    #[test]
    fn empty_items_are_accepted_and_never_written() {
        let mut queue = Queue::new();
        assert_eq!(queue.admit(Vec::new()), Ok(()));
        assert!(queue.reply(b""));
        assert_eq!(queue.take_next(Instant::now()), Next::Wait);
        assert_eq!(queue.take_next(Instant::now()), Next::Wait);
    }

    #[test]
    fn inputs_keep_their_order() {
        let mut queue = Queue::new();
        queue.admit(b"one".to_vec()).unwrap();
        queue.admit(b"two".to_vec()).unwrap();
        assert!(queue.reply(b"r1"));
        assert!(queue.reply(b"r2"));
        let order: Vec<Vec<u8>> = (0..4).map(|_| write(&mut queue)).collect();
        assert_eq!(order, [&b"r1"[..], b"r2", b"one", b"two"]);
        assert_eq!(queue.take_next(Instant::now()), Next::Wait);
        assert_eq!((queue.input_bytes(), queue.reply_bytes()), (0, 0));
    }

    #[test]
    fn close_ends_the_writer_and_refuses_everything() {
        let mut queue = Queue::new();
        queue.admit(vec![b'a'; 10]).unwrap();
        assert!(queue.reply(b"r"));
        queue.close();
        assert_eq!(queue.take_next(Instant::now()), Next::End);
        assert_eq!((queue.input_bytes(), queue.reply_bytes()), (0, 0));
        // Not running beats too large: the terminal's state decides first.
        assert_eq!(queue.admit(vec![b'a'; MAX_INPUT + 1]), Err(RejectReason::NotRunning));
        assert_eq!(queue.admit(b"a".to_vec()), Err(RejectReason::NotRunning));
        assert!(!queue.reply(b"r"));
        assert_eq!(queue.take_next(Instant::now()), Next::End);
    }

    #[test]
    fn close_while_writing_releases_the_item() {
        let mut queue = Queue::new();
        queue.admit(vec![b'a'; 10]).unwrap();
        assert_eq!(write(&mut queue).len(), 10);
        queue.close();
        assert_eq!(queue.take_next(Instant::now()), Next::End);
        assert_eq!(queue.input_bytes(), 0);
    }

    #[test]
    fn send_errors() {
        assert_eq!(send_error(RejectReason::TooLarge), ErrorCode::InputOverflow);
        assert_eq!(send_error(RejectReason::Overflow), ErrorCode::InputOverflow);
        assert_eq!(send_error(RejectReason::NotRunning), ErrorCode::NotRunning);
    }
}
