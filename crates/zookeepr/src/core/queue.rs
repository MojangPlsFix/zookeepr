//! The stream-0 outbound queue of one client (D46, PLAN §Errors and backpressure, §Threading model).
//!
//! Pure accounting only: the IO shell (`ipc::conn`) wraps it in a mutex and condvar, and shuts the socket down
//! when [`OutQueue::push`] reports [`Push::Overflow`]. A queue that would hold more than its cap is a stuck
//! consumer: it is dropped whole, never trimmed, and the client reconnects and resubscribes for a snapshot.
//!
//! Only stream-0 messages count toward the cap. Attach-stream frames ([`OutQueue::push_free`]) share the FIFO but
//! are bounded by their own flow (M1.T9: the 1 MiB credit window plus one outstanding paint per stream), so a
//! viewer that stops reading never costs the connection its stream 0.

use std::collections::VecDeque;

/// Stream-0 outbound cap per client: 8 MiB of encoded frames not yet written to the socket.
pub const CLIENT_QUEUE_CAP: usize = 8 << 20;

/// Test hook (`test-hooks` builds only) overriding [`CLIENT_QUEUE_CAP`].
pub const QUEUE_CAP_HOOK: &str = "ZOOKEEPR_TEST_CLIENT_QUEUE_CAP";

/// The cap for a hook value: a positive byte count, else [`CLIENT_QUEUE_CAP`].
pub fn queue_cap(hook: Option<&str>) -> usize {
    hook.and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|&cap| cap > 0)
        .unwrap_or(CLIENT_QUEUE_CAP)
}

/// The result of [`OutQueue::push`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Push {
    Queued,
    /// The item would take the queue past its cap: the queue is now dead and empty, and the client must be
    /// shut down.
    Overflow,
    /// The queue is closing or dead; the item was dropped.
    Closed,
}

/// The result of [`OutQueue::pop`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pop<T> {
    Item(T),
    /// Open and empty: the writer waits for the next push.
    Empty,
    /// Closed and flushed, or dead: the writer stops.
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Open,
    /// Closed gracefully: queued items are still written, new ones are refused.
    Closing,
    /// Overflowed or killed: nothing more is written.
    Dead,
}

/// A FIFO of encoded frames with a byte cap.
#[derive(Debug)]
pub struct OutQueue<T> {
    /// Each item with the bytes it counts toward the cap.
    items: VecDeque<(T, usize)>,
    bytes: usize,
    cap: usize,
    state: State,
}

impl<T: AsRef<[u8]>> OutQueue<T> {
    pub fn new(cap: usize) -> Self {
        Self {
            items: VecDeque::new(),
            bytes: 0,
            cap,
            state: State::Open,
        }
    }

    /// Queues `item` unless that takes the queue past its cap.
    pub fn push(&mut self, item: T) -> Push {
        if self.state != State::Open {
            return Push::Closed;
        }
        let len = item.as_ref().len();
        if self.bytes.saturating_add(len) > self.cap {
            self.kill();
            return Push::Overflow;
        }
        self.bytes += len;
        self.items.push_back((item, len));
        Push::Queued
    }

    /// Queues `item` in order without counting it toward the cap.
    pub fn push_free(&mut self, item: T) -> Push {
        if self.state != State::Open {
            return Push::Closed;
        }
        self.items.push_back((item, 0));
        Push::Queued
    }

    /// The next item to write.
    pub fn pop(&mut self) -> Pop<T> {
        if self.state == State::Dead {
            return Pop::Done;
        }
        match self.items.pop_front() {
            Some((item, counted)) => {
                self.bytes -= counted;
                Pop::Item(item)
            }
            None if self.state == State::Closing => Pop::Done,
            None => Pop::Empty,
        }
    }

    /// Graceful close: what is queued is still written, nothing new is accepted.
    pub fn close(&mut self) {
        if self.state == State::Open {
            self.state = State::Closing;
        }
    }

    /// Drops everything queued; nothing more is written.
    pub fn kill(&mut self) {
        self.state = State::Dead;
        self.items.clear();
        self.bytes = 0;
    }

