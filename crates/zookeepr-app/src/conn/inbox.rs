//! The way from every link's reader thread to the UI thread.
//!
//! What waits here has a limit for each link ([`LIMIT`]): beyond it the link's reader waits, so the pipe and the network
//! fill up and the core's own rules hold what it has (a repaint in the place of a terminal's backlog, D23). That is right
//! for every core. A busy one never comes near it: at most 1 MiB of each attached terminal is on its way beside the
//! paints. One that keeps to no rule cannot fill the memory.

use std::collections::{HashMap, VecDeque};
use std::future::poll_fn;
use std::io;
use std::mem;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};

use zookeepr_proto::msg::DaemonMsg;

use super::{Incoming, Item, StreamFrame};

/// About how many bytes of memory of one link wait for the UI before its reader does; one item more may be let in.
pub const LIMIT: usize = 32 << 20;
/// Bytes of memory a byte of JSON takes at most once it is read, about: `0,` becomes a whole value.
const JSON_COST: usize = size_of::<serde_json::Value>() / 2;

/// The link an item came on: its environment and number.
type LinkKey = (usize, u64);

#[derive(Default)]
struct InboxState {
    items: VecDeque<(Incoming, usize)>,
    /// What the items of the last batch weigh, until the UI is through with them.
    taken: Vec<(LinkKey, usize)>,
    /// What each link has here, the last batch included.
    waiting: HashMap<LinkKey, usize>,
    waker: Option<Waker>,
}

impl InboxState {
    /// The UI is through with the last batch.
    fn release(&mut self) {
        for (link, weight) in self.taken.drain(..) {
            if let Some(waiting) = self.waiting.get_mut(&link) {
                *waiting -= weight;
                if *waiting == 0 {
                    self.waiting.remove(&link);
                }
            }
        }
    }

    fn take(&mut self) -> Vec<Incoming> {
        let mut batch = Vec::with_capacity(self.items.len());
        for (item, weight) in self.items.drain(..) {
            self.taken.push(((item.env, item.link), weight));
            batch.push(item);
        }
        batch
    }
}

/// Items from every reader thread, for the UI thread. Pushing wakes the one waiting task; the UI drains whole
/// batches, so a burst of output costs one wake.
#[derive(Clone, Default)]
pub struct Inbox(Arc<(Mutex<InboxState>, Condvar)>);

impl Inbox {
    fn lock(&self) -> MutexGuard<'_, InboxState> {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues `item`. The thread of a link that has [`LIMIT`] here waits first, but not to say that the link is over.
    pub fn push(&self, item: Incoming) {
        let waits = !matches!(item.item, Item::Why(_) | Item::Ended(_) | Item::NoWelcome);
        self.queue(item, waits);
    }

    /// [`Inbox::push`] from the UI thread, which nobody would wake.
    #[cfg(feature = "ui-test")]
    pub fn push_here(&self, item: Incoming) {
        self.queue(item, false);
    }

