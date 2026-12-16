//! The PTY input queue's deciding logic (D46, PLAN §Threading model, `_conflicts.md` C30): pure data, no threads or
//! IO. [`super::session`] wraps one [`Queue`] per terminal in a mutex and feeds the PTY writer from it.
//!
//! Two lanes with independent budgets:
//! - **input**: logical inputs (one attach `DATA` frame, one `terminal.send`), each admitted whole or refused
//!   whole: at most [`MAX_INPUT`] bytes per input and [`INPUT_CAP`] bytes in total. A refused input leaves no byte
//!   behind, so a bracketed paste is never cut between its markers.
//! - **reply**: the VT's answers to the program's queries (DA, DSR, `OSC 7501;?`, …), within their own
//!   [`REPLY_RESERVE`]. A full input lane never refuses a reply.
//!
//! The writer takes replies first, then inputs, always one whole item at a time. An item's bytes stay counted
//! until the writer asks for the next one, so the budget covers what is queued plus what is being written.

use std::collections::VecDeque;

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
    /// The queue is closed: the writer stops.
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lane {
    Input,
    Reply,
}

/// One terminal's input queue.
#[derive(Debug, Default)]
pub struct Queue {
    inputs: VecDeque<Vec<u8>>,
    replies: VecDeque<Vec<u8>>,
    /// Input bytes queued plus the input being written.
    input_bytes: usize,
    /// Reply bytes queued plus the reply being written.
    reply_bytes: usize,
    /// Input bytes promised to a logical input's later part (`terminal.send`'s Enter): they count against the cap
    /// like queued bytes, so that part cannot be refused once the first part was admitted.
    reserved: usize,
    /// The item the writer holds, counted until its next [`Queue::take_next`].
    writing: Option<(Lane, usize)>,
    closed: bool,
}

impl Queue {
    pub fn new() -> Queue {
        Queue::default()
    }

    /// Admits one logical input whole, or refuses it with nothing queued.
    pub fn admit(&mut self, bytes: Vec<u8>) -> Result<(), RejectReason> {
        self.admit_reserving(bytes, 0)
    }

    /// Admits one input whole and reserves `reserve` more bytes for its later part, or refuses it with nothing
    /// queued or reserved. The reservation is spent by [`Queue::admit_reserved`] or returned by
    /// [`Queue::release`].
    pub fn admit_reserving(&mut self, bytes: Vec<u8>, reserve: usize) -> Result<(), RejectReason> {
        if self.closed {
            return Err(RejectReason::NotRunning);
        }
        if bytes.len() > MAX_INPUT {
            return Err(RejectReason::TooLarge);
        }
        let free = INPUT_CAP - self.input_bytes - self.reserved;
        if bytes.len().saturating_add(reserve) > free {
            return Err(RejectReason::Overflow);
        }
        self.reserved += reserve;
        if !bytes.is_empty() {
            self.input_bytes += bytes.len();
            self.inputs.push_back(bytes);
        }
        Ok(())
    }

    /// Admits the later part of an input, spending its reservation: never refused for lack of room.
    pub fn admit_reserved(&mut self, bytes: Vec<u8>) -> Result<(), RejectReason> {
        if self.closed {
            return Err(RejectReason::NotRunning);
        }
        self.release(bytes.len());
        if !bytes.is_empty() {
            self.input_bytes += bytes.len();
            self.inputs.push_back(bytes);
        }
        Ok(())
    }

