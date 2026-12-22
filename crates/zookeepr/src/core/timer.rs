//! The daemon timer thread (D15, PLAN §Threading model): one thread holds every armed deadline and sleeps until
//! the earliest; with none armed it blocks on its inbox with no timeout, so an idle daemon has no periodic
//! wakeups. Generic over the inbox and the clock so the virtual test clock and unit tests drive it.

use std::sync::mpsc::Sender;

/// A command for the timer thread.
#[derive(Debug)]
pub enum Cmd<K> {
    /// Arms (or re-arms) `K` at a monotonic time in ms.
    Arm(K, u64),
    Cancel(K),
    /// Fires every deadline due now, then acknowledges (the virtual clock's `test.clock` waits on this).
    Sync(Sender<()>),
    Quit,
}

/// What a wait on the inbox produced.
#[derive(Debug)]
pub enum Recv<K> {
    Cmd(Cmd<K>),
    /// The deadline passed.
    Timeout,
    /// Every sender is gone.
    Closed,
}

/// The timer thread's inbox and clock.
pub trait Inbox<K> {
    fn now_ms(&self) -> u64;
    /// Blocks until a command arrives, with no timeout.
    fn recv(&mut self) -> Recv<K>;
    /// Blocks until a command arrives or the clock reaches `deadline_ms`.
    fn recv_until(&mut self, deadline_ms: u64) -> Recv<K>;
}

/// The armed deadlines, one per key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deadlines<K> {
    armed: Vec<(K, u64)>,
}

impl<K> Default for Deadlines<K> {
    fn default() -> Self {
        Self { armed: Vec::new() }
    }
}

impl<K: PartialEq> Deadlines<K> {
    pub fn arm(&mut self, key: K, at_ms: u64) {
        self.cancel(&key);
        self.armed.push((key, at_ms));
    }

    pub fn cancel(&mut self, key: &K) {
        self.armed.retain(|(k, _)| k != key);
    }

    /// The earliest armed deadline.
    pub fn next(&self) -> Option<u64> {
        self.armed.iter().map(|&(_, at)| at).min()
    }

    /// Removes and returns every key due at `now_ms`, earliest first.
    pub fn take_due(&mut self, now_ms: u64) -> Vec<K> {
        let (mut due, rest): (Vec<_>, Vec<_>) = self.armed.drain(..).partition(|&(_, at)| at <= now_ms);
        self.armed = rest;
        due.sort_by_key(|&(_, at)| at);
        due.into_iter().map(|(k, _)| k).collect()
    }
}

