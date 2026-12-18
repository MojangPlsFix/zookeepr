//! The usage scheduler's thread and fetch workers (M4.Q4). IO shell over [`Scheduler`](super::scheduler): the
//! thread blocks in `recv()` while no automatic fetch is scheduled and in `recv_timeout(next deadline)` otherwise;
//! each automatic fetch runs on its own short-lived worker (at most one per provider). Child of `shell`, so it
//! shares the service's private state.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use super::super::creds_sys::signature_of;
use super::super::scheduler::{Seen, SeenAll, wait_for};
use super::*;

/// What wakes the scheduler thread besides its deadline.
pub(super) enum Msg {
    /// The app does (not) watch this environment: `app.view` visible and focused on its connection.
    Watch(bool),
    /// A `core.settings` push (and the starting settings).
    Switches(UsageSwitches),
    /// A fetch ended or a clock moved: look at the deadlines again.
    Wake,
    /// Answered once every message sent before has been handled and the due fetches have started.
    Sync(mpsc::Sender<()>),
}

/// The channel into the scheduler thread and the thread itself.
#[derive(Default)]
pub(super) struct Link {
    pub(super) tx: Option<mpsc::Sender<Msg>>,
    pub(super) thread: Option<thread::JoinHandle<()>>,
}

fn seen_all(state: &UsageState) -> SeenAll {
    Provider::ALL.map(|provider| state.reading(provider).map(Seen::of))
}

impl Usage {
    /// Starts the scheduler thread with the settings in force. It holds the service only weakly, so dropping the
    /// service (or [`Usage::stop`]) ends it.
    pub fn start(self: &Arc<Self>, switches: UsageSwitches) {
        let mut link = self.link.lock().unwrap_or_else(PoisonError::into_inner);
        if link.tx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let weak = Arc::downgrade(self);
        match thread::Builder::new()
            .name("zk-usage".to_owned())
            .spawn(move || run(&weak, &rx))
        {
            Ok(handle) => {
                // The thread is not running a message yet, so this cannot fail.
                let _ = tx.send(Msg::Switches(switches));
                link.tx = Some(tx);
                link.thread = Some(handle);
            }
            Err(err) => tracing::error!(%err, "cannot start the usage scheduler; polling is off"),
        }
    }

    /// Ends the scheduler thread; fetches already running finish on their own.
    pub fn stop(&self) {
        let (tx, handle) = {
            let mut link = self.link.lock().unwrap_or_else(PoisonError::into_inner);
            (link.tx.take(), link.thread.take())
        };
        drop(tx);
        if let Some(handle) = handle
            && handle.join().is_err()
        {
            tracing::error!("usage scheduler panicked");
        }
    }

    pub(super) fn send(&self, msg: Msg) {
        if let Some(tx) = &self.link.lock().unwrap_or_else(PoisonError::into_inner).tx {
            // A send fails only after the thread ended (shutdown).
            let _ = tx.send(msg);
        }
    }

    /// The app's `app.view` or connection changed: `watched` is `visible && focused` on this environment.
    pub fn watch(&self, watched: bool) {
        self.send(Msg::Watch(watched));
    }

    /// A `core.settings` push.
    pub fn switches(&self, switches: UsageSwitches) {
        self.send(Msg::Switches(switches));
    }

    /// Returns once the scheduler has handled everything sent so far (a virtual clock moved; tests).
    pub fn sync(&self) {
        let (ack, done) = mpsc::channel();
        self.send(Msg::Sync(ack));
        // An error means the thread is gone: nothing more will be handled.
        let _ = done.recv();
    }

    /// Re-reads the credential files' signatures: a changed one drops that provider's reading and backoff. No
    /// fetch follows by itself.
    pub(super) fn check_credentials(&self) {
        // One check at a time (the scheduler's and a reload's): a check that stat'ed before another one's newer
        // observation would record its older signatures after it, two changes for one.
        let _one = self.checks.lock().unwrap_or_else(PoisonError::into_inner);
        for implementation in self.providers() {
            let provider = implementation.provider();
            let signatures: Vec<_> = implementation
                .credential_files()
                .iter()
                .map(|file| signature_of(file))
                .collect();
            let mut inner = self.lock();
            if inner.sched.observe(provider, &signatures) {
                let delta = inner.state.forget(provider);
                self.settle(inner, delta);
            }
        }
    }

    /// How long the thread may block: until the next automatic fetch is due, or without a deadline.
    pub(super) fn next_wait(&self) -> Option<Duration> {
        let deadline = {
            let inner = self.lock();
            inner.sched.next_deadline(&seen_all(&inner.state))
        };
        wait_for(deadline, self.host.wall_ms())
    }

    /// Handles one wake-up: the message, the credential files, then whatever fetches are due.
    pub(super) fn on_msg(self: &Arc<Self>, msg: Msg) {
        let now = self.host.wall_ms();
        let mut ack = None;
        match msg {
            Msg::Watch(watched) => {
                let changed = {
                    let mut inner = self.lock();
                    let changed = inner.sched.watched() != watched;
                    inner.sched.set_watched(watched, now);
                    changed
                };
                if changed {
                    tracing::info!(watched, "usage: the app {} this environment", watch_verb(watched));
                }
            }
            Msg::Switches(switches) => self.lock().sched.set_switches(switches),
            Msg::Wake => {}
            Msg::Sync(done) => ack = Some(done),
        }
        self.check_credentials();
        let due = {
            let mut inner = self.lock();
            let seen = seen_all(&inner.state);
            inner.sched.due(now, &seen)
        };
        for provider in due {
            self.spawn_fetch(provider);
        }
        if let Some(done) = ack {
            let _ = done.send(());
        }
    }

    /// Runs the automatic fetch of `provider` (already marked in flight) on its own thread.
    fn spawn_fetch(self: &Arc<Self>, provider: Provider) {
        let usage = Arc::clone(self);
        let spawned = thread::Builder::new().name("zk-usage-fetch".to_owned()).spawn(move || {
            let switches = usage.lock().sched.switches();
            {
                let _flight = Flight {
                    usage: &usage,
                    provider,
                };
                usage.fetch_one(provider, &switches, false);
            }
            usage.send(Msg::Wake);
        });
        if let Err(err) = spawned {
            tracing::error!(%err, ?provider, "cannot start a usage fetch");
            self.lock().sched.end_flight(provider);
        }
    }
}

/// How the log names a watch transition (tests wait for it before they move the clock).
const fn watch_verb(watched: bool) -> &'static str {
    if watched { "watches" } else { "stopped watching" }
}

fn run(weak: &Weak<Usage>, rx: &mpsc::Receiver<Msg>) {
    loop {
        // No strong reference while blocked, so the service can be dropped.
        let wait = match weak.upgrade() {
            Some(usage) => usage.next_wait(),
            None => return,
        };
        let msg = match wait {
            None => match rx.recv() {
                Ok(msg) => msg,
                Err(_) => return,
            },
            Some(wait) => match rx.recv_timeout(wait) {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => Msg::Wake,
                Err(RecvTimeoutError::Disconnected) => return,
            },
        };
        match weak.upgrade() {
            Some(usage) => usage.on_msg(msg),
            None => return,
        }
    }
}