    /// Counted bytes queued and not yet popped.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Whether the queue overflowed or was killed.
    pub fn is_dead(&self) -> bool {
        self.state == State::Dead
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(len: usize) -> Vec<u8> {
        vec![0; len]
    }

    #[test]
    fn cap_defaults_to_8_mib_and_takes_only_positive_hook_values() {
        assert_eq!(CLIENT_QUEUE_CAP, 8 * 1024 * 1024);
        assert_eq!(queue_cap(None), CLIENT_QUEUE_CAP);
        assert_eq!(queue_cap(Some("65536")), 65536);
        assert_eq!(queue_cap(Some(" 1 ")), 1);
        assert_eq!(queue_cap(Some("0")), CLIENT_QUEUE_CAP);
        assert_eq!(queue_cap(Some("-5")), CLIENT_QUEUE_CAP);
        assert_eq!(queue_cap(Some("lots")), CLIENT_QUEUE_CAP);
        assert_eq!(queue_cap(Some("")), CLIENT_QUEUE_CAP);
    }

    #[test]
    fn exactly_the_cap_is_queued_one_byte_more_overflows() {
        let mut q = OutQueue::new(10);
        assert_eq!(q.push(item(4)), Push::Queued);
        assert_eq!(q.push(item(6)), Push::Queued);
        assert_eq!(q.bytes(), 10);
        assert!(!q.is_dead());
        assert_eq!(q.push(item(1)), Push::Overflow);
        assert!(q.is_dead());
        assert_eq!(q.bytes(), 0);
        assert_eq!(q.pop(), Pop::Done);
        assert_eq!(q.push(item(1)), Push::Closed);
    }

    #[test]
    fn a_single_item_over_the_cap_overflows_an_empty_queue() {
        let mut q = OutQueue::new(8);
        assert_eq!(q.push(item(9)), Push::Overflow);
        assert!(q.is_dead());
    }

    #[test]
    fn popping_frees_room_in_fifo_order() {
        let mut q = OutQueue::new(10);
        assert_eq!(q.push(vec![1; 6]), Push::Queued);
        assert_eq!(q.push(vec![2; 4]), Push::Queued);
        assert_eq!(q.pop(), Pop::Item(vec![1; 6]));
        assert_eq!(q.bytes(), 4);
        assert_eq!(q.push(item(6)), Push::Queued);
        assert_eq!(q.pop(), Pop::Item(vec![2; 4]));
        assert_eq!(q.bytes(), 6);
        assert_eq!(q.pop(), Pop::Item(item(6)));
        assert_eq!(q.pop(), Pop::Empty);
        assert_eq!(q.bytes(), 0);
    }

    #[test]
    fn close_flushes_what_is_queued_then_reports_done() {
        let mut q = OutQueue::new(10);
        assert_eq!(q.push(vec![7]), Push::Queued);
        q.close();
        assert_eq!(q.push(vec![8]), Push::Closed);
        assert_eq!(q.pop(), Pop::Item(vec![7]));
        assert_eq!(q.pop(), Pop::Done);
        assert!(!q.is_dead());
    }

    #[test]
    fn free_items_keep_their_place_but_never_count() {
        let mut q = OutQueue::new(10);
        assert_eq!(q.push(vec![1; 6]), Push::Queued);
        assert_eq!(q.push_free(vec![2; 100]), Push::Queued);
        assert_eq!(q.bytes(), 6);
        assert_eq!(q.push(vec![3; 4]), Push::Queued);
        assert_eq!(q.bytes(), 10);
        assert_eq!(q.pop(), Pop::Item(vec![1; 6]));
        assert_eq!(q.bytes(), 4);
        assert_eq!(q.pop(), Pop::Item(vec![2; 100]));
        assert_eq!(q.bytes(), 4);
        assert_eq!(q.pop(), Pop::Item(vec![3; 4]));
        assert_eq!(q.bytes(), 0);
        q.close();
        assert_eq!(q.push_free(vec![4]), Push::Closed);
        assert_eq!(q.pop(), Pop::Done);
        let mut dead = OutQueue::new(1);
        assert_eq!(dead.push(vec![0; 2]), Push::Overflow);
        assert_eq!(dead.push_free(vec![0]), Push::Closed);
        assert_eq!(dead.pop(), Pop::Done);
    }

    #[test]
    fn kill_drops_everything_and_close_does_not_revive() {
        let mut q = OutQueue::new(10);
        assert_eq!(q.push(vec![7]), Push::Queued);
        q.kill();
        q.close();
        assert!(q.is_dead());
        assert_eq!(q.bytes(), 0);
        assert_eq!(q.pop(), Pop::Done);
    }
}
