//! The client registry and event fan-out (PLAN §Events). One mutex orders everything that needs a global
//! order: the event `seq`, the subscription snapshot point, the roles seen by the handshake and the idle load.
//! Lock order is always registry → client queue.
//!
//! With idle exit enabled, every change of the load (a client added or removed, a role accepted, the terminal
//! counts) re-evaluates the idle deadline under the lock and re-arms the timer thread when it moved.

use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use serde::Serialize;
use zookeepr_proto::handshake::Role;
use zookeepr_proto::msg::EventBody;

use super::clock::DaemonClock;
use super::conn::{ClientQueue, encode};
use crate::core::idle::{IdleTimer, Load, counted};
use crate::core::info::Live;
use crate::core::timer::Cmd;

/// The timer thread's deadlines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Deadline {
    Idle,
}

/// Idle-exit wiring: the clock the deadline is measured on and the timer thread that sleeps until it.
pub(crate) struct IdleHook {
    pub(crate) clock: Arc<DaemonClock>,
    pub(crate) timer: Sender<Cmd<Deadline>>,
}

struct IdleState {
    hook: IdleHook,
    timer: IdleTimer,
    /// The deadline the timer thread holds.
    armed: Option<u64>,
}

pub(crate) type ClientId = u64;

/// `zookeepr_proto::msg::Event` serialized from a borrowed body.
#[derive(Serialize)]
struct EventRef<'a> {
    seq: u64,
    #[serde(flatten)]
    body: &'a EventBody,
}

struct Entry {
    queue: Arc<ClientQueue>,
    role: Option<Role>,
    subscribed: bool,
}

#[derive(Default)]
struct Registry {
    /// The `seq` of the last event published; a snapshot taken now has this `seq`.
    seq: u64,
    next_id: ClientId,
    clients: HashMap<ClientId, Entry>,
    live_terminals: u32,
    pending: u32,
    idle: Option<IdleState>,
}

impl Registry {
    fn has_role(&self, role: Role) -> bool {
        self.clients.values().any(|e| e.role == Some(role))
    }

    fn live(&self) -> Live {
        Live {
            live_terminals: self.live_terminals,
            pending: self.pending,
            app_attached: self.has_role(Role::App),
            keeper_connected: self.has_role(Role::Keepalive),
        }
    }

    fn load(&self) -> Load {
        let clients = self.clients.values().filter(|e| counted(e.role)).count();
        Load {
            live_terminals: self.live_terminals,
            pending: self.pending,
            clients: u32::try_from(clients).unwrap_or(u32::MAX),
        }
    }

    /// Re-evaluates the idle deadline after a change and tells the timer thread when it moved.
    fn retime(&mut self) {
        let load = self.load();
        let Some(idle) = &mut self.idle else { return };
        let deadline = idle.timer.observe(load, idle.hook.clock.mono_ms());
        if deadline == idle.armed {
            return;
        }
        idle.armed = deadline;
        let cmd = match deadline {
            Some(at) => Cmd::Arm(Deadline::Idle, at),
            None => Cmd::Cancel(Deadline::Idle),
        };
        // The timer thread outlives every client; a send fails only while the server shuts down.
        let _ = idle.hook.timer.send(cmd);
    }
}

#[derive(Default)]
pub(crate) struct Hub {
    reg: Mutex<Registry>,
    changed: Condvar,
}

impl Hub {
    /// A hub whose idle deadline drives `hook`, starting with the given terminal counts at the clock's now.
    pub(crate) fn with_idle(hook: IdleHook, live_terminals: u32, pending: u32) -> Self {
        let mut reg = Registry {
            live_terminals,
            pending,
            ..Registry::default()
        };
        let timer = IdleTimer::new(reg.load(), hook.clock.mono_ms());
        reg.idle = Some(IdleState {
            hook,
            timer,
            armed: None,
        });
        reg.retime();
        Self {
            reg: Mutex::new(reg),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.reg.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Updates the terminal counts (live terminals; pending/backoff records, queued resumes, admitted spawns and
    /// long operations).
    pub(crate) fn set_terminals(&self, live_terminals: u32, pending: u32) {
        let mut reg = self.lock();
        reg.live_terminals = live_terminals;
        reg.pending = pending;
        reg.retime();
    }

    /// Whether the idle deadline has passed (checked again when the timer fires: a client may have connected).
    pub(crate) fn idle_expired(&self) -> bool {
        let reg = self.lock();
        reg.idle
            .as_ref()
            .is_some_and(|idle| idle.timer.expired(idle.hook.clock.mono_ms()))
    }

    pub(crate) fn add(&self, queue: Arc<ClientQueue>) -> ClientId {
        let mut reg = self.lock();
        reg.next_id += 1;
        let id = reg.next_id;
        reg.clients.insert(
            id,
            Entry {
                queue,
                role: None,
                subscribed: false,
            },
        );
        reg.retime();
        id
    }

    pub(crate) fn remove(&self, id: ClientId) {
        let mut reg = self.lock();
        reg.clients.remove(&id);
        reg.retime();
        drop(reg);
        self.changed.notify_all();
    }

    /// Runs `decide` against the current live state under the registry lock and records the role it returns,
    /// so two `keepalive` hellos can never both be welcomed.
    pub(crate) fn decide<A>(&self, id: ClientId, decide: impl FnOnce(Live) -> (A, Option<Role>)) -> A {
        let mut reg = self.lock();
        let (action, role) = decide(reg.live());
        if let Some(entry) = reg.clients.get_mut(&id)
            && entry.role != role
        {
            entry.role = role;
            reg.retime();
        }
        action
    }

    /// Queues the snapshot reply built for the current `seq` and registers the client for events, atomically:
    /// every event it receives afterwards has a greater `seq`. A client may subscribe again (a fresh snapshot).
    pub(crate) fn subscribe(&self, id: ClientId, reply: impl FnOnce(u64) -> Option<Arc<[u8]>>) {
        let mut reg = self.lock();
        let seq = reg.seq;
        let Some(entry) = reg.clients.get_mut(&id) else {
            return;
        };
        if let Some(frame) = reply(seq) {
            entry.subscribed = entry.queue.push(frame);
        }
    }

    /// Publishes one event to every subscriber under the next `seq`, encoded once. A subscriber whose queue
    /// overflows is shut down and unsubscribed; the others are unaffected. Returns the event's `seq`.
    pub(crate) fn publish(&self, body: &EventBody) -> u64 {
        let mut reg = self.lock();
        reg.seq += 1;
        let seq = reg.seq;
        let Some(frame) = encode(&EventRef { seq, body }) else {
            return seq;
        };
        for entry in reg.clients.values_mut().filter(|e| e.subscribed) {
            entry.subscribed = entry.queue.push(Arc::clone(&frame));
        }
        seq
    }

    pub(crate) fn queues(&self) -> Vec<Arc<ClientQueue>> {
        self.lock().clients.values().map(|e| Arc::clone(&e.queue)).collect()
    }

    /// Waits until every client has been removed, or `deadline` passes. Returns whether the registry is empty.
    pub(crate) fn wait_empty(&self, deadline: Instant) -> bool {
        let mut reg = self.lock();
        while !reg.clients.is_empty() {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            reg = self
                .changed
                .wait_timeout(reg, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }
}