    fn queue(&self, item: Incoming, waits: bool) {
        let link = (item.env, item.link);
        let weight = weight(&item.item);
        let mut state = self.lock();
        while waits && state.waiting.get(&link).is_some_and(|waiting| *waiting >= LIMIT) {
            state = self.0.1.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        *state.waiting.entry(link).or_default() += weight;
        state.items.push_back((item, weight));
        // Before the lock is let go: who puts something in next and finds no waker knows that the UI is due to run.
        if let Some(waker) = state.waker.take() {
            waker.wake();
        }
    }

    /// Whether nothing waits for the UI.
    #[cfg(feature = "ui-test")]
    pub fn is_empty(&self) -> bool {
        self.lock().items.is_empty()
    }

    /// Everything queued, without waiting. The batch before it is done with.
    pub fn drain(&self) -> Vec<Incoming> {
        let mut state = self.lock();
        state.release();
        let batch = state.take();
        drop(state);
        self.0.1.notify_all();
        batch
    }

    /// The next non-empty batch. The one before it is done with.
    pub async fn next(&self) -> Vec<Incoming> {
        poll_fn(|cx| {
            let batch = self.drain();
            if !batch.is_empty() {
                return Poll::Ready(batch);
            }
            let mut state = self.lock();
            if state.items.is_empty() {
                state.waker = Some(cx.waker().clone());
                return Poll::Pending;
            }
            Poll::Ready(state.take())
        })
        .await
    }

    /// Items of the last batch that the UI has not come to, each with its place in it: they come first in the next one.
    pub fn give_back(&self, items: Vec<(usize, Incoming)>) {
        let mut state = self.lock();
        for (at, item) in items.into_iter().rev() {
            // It goes on weighing as before.
            let weight = state.taken.get_mut(at).map_or(0, |(_, weight)| mem::take(weight));
            state.items.push_front((item, weight));
        }
    }
}

/// About how much memory `item` takes.
fn weight(item: &Item) -> usize {
    /// Counts what is written.
    struct Count(usize);
    impl io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let held = match item {
        Item::Stream {
            frame: StreamFrame::Data(bytes),
            ..
        } => bytes.len(),
        Item::Msg(msg) => {
            let mut count = Count(0);
            // An event this build does not know is not written, and carries nothing.
            let _ = match msg {
                DaemonMsg::Welcome(welcome) => serde_json::to_writer(&mut count, welcome),
                DaemonMsg::Refused(refused) => serde_json::to_writer(&mut count, refused),
                DaemonMsg::Response(response) => serde_json::to_writer(&mut count, response),
                DaemonMsg::Event(event) => serde_json::to_writer(&mut count, event),
            };
            count.0 * JSON_COST
        }
        Item::BadEvent { ev, why } => ev.len() + why.len(),
        _ => 0,
    };
    size_of::<Incoming>() + held
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::super::Item;
    use super::*;

    /// Runs `future` on this thread, parked between polls: a push that wakes nobody hangs the test.
    fn block_on<T>(future: impl Future<Output = T>) -> T {
        struct Unpark(thread::Thread);
        impl std::task::Wake for Unpark {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
        }
        let waker = Waker::from(Arc::new(Unpark(thread::current())));
        let mut context = std::task::Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
                return value;
            }
            thread::park();
        }
    }

    #[test]
    fn inbox_batches_and_wakes() {
        let inbox = Inbox::default();
        let item = |link| Incoming {
            env: 0,
            link,
            item: Item::Ended(String::new()),
        };
        inbox.push(item(1));
        inbox.push(item(2));
        let batch = block_on(inbox.next());
        assert_eq!(batch.len(), 2);
        let other = inbox.clone();
        let t = thread::spawn(move || other.push(item(3)));
        let batch = block_on(inbox.next());
        t.join().unwrap();
        assert_eq!(batch, vec![item(3)]);
        assert!(inbox.drain().is_empty());
    }

    fn output(link: u64, bytes: usize) -> Incoming {
        Incoming {
            env: 0,
            link,
            item: Item::Stream {
                stream: 1,
                frame: StreamFrame::Data(vec![b'x'; bytes]),
            },
        }
    }

    fn ended(link: u64) -> Incoming {
        Incoming {
            env: 0,
            link,
            item: Item::Ended(String::new()),
        }
    }

    /// A thread that takes the UI's waker has woken it before anything else is put in: what the UI thread adds then is read
    /// with the next run, not whenever that thread goes on.
    #[test]
    fn a_push_after_another_finds_the_ui_woken() {
        struct Slow(std::sync::mpsc::Sender<()>, std::sync::atomic::AtomicBool);
        impl std::task::Wake for Slow {
            fn wake(self: Arc<Self>) {
                self.0.send(()).unwrap();
                thread::sleep(NOT_YET);
                self.1.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        let item = || Incoming {
            env: 0,
            link: 1,
            item: Item::NoWelcome,
        };
        let inbox = Inbox::default();
        let (wakes, waking) = std::sync::mpsc::channel();
        let slow = Arc::new(Slow(wakes, false.into()));
        let waker = Waker::from(slow.clone());
        let mut next = std::pin::pin!(inbox.next());
        assert!(
            next.as_mut()
                .poll(&mut std::task::Context::from_waker(&waker))
                .is_pending()
        );
        let through = push_aside(&inbox, item());
        waking.recv_timeout(SOON).expect("the UI is woken");
        inbox.push_here(item());
        assert!(slow.1.load(std::sync::atomic::Ordering::SeqCst), "not woken yet");
        through.recv_timeout(SOON).expect("the push is through");
    }

    /// Pushes `item` on a thread of its own, and says when that is through.
    fn push_aside(inbox: &Inbox, item: Incoming) -> std::sync::mpsc::Receiver<()> {
        let (tx, rx) = std::sync::mpsc::channel();
        let inbox = inbox.clone();
        thread::spawn(move || {
            inbox.push(item);
            tx.send(()).unwrap();
        });
        rx
    }

    /// Long enough for a push that does not wait, on a busy machine; one that wrongly waits hangs until then.
    const SOON: std::time::Duration = std::time::Duration::from_secs(20);
    const NOT_YET: std::time::Duration = std::time::Duration::from_millis(50);

    /// A core that sends more than the window takes waits, with all it has beyond that still at its end; the end of the
    /// link and the other links do not wait for it.
    #[test]
    fn a_link_with_too_much_here_waits_until_the_batch_is_done_with() {
        let inbox = Inbox::default();
        inbox.push(output(1, LIMIT - 4096));
        inbox.push(output(1, 8192));
        let more = push_aside(&inbox, output(1, 1));
        assert!(more.recv_timeout(NOT_YET).is_err(), "it waits");
        push_aside(&inbox, output(2, 1))
            .recv_timeout(SOON)
            .expect("another link");
        push_aside(&inbox, ended(1)).recv_timeout(SOON).expect("the end");
        assert_eq!(inbox.drain().len(), 4);
        assert!(
            more.recv_timeout(NOT_YET).is_err(),
            "the batch is still in the UI's hands"
        );
        let next = inbox.drain();
        more.recv_timeout(SOON).expect("room again");
        assert_eq!(next.len() + inbox.drain().len(), 1);
        inbox.drain();
        assert!(inbox.lock().waiting.is_empty(), "nothing is counted twice or kept");
    }

    /// What the UI did not come to is first in the next batch, in order, and still counts.
    #[test]
    fn items_given_back_come_first_and_still_weigh() {
        let inbox = Inbox::default();
        for link in 1..=4 {
            inbox.push(ended(link));
        }
        inbox.push(output(5, LIMIT));
        let batch = inbox.drain();
        inbox.push(ended(6));
        let held = batch.into_iter().enumerate().filter(|(at, _)| [1, 2, 4].contains(at));
        inbox.give_back(held.collect());
        let links: Vec<u64> = inbox.drain().iter().map(|item| item.link).collect();
        assert_eq!(links, [2, 3, 5, 6]);
        inbox.give_back(vec![(2, output(5, LIMIT))]);
        inbox.drain();
        let more = push_aside(&inbox, output(5, 1));
        assert!(more.recv_timeout(NOT_YET).is_err(), "it weighs as before");
        inbox.drain();
        more.recv_timeout(SOON).expect("room again");
    }

    /// Small messages take many times their size once they are read, and still no more than about the limit.
    #[test]
    fn messages_weigh_what_they_take() {
        let answer = |value: serde_json::Value| {
            weight(&Item::Msg(DaemonMsg::Response(zookeepr_proto::msg::Response {
                id: 1,
                reply: zookeepr_proto::msg::Reply::Ok(value),
            })))
        };
        let numbers = answer(serde_json::json!(vec![0; 1000]));
        assert!(numbers >= 1000 * size_of::<serde_json::Value>(), "{numbers}");
        assert!(numbers < 1_100 * size_of::<serde_json::Value>(), "{numbers}");
        assert!(weight(&output(1, 5000).item) >= 5000 + size_of::<Incoming>());
        let event = Item::BadEvent {
            ev: "e".repeat(5000),
            why: "w".repeat(5000),
        };
        assert_eq!(weight(&event), 10_000 + size_of::<Incoming>());
        assert!(weight(&Item::NoWelcome) >= size_of::<Incoming>());
    }
}