/// Runs the timer loop until [`Cmd::Quit`] or a closed inbox, calling `fire` for each deadline as it comes due.
pub fn run<K: PartialEq>(inbox: &mut impl Inbox<K>, mut fire: impl FnMut(K)) {
    let mut deadlines = Deadlines::default();
    let mut acks: Vec<Sender<()>> = Vec::new();
    loop {
        for key in deadlines.take_due(inbox.now_ms()) {
            fire(key);
        }
        for ack in acks.drain(..) {
            // A waiter that gave up needs no answer.
            let _ = ack.send(());
        }
        let received = match deadlines.next() {
            None => inbox.recv(),
            Some(at) => inbox.recv_until(at),
        };
        match received {
            Recv::Cmd(Cmd::Arm(key, at)) => deadlines.arm(key, at),
            Recv::Cmd(Cmd::Cancel(key)) => deadlines.cancel(&key),
            Recv::Cmd(Cmd::Sync(ack)) => acks.push(ack),
            Recv::Timeout => {}
            Recv::Cmd(Cmd::Quit) | Recv::Closed => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::mpsc;

    use super::*;

    /// A scripted inbox over a fake clock: each wait records itself and pops the next scripted event. A
    /// `Timeout` advances the clock to the deadline it waited for, unless the timeouts are `early`.
    struct Fake {
        now: u64,
        script: VecDeque<Recv<&'static str>>,
        waits: Vec<Option<u64>>,
        early: bool,
    }

    impl Fake {
        fn new(script: Vec<Recv<&'static str>>) -> Self {
            Self {
                now: 0,
                script: script.into(),
                waits: Vec::new(),
                early: false,
            }
        }

        fn pop(&mut self, deadline: Option<u64>) -> Recv<&'static str> {
            self.waits.push(deadline);
            let next = self.script.pop_front().unwrap_or(Recv::Closed);
            if let (Recv::Timeout, Some(at), false) = (&next, deadline, self.early) {
                self.now = at;
            }
            next
        }
    }

    impl Inbox<&'static str> for Fake {
        fn now_ms(&self) -> u64 {
            self.now
        }
        fn recv(&mut self) -> Recv<&'static str> {
            self.pop(None)
        }
        fn recv_until(&mut self, deadline_ms: u64) -> Recv<&'static str> {
            self.pop(Some(deadline_ms))
        }
    }

    #[test]
    fn sleeps_until_next_deadline_only() {
        // AC-CORE-36: no deadline → plain recv(); deadlines at 5 s and 2 s → one wake at 2 s; a cancelled one
        // never fires.
        let mut inbox = Fake::new(vec![
            Recv::Cmd(Cmd::Arm("five", 5_000)),
            Recv::Cmd(Cmd::Arm("two", 2_000)),
            Recv::Timeout,
            Recv::Cmd(Cmd::Cancel("five")),
        ]);
        let mut fires = Vec::new();
        run(&mut inbox, |k| fires.push(k));
        assert_eq!(fires, vec!["two"]);
        assert_eq!(inbox.waits, vec![None, Some(5_000), Some(2_000), Some(5_000), None]);
        assert_eq!(inbox.now, 2_000);
    }

    #[test]
    fn rearm_moves_and_due_fire_in_order() {
        let mut inbox = Fake::new(vec![
            Recv::Cmd(Cmd::Arm("a", 3_000)),
            Recv::Cmd(Cmd::Arm("a", 1_000)),
            Recv::Cmd(Cmd::Arm("b", 1_000)),
            Recv::Timeout,
            Recv::Cmd(Cmd::Arm("c", 0)),
            Recv::Cmd(Cmd::Quit),
            Recv::Cmd(Cmd::Arm("never", 0)),
        ]);
        let mut fires = Vec::new();
        run(&mut inbox, |k| fires.push(k));
        assert_eq!(fires, vec!["a", "b", "c"]);
        assert_eq!(
            inbox.waits,
            vec![None, Some(3_000), Some(1_000), Some(1_000), None, None]
        );
    }

    #[test]
    fn sync_acks_after_due_deadlines_fired() {
        let (tx, rx) = mpsc::channel();
        let mut inbox = Fake::new(vec![Recv::Cmd(Cmd::Arm("idle", 0)), Recv::Cmd(Cmd::Sync(tx))]);
        let mut fires = Vec::new();
        run(&mut inbox, |k| fires.push(k));
        assert_eq!(fires, vec!["idle"]);
        assert_eq!(rx.try_recv(), Ok(()));
        // A spurious timeout before the deadline fires nothing.
        let mut inbox = Fake::new(vec![Recv::Cmd(Cmd::Arm("x", 10)), Recv::Timeout]);
        inbox.early = true;
        let mut fires = Vec::new();
        run(&mut inbox, |k| fires.push(k));
        assert!(fires.is_empty());
        assert_eq!(inbox.waits, vec![None, Some(10), Some(10)]);
    }

    #[test]
    fn deadlines_take_due_inclusive_and_sorted() {
        let mut d = Deadlines::default();
        assert_eq!(d.next(), None);
        d.arm("late", 9);
        d.arm("early", 4);
        d.arm("edge", 5);
        assert_eq!(d.next(), Some(4));
        assert_eq!(d.take_due(5), vec!["early", "edge"]);
        assert_eq!(d.next(), Some(9));
        assert!(d.take_due(8).is_empty());
        d.cancel(&"late");
        assert_eq!(d.next(), None);
    }
}