    /// Returns `len` reserved bytes unused.
    pub fn release(&mut self, len: usize) {
        self.reserved = self.reserved.saturating_sub(len);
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

    /// The writer finished its previous item (if any) and asks for the next: replies before inputs.
    pub fn take_next(&mut self) -> Next {
        match self.writing.take() {
            Some((Lane::Input, len)) => self.input_bytes -= len,
            Some((Lane::Reply, len)) => self.reply_bytes -= len,
            None => {}
        }
        if self.closed {
            return Next::End;
        }
        let (lane, item) = match self.replies.pop_front() {
            Some(reply) => (Lane::Reply, reply),
            None => match self.inputs.pop_front() {
                Some(input) => (Lane::Input, input),
                None => return Next::Wait,
            },
        };
        self.writing = Some((lane, item.len()));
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
        self.reserved = 0;
        self.writing = None;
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
        RejectReason::TooLarge | RejectReason::Overflow => ErrorCode::InputOverflow,
        RejectReason::NotRunning => ErrorCode::NotRunning,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(queue: &mut Queue) -> Vec<u8> {
        match queue.take_next() {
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
        while let Next::Write(item) = queue.take_next() {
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
    fn reserved_tail_is_never_refused_and_full_queue_refuses_the_head() {
        let mut queue = Queue::new();
        for _ in 0..7 {
            queue.admit(vec![b'a'; MAX_INPUT]).unwrap();
        }
        // Room for the head plus its reserved tail exactly.
        queue.admit_reserving(vec![b'h'; MAX_INPUT - 1], 1).unwrap();
        // The reservation holds the last byte against other inputs.
        assert_eq!(queue.admit(b"x".to_vec()), Err(RejectReason::Overflow));
        assert_eq!(queue.input_bytes(), INPUT_CAP - 1);
        queue.admit_reserved(b"\r".to_vec()).unwrap();
        assert_eq!(queue.input_bytes(), INPUT_CAP);
        // A head whose tail would not fit is refused whole, reserving nothing.
        let mut queue = Queue::new();
        for _ in 0..7 {
            queue.admit(vec![b'a'; MAX_INPUT]).unwrap();
        }
        assert_eq!(
            queue.admit_reserving(vec![b'h'; MAX_INPUT], 1),
            Err(RejectReason::Overflow)
        );
        assert_eq!(queue.input_bytes(), 7 * MAX_INPUT);
        queue.admit(vec![b'h'; MAX_INPUT]).unwrap();
        // A released reservation is free again.
        let mut queue = Queue::new();
        queue.admit_reserving(b"h".to_vec(), INPUT_CAP - 1).unwrap();
        assert_eq!(queue.admit(b"y".to_vec()), Err(RejectReason::Overflow));
        queue.release(INPUT_CAP - 1);
        queue.admit(b"y".to_vec()).unwrap();
        // A closed queue refuses the tail.
        queue.close();
        assert_eq!(queue.admit_reserved(b"\r".to_vec()), Err(RejectReason::NotRunning));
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
        assert_eq!(queue.take_next(), Next::Wait);
        assert_eq!(queue.take_next(), Next::Wait);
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
        assert_eq!(queue.take_next(), Next::Wait);
        assert_eq!((queue.input_bytes(), queue.reply_bytes()), (0, 0));
    }

    #[test]
    fn close_ends_the_writer_and_refuses_everything() {
        let mut queue = Queue::new();
        queue.admit(vec![b'a'; 10]).unwrap();
        assert!(queue.reply(b"r"));
        queue.close();
        assert_eq!(queue.take_next(), Next::End);
        assert_eq!((queue.input_bytes(), queue.reply_bytes()), (0, 0));
        // Not running beats too large: the terminal's state decides first.
        assert_eq!(queue.admit(vec![b'a'; MAX_INPUT + 1]), Err(RejectReason::NotRunning));
        assert_eq!(queue.admit(b"a".to_vec()), Err(RejectReason::NotRunning));
        assert!(!queue.reply(b"r"));
        assert_eq!(queue.take_next(), Next::End);
    }

    #[test]
    fn close_while_writing_releases_the_item() {
        let mut queue = Queue::new();
        queue.admit(vec![b'a'; 10]).unwrap();
        assert_eq!(write(&mut queue).len(), 10);
        queue.close();
        assert_eq!(queue.take_next(), Next::End);
        assert_eq!(queue.input_bytes(), 0);
    }

    #[test]
    fn send_errors() {
        assert_eq!(send_error(RejectReason::TooLarge), ErrorCode::InputOverflow);
        assert_eq!(send_error(RejectReason::Overflow), ErrorCode::InputOverflow);
        assert_eq!(send_error(RejectReason::NotRunning), ErrorCode::NotRunning);
    }
}
