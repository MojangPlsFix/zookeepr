//! The FakeCores of the process: one per key, and more copies of a key many cases wait for.
//!
//! One app is connected to a copy at a time, since attaches and resizes of two apps would fight over the core's
//! terminals. Most of the suite runs on `base-c3`: with one copy those cases ran one after another, whatever the
//! number of test threads. The copies are seeded alike, but each core mints its own ids, so a case stays on the copy
//! it first asked for ([`copy_of`]): every id it looks up and every frame it reads is of that one.

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, Condvar, LazyLock, Mutex, OnceLock, PoisonError},
};

use super::{FakeCore, lock};

/// The most copies of one key; a fourth seeds for as long as it saves.
const COPIES: usize = 3;
/// A further copy starts once each one has this many cases: one with its app connected and one waiting for its turn.
const CASES: usize = 2;

/// A started core, or why it did not start.
type Started = Result<Arc<FakeCore>, String>;

/// One seeded FakeCore of a key.
#[derive(Default)]
pub(super) struct Copy {
    /// Started on first use; a copy that failed to start keeps its failure, so every case on it reports that instead
    /// of seeding over the leftovers.
    core: OnceLock<Started>,
    /// Whether an app is connected, and the wake-up of a case waiting for its turn.
    busy: Mutex<bool>,
    freed: Condvar,
}

impl Copy {
    /// Its core, seeded on first use.
    pub(super) fn core(&self, key: &str) -> Arc<FakeCore> {
        let core = self.core.get_or_init(|| {
            std::panic::catch_unwind(|| FakeCore::start(key))
                .map(Arc::new)
                .map_err(|payload| {
                    payload
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                        .unwrap_or_default()
                })
        });
        match core {
            Ok(core) => core.clone(),
            Err(why) => panic!("FakeCore {key} did not start: {why}"),
        }
    }
}

/// The turn of the one app connected to a copy; given back on drop.
pub(super) struct AppTurn(Arc<Copy>);

impl AppTurn {
    pub(super) fn take(copy: Arc<Copy>) -> AppTurn {
        let mut busy = copy
            .freed
            .wait_while(lock(&copy.busy), |busy| *busy)
            .unwrap_or_else(PoisonError::into_inner);
        *busy = true;
        drop(busy);
        AppTurn(copy)
    }
}

impl Drop for AppTurn {
    fn drop(&mut self) {
        *lock(&self.0.busy) = false;
        self.0.freed.notify_one();
    }
}

/// The copies by key. The lock is held only to find one: a core starting (seconds) never blocks a case looking up
/// another's ids.
static POOL: LazyLock<Mutex<HashMap<String, Vec<Arc<Copy>>>>> = LazyLock::new(Mutex::default);

thread_local! {
    /// The copy of each key this case is on, with its place in the pool. libtest runs a case on a thread of its own,
    /// whose end gives the copies back; on one thread every case shares the first copy.
    static MINE: RefCell<HashMap<String, (usize, Arc<Copy>)>> = RefCell::default();
}

/// The copy of `key` this case is on. A case without one joins the first copy that `has` what it is after (a frame
/// rendered from it), else the one with the fewest cases, or a new one.
pub(super) fn copy_of(key: &str, has: impl Fn(usize) -> bool) -> (usize, Arc<Copy>) {
    MINE.with_borrow_mut(|mine| {
        if let Some(copy) = mine.get(key) {
            return copy.clone();
        }
        let mut pool = lock(&POOL);
        let copies = pool.entry(key.to_owned()).or_default();
        // Besides the pool's, each case on a copy holds one reference, and one more while its app is connected.
        let cases = |at: &usize| Arc::strong_count(&copies[*at]) - 1;
        let found = (0..copies.len()).find(|&at| has(at)).or_else(|| {
            (0..copies.len())
                .min_by_key(cases)
                .filter(|at| cases(at) < CASES || copies.len() == COPIES)
        });
        let at = found.unwrap_or_else(|| {
            copies.push(Arc::default());
            copies.len() - 1
        });
        let copy = (at, copies[at].clone());
        mine.insert(key.to_owned(), copy.clone());
        copy
    })
}
