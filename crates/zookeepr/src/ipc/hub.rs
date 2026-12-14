//! The client registry and event fan-out (PLAN §Events). One mutex orders everything that needs a global
//! order: the event `seq`, the subscription snapshot point and the roles seen by the handshake. Lock order is
//! always registry → client queue.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use serde::Serialize;
use zookeepr_proto::handshake::Role;
use zookeepr_proto::msg::EventBody;

use super::conn::{ClientQueue, encode};
use crate::core::info::Live;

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
}

impl Registry {
    fn has_role(&self, role: Role) -> bool {
        self.clients.values().any(|e| e.role == Some(role))
    }

    fn live(&self) -> Live {
        Live {
            live_terminals: 0,
            pending: 0,
            app_attached: self.has_role(Role::App),
            keeper_connected: self.has_role(Role::Keepalive),
        }
    }
}

#[derive(Default)]
pub(crate) struct Hub {
    reg: Mutex<Registry>,
    changed: Condvar,
}

impl Hub {
    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.reg.lock().unwrap_or_else(PoisonError::into_inner)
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
        id
    }

    pub(crate) fn remove(&self, id: ClientId) {
        self.lock().clients.remove(&id);
        self.changed.notify_all();
    }

    /// Runs `decide` against the current live state under the registry lock and records the role it returns,
    /// so two `keepalive` hellos can never both be welcomed.
    pub(crate) fn decide<A>(&self, id: ClientId, decide: impl FnOnce(Live) -> (A, Option<Role>)) -> A {
        let mut reg = self.lock();
        let (action, role) = decide(reg.live());
        if let Some(entry) = reg.clients.get_mut(&id) {
            entry.role = role;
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
