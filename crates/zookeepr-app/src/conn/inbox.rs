//! The way from every link's reader thread to the UI thread.

use std::collections::VecDeque;
use std::future::poll_fn;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Poll, Waker};

use super::Incoming;

#[derive(Default)]
struct InboxState {
    items: VecDeque<Incoming>,
    waker: Option<Waker>,
}

/// Items from every reader thread, for the UI thread. Pushing wakes the one waiting task; the UI drains whole
/// batches, so a burst of output costs one wake.
#[derive(Clone, Default)]
pub struct Inbox(Arc<Mutex<InboxState>>);

impl Inbox {
    fn lock(&self) -> std::sync::MutexGuard<'_, InboxState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn push(&self, item: Incoming) {
        let waker = {
            let mut state = self.lock();
            state.items.push_back(item);
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Whether nothing waits for the UI.
    #[cfg(feature = "ui-test")]
    pub fn is_empty(&self) -> bool {
        self.lock().items.is_empty()
    }

    /// Everything queued, without waiting.
    pub fn drain(&self) -> Vec<Incoming> {
        self.lock().items.drain(..).collect()
    }

    /// The next non-empty batch.
    pub async fn next(&self) -> Vec<Incoming> {
        poll_fn(|cx| {
            let mut state = self.lock();
            if state.items.is_empty() {
                state.waker = Some(cx.waker().clone());
                Poll::Pending
            } else {
                Poll::Ready(state.items.drain(..).collect())
            }
        })
        .await
    }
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
}
