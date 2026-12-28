//! The client registry and event fan-out (PLAN §Events). One mutex orders everything that needs a global
//! order: the event `seq`, the subscription snapshot point, the roles seen by the handshake and the idle load.
//! Lock order is always registry → client queue, and `agent wait`s → registry: a terminal change takes its `seq`
//! and reaches the waiters under the waits lock, so they get changes in `seq` order.
//!
//! List replies join the event order without the registry lock held while they are built ([`Hub::reply_list`],
//! `core::list_order`); a list's watch is locked under the registry lock and locks nothing itself.
//!
//! With idle exit enabled, every change of the load (a client added or removed, a role accepted, the terminal
//! counts) re-evaluates the idle deadline under the lock and re-arms the timer thread when it moved.
//!
//! Each entry also keeps its connection's `app.view` and settings, so removing the entry (EOF) clears it; which app gets an
//! app-only event is in `apps`.
//!
//! The hub is also the terminals' [`Host`]: their events, their live count and their coalescing deadlines.

mod apps;
mod asks;
mod pulse;

pub(crate) use apps::Focused;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Instant;

use serde::Serialize;
use zookeepr_proto::handshake::Role;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::{AppView, EventBody, Response};

use super::agent_verbs;
use super::clock::DaemonClock;
use super::conn::{ClientQueue, encode};
use crate::agent::wait::Change;
use crate::core::app::{self, AppConn, Place};
use crate::core::dispatch::{Admission, Outbound};
use crate::core::idle::{IdleTimer, Load, counted};
use crate::core::info::{DaemonInfo, Live, Waiting};
use crate::core::keeper::Flags;
use crate::core::list_order::{List, Watch};
use crate::core::restart::Gate;
use crate::core::settings::Prefs;
use crate::core::timer::Cmd;
use crate::term::Host;
use pulse::Pulse;

/// The timer thread's deadlines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Deadline {
    Idle,
    /// A terminal's coalesced reports are due (its registry key).
    Flush(u64),
    /// The WSL keeper's schedule is due, or a keeper connected or went away (`ipc::keeper`).
    Keeper,
    /// The git refresh triggers are due (`ipc::server::git`).
    Git,
    /// The auto-resume schedule is due (`ipc::resumer`).
    Resume,
    /// An `agent wait` timeout is due (`ipc::agent_verbs`).
    Wait,
    /// The core outlived a lost PTY holder (`ipc::server::holding`).
    Loss,
    /// The debounced `usage.json` save is due (`usage::shell`).
    Usage,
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
    /// The connection's last `app.view`.
    view: Option<AppView>,
    /// [`Registry::views`] at its last view that had the focus.
    focused: u64,
    /// What it pushed with `core.settings` and `display.set`.
    prefs: Prefs,
    /// The running app it belongs to (`Hello::app`).
    app: Option<String>,
    /// An app that answers what a terminal asks ([`ANSWERS`]).
    answers: bool,
    /// Where it runs, for an app.
    place: Place,
}

#[derive(Default)]
struct Registry {
    /// The `seq` of the last event published; a snapshot taken now has this `seq`.
    seq: u64,
    next_id: ClientId,
    clients: HashMap<ClientId, Entry>,
    /// Admission and the load: live terminals, pending records and queued resumes ([`Hub::set_waiting`],
    /// [`Hub::set_terminals`]) and the admitted launches and mutations under way ([`Work`]).
    gate: Gate,
    idle: Option<IdleState>,
    /// Whether a `keepalive` connection is accepted and whether a logout ends the daemon, readable without the lock
    /// (terminal records).
    flags: Flags,
    ends: Ends,
    /// Safe mode (M3.A9): set by a crash-loop start, cleared by `core.resume_all`.
    safe_mode: bool,
    /// [`Live::command_hidden`].
    command_hidden: bool,
    /// The sessions that are not there yet (`ipc::resumer`), for the `core` banner; `resuming` is `pending` too.
    waiting: Waiting,
    /// The lists being built ([`Hub::reply_list`]).
    lists: Vec<Weak<Watch>>,
    /// How many `app.view`s came.
    views: u64,
    asks: asks::Asks,
}

/// What a logout of the login over SSH ends ([`Live::logout_ends`]).
#[derive(Clone, Copy, Default)]
pub(crate) struct Ends {
    /// The daemon or a program it holds, in the login's session.
    pub(crate) session: bool,
    /// The daemon's unit, once no login keeps the user's manager: while a `keepalive` says that an app came over SSH.
    pub(crate) unit: bool,
}

impl Registry {
    fn has_role(&self, role: Role) -> bool {
        self.clients.values().any(|e| e.role == Some(role))
    }

    /// Queues `body` under the next `seq` for every subscribed client; returns its `seq`.
    fn broadcast(&mut self, body: &EventBody) -> u64 {
        self.seq += 1;
        let seq = self.seq;
        for watch in self.lists.iter().filter_map(Weak::upgrade) {
            watch.saw(body);
        }
        let Some(frame) = encode(&EventRef { seq, body }) else {
            return seq;
        };
        for entry in self.clients.values_mut().filter(|e| e.subscribed) {
            entry.subscribed = entry.queue.push(Arc::clone(&frame));
        }
        seq
    }

    fn live(&self) -> Live {
        Live {
            app_attached: self.has_role(Role::App),
            keeper_connected: self.has_role(Role::Keepalive),
            safe_mode: self.safe_mode,
            command_hidden: self.command_hidden,
            logout_ends: self.logout_ends(),
            ..self.gate.live()
        }
    }

    fn logout_ends(&self) -> bool {
        self.ends.session || (self.ends.unit && self.has_role(Role::Keepalive))
    }

    fn load(&self) -> Load {
        let clients = self.clients.values().filter(|e| counted(e.role)).count();
        let live = self.gate.live();
        Load {
            live_terminals: live.live_terminals,
            pending: live.pending,
            clients: u32::try_from(clients).unwrap_or(u32::MAX),
        }
    }

    /// After a role change: mirrors whether a keeper is connected into [`Registry::flags`] and, when that moved,
    /// wakes the keeper shell on the timer thread.
    fn keeper_moved(&mut self) {
        let connected = self.has_role(Role::Keepalive);
        self.flags.logout_ends.store(self.logout_ends(), Ordering::Release);
        if self.flags.keeper.swap(connected, Ordering::AcqRel) == connected {
            return;
        }
        if let Some(idle) = &self.idle {
            // A send fails only while the server shuts down.
            let _ = idle
                .hook
                .timer
                .send(Cmd::Arm(Deadline::Keeper, idle.hook.clock.mono_ms()));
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

/// One `agent wait` in progress (`ipc::agent_verbs`): the client that asked, the terminals it watches, when it gives
/// up (ms on the daemon clock), and what was published about those terminals since it was registered.
pub(crate) struct Waiter {
    client: ClientId,
    ids: Vec<TerminalId>,
    deadline: u64,
    /// When it looks again with nothing having changed ([`Hub::wait_at`]); 0: not before its deadline.
    again: AtomicU64,
    inbox: Mutex<Inbox>,
}

/// What reached a waiter: each change with the index of its terminal in `ids`, in publish order, and whether its
/// client left.
#[derive(Default)]
struct Inbox {
    changes: Vec<(usize, Change)>,
    cancelled: bool,
}

impl Waiter {
    pub(crate) fn new(client: ClientId, ids: Vec<TerminalId>, deadline: u64) -> Waiter {
        Waiter {
            client,
            ids,
            deadline,
            again: AtomicU64::new(0),
            inbox: Mutex::default(),
        }
    }

    pub(crate) fn ids(&self) -> &[TerminalId] {
        &self.ids
    }

    pub(crate) fn deadline(&self) -> u64 {
        self.deadline
    }

    /// The changes that reached it since the last call, and whether its client left.
    pub(crate) fn take(&self) -> (Vec<(usize, Change)>, bool) {
        let mut inbox = self.inbox.lock().unwrap_or_else(PoisonError::into_inner);
        (std::mem::take(&mut inbox.changes), inbox.cancelled)
    }

    fn deliver(&self, at: usize, change: Change) {
        let mut inbox = self.inbox.lock().unwrap_or_else(PoisonError::into_inner);
        inbox.changes.push((at, change));
    }
}

/// Hands the terminal change `body` to every waiter of `waits` watching its terminal; it is decoded only for those.
fn deliver(waits: &[Arc<Waiter>], body: &EventBody) {
    let Some(terminal) = waits.first().and_then(|_| agent_verbs::terminal_of(body)) else {
        return;
    };
    let mut change = None;
    for waiter in waits {
        for (at, _) in waiter.ids.iter().enumerate().filter(|(_, id)| id.as_str() == terminal) {
            let Some(change) = change.get_or_insert_with(|| agent_verbs::change_of(body)) else {
                return;
            };
            waiter.deliver(at, change.clone());
        }
    }
}

#[derive(Default)]
pub(crate) struct Hub {
    reg: Mutex<Registry>,
    changed: Condvar,
    /// Moves on every terminal change (`agent wait`).
    pub(crate) pulse: Pulse,
    /// The `agent wait`s in progress; the timer holds the earliest timeout. Lock order: waits → registry.
    waits: Mutex<Vec<Arc<Waiter>>>,
}

impl Hub {
    /// A hub whose idle deadline drives `hook`, starting with the given terminal counts at the clock's now.
    pub(crate) fn with_idle(hook: IdleHook, live_terminals: u32, pending: u32) -> Self {
        let mut reg = Registry {
            gate: Gate::new(live_terminals, pending),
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
            pulse: Pulse::default(),
            waits: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.reg.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Updates the terminal counts (live terminals; pending/backoff records and queued resumes). Admitted launches
    /// and mutations count beside them ([`Work`]).
    pub(crate) fn set_terminals(&self, live_terminals: u32, pending: u32) {
        let mut reg = self.lock();
        reg.gate.set_live(live_terminals);
        reg.gate.set_pending(pending);
        reg.retime();
    }

    /// Updates the live-terminal count only, read from `running` under the registry lock: a count read before the
    /// lock could be overtaken by a later change's update and then overwrite it (a start's count landing after the
    /// exit that followed it would keep a daemon with no terminal from ever going idle).
    pub(crate) fn set_live(&self, running: &AtomicU32) {
        let mut reg = self.lock();
        reg.gate.set_live(running.load(Ordering::Acquire));
        reg.retime();
    }

    /// Whether the idle deadline has passed (checked again when the timer fires: a client may have connected); if
    /// so, admission closes in the same lock, so no request is admitted into the idle exit.
    pub(crate) fn close_if_idle(&self) -> bool {
        let mut reg = self.lock();
        let expired = reg
            .idle
            .as_ref()
            .is_some_and(|idle| idle.timer.expired(idle.hook.clock.mono_ms()));
        if expired {
            reg.gate.close();
        }
        expired
    }

    /// The core has a reason to stay beyond the load that is counted here: idle from now on, once it is due.
    pub(crate) fn stay_idle(&self) {
        let mut reg = self.lock();
        let load = reg.load();
        if let Some(idle) = &mut reg.idle {
            let now = idle.hook.clock.mono_ms();
            if idle.timer.expired(now) {
                idle.timer = IdleTimer::new(load, now);
            }
        }
        reg.retime();
    }

    /// Closes admission: from now on every request is answered `busy` and no connection is accepted.
    pub(crate) fn close_admission(&self) {
        self.lock().gate.close();
    }

    /// Whether admission is closed: the daemon is stopping.
    pub(crate) fn draining(&self) -> bool {
        self.lock().gate.closed()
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
                view: None,
                focused: 0,
                prefs: Prefs::default(),
                app: None,
                answers: false,
                place: Place::default(),
            },
        );
        reg.retime();
        id
    }

    /// Client `id` left: its entry goes, and so do its `agent wait`s (nothing would read their answers). Returns whether
    /// what a logout ends moved: it was the `keepalive` of a login over SSH.
    pub(crate) fn remove(&self, id: ClientId) -> bool {
        let mut reg = self.lock();
        let ended = reg.logout_ends();
        reg.clients.remove(&id);
        reg.asks.left(id);
        reg.retime();
        reg.keeper_moved();
        let moved = reg.logout_ends() != ended;
        drop(reg);
        self.changed.notify_all();
        let mut cancelled = false;
        for waiter in self.waits().iter().filter(|waiter| waiter.client == id) {
            waiter.inbox.lock().unwrap_or_else(PoisonError::into_inner).cancelled = true;
            cancelled = true;
        }
        if cancelled {
            self.pulse.bump();
        }
        moved
    }

    /// Runs `decide` against the current live state, whether admission is closed and the app connection under the
    /// registry lock, records the role it returns, so two `keepalive` hellos can never both be welcomed, and applies
    /// its [`Admission`] in the same lock (D11): an accepted stop closes admission, and a launch or mutation is
    /// pending work until the returned [`Work`] is dropped. So `restart_if_idle` sees every admitted launch, and
    /// nothing is admitted once it said yes. `None`, and `decide` not run, once [`Hub::claim`] took the client out.
    pub(crate) fn decide<A>(
        self: &Arc<Self>,
        id: ClientId,
        decide: impl FnOnce(Live, bool, Option<AppConn<'_>>) -> (A, Option<Role>, Admission),
    ) -> Option<(A, Option<Work>)> {
        let mut reg = self.lock();
        if !reg.clients.contains_key(&id) {
            return None;
        }
        let (action, role, admission) = decide(reg.live(), reg.gate.closed(), reg.app());
        if let Some(entry) = reg.clients.get_mut(&id)
            && entry.role != role
        {
            entry.role = role;
            reg.retime();
            reg.keeper_moved();
        }
        let work = reg.gate.admit(admission).then(|| {
            reg.retime();
            Work(Arc::clone(self))
        });
        Some((action, work))
    }

    /// Client `id` belongs to the running app `app`: that app's older connections leave the registry here and are
    /// returned to be closed. `None` when a newer one is there: `id` is the one to close ([`app::older`]).
    pub(crate) fn claim(&self, id: ClientId, app: &str) -> Option<Vec<(ClientId, Arc<ClientQueue>)>> {
        let mut reg = self.lock();
        let same = reg.clients.iter().filter(|(_, e)| e.app.as_deref() == Some(app));
        let older = app::older(id, same.map(|(&id, _)| id))?;
        reg.clients.get_mut(&id)?.app = Some(app.to_owned());
        older.iter().for_each(|&old| reg.asks.left(old));
        let closed = older
            .into_iter()
            .filter_map(|old| reg.clients.remove(&old).map(|entry| (old, entry.queue)))
            .collect();
        reg.retime();
        Some(closed)
    }

    /// The live state now.
    pub(crate) fn live(&self) -> Live {
        self.lock().live()
    }

    /// What the persistence of a record follows, kept current under the registry lock.
    pub(crate) fn flags(&self) -> Flags {
        self.lock().flags.clone()
    }

    /// Changes what a logout ends; returns whether what the daemon reports moved.
    pub(crate) fn set_ends(&self, change: impl FnOnce(&mut Ends)) -> bool {
        let mut reg = self.lock();
        let before = reg.logout_ends();
        change(&mut reg.ends);
        let ends = reg.logout_ends();
        reg.flags.logout_ends.store(ends, Ordering::Release);
        ends != before
    }

    /// Arms the keeper shell's next deadline on the timer thread, or cancels it.
    pub(crate) fn arm_keeper(&self, at_ms: Option<u64>) {
        let reg = self.lock();
        let Some(idle) = &reg.idle else { return };
        let cmd = at_ms.map_or(Cmd::Cancel(Deadline::Keeper), |at| Cmd::Arm(Deadline::Keeper, at));
        // A send fails only while the server shuts down.
        let _ = idle.hook.timer.send(cmd);
    }

    /// Queues the snapshot reply built for the current `seq` and live state and registers the client for events,
    /// atomically: every event it receives afterwards has a greater `seq`. A client may subscribe again (a fresh
    /// snapshot).
    pub(crate) fn subscribe(&self, id: ClientId, reply: impl FnOnce(u64, Live, &Waiting) -> Option<Arc<[u8]>>) {
        let mut reg = self.lock();
        if !reg.clients.contains_key(&id) {
            return;
        }
        let frame = reply(reg.seq, reg.live(), &reg.waiting);
        if let (Some(frame), Some(entry)) = (frame, reg.clients.get_mut(&id)) {
            entry.subscribed = entry.queue.push(frame);
        }
    }

    /// Queues the reply `build` returns, a `list`, for client `id` in the order of the events: what the client has
    /// after applying both in the order it gets them is never older than an event it got before the reply. `build`
    /// runs without the registry lock and runs again while events touch the list, bounded (`core::list_order`).
    /// `false` when the client is gone or the reply cannot be encoded.
    pub(crate) fn reply_list(&self, id: ClientId, list: List, mut build: impl FnMut() -> Response) -> bool {
        self.reply_ordered(id, list, || build().into(), |_| {})
    }

    /// [`Hub::reply_list`] for an [`Answer`]: what goes with its reply is queued with it, under the same lock.
    /// `announced` gets the announcement of the answer that goes out (not of one built again), under that lock and
    /// before anyone can see it.
    pub(crate) fn reply_ordered(
        &self,
        id: ClientId,
        list: List,
        mut build: impl FnMut() -> Answer,
        announced: impl FnOnce(&EventBody),
    ) -> bool {
        let watch = Arc::new(Watch::new(list));
        {
            let mut reg = self.lock();
            reg.lists.retain(|other| other.strong_count() > 0);
            reg.lists.push(Arc::downgrade(&watch));
        }
        let mut built = 0;
        loop {
            built += 1;
            let Answer {
                response,
                announce,
                gone,
            } = build();
            let frame = encode(&Outbound::Response(response));
            let mut reg = self.lock();
            let Some(entry) = reg.clients.get(&id) else {
                // The requester left; what everyone is told is told all the same.
                if let Some(body) = &announce {
                    announced(body);
                    reg.broadcast(body);
                }
                return false;
            };
            let subscribed = entry.subscribed;
            let Some(replay) = watch.settle(built, subscribed) else {
                continue;
            };
            if let Some(body) = &announce {
                announced(body);
            }
            let queued = frame.is_some_and(|frame| entry.queue.push(frame));
            if let Some(body) = &announce {
                reg.broadcast(body);
            }
            if queued && subscribed {
                // The `remove` first: a record of that id made again since is in `replay`, after it.
                for body in gone.iter().chain(&replay) {
                    reg.send_event(&[id], body);
                }
            }
            return queued;
        }
    }

    /// Sets the sessions that are not there yet; the terminals waiting to be resumed are the pending work idle exit and `restart_if_idle` see
    /// (from the resume plan on; before it, the lost records the daemon started with). Returns whether they changed.
    pub(crate) fn set_waiting(&self, mut waiting: Waiting) -> bool {
        let mut reg = self.lock();
        waiting.clones.clone_from(&reg.waiting.clones);
        let pending = u32::try_from(waiting.resuming.len()).unwrap_or(u32::MAX);
        if reg.gate.set_pending(pending) {
            reg.retime();
        }
        if reg.waiting == waiting {
            return false;
        }
        reg.waiting = waiting;
        true
    }

    /// Publishes `info`'s `core` banner with the live state and the terminals waiting to be resumed of the moment
    /// it is queued; returns its `seq`.
    pub(crate) fn publish_core(&self, info: &DaemonInfo) -> u64 {
        let mut reg = self.lock();
        let event = EventBody::Core(info.core_event(reg.live(), &reg.waiting));
        reg.broadcast(&event)
    }

    /// Whether the daemon is in safe mode.
    pub(crate) fn safe_mode(&self) -> bool {
        self.lock().safe_mode
    }

    /// Enters or leaves safe mode; every later `welcome`, `core.status` and `core` banner says so.
    pub(crate) fn set_safe_mode(&self, on: bool) {
        self.lock().safe_mode = on;
    }

    /// Every later `welcome`, `core.status` and `core` banner says it.
    pub(crate) fn set_command_hidden(&self) {
        self.lock().command_hidden = true;
    }

    /// Arms the resume schedule's next deadline (ms on the daemon clock) on the timer thread, or cancels it.
    pub(crate) fn arm_resume(&self, at_ms: Option<u64>) {
        let reg = self.lock();
        let Some(idle) = &reg.idle else { return };
        let cmd = at_ms.map_or(Cmd::Cancel(Deadline::Resume), |at| Cmd::Arm(Deadline::Resume, at));
        // A send fails only while the server shuts down.
        let _ = idle.hook.timer.send(cmd);
    }

    /// Arms the git triggers' next deadline (ms on the daemon clock) on the timer thread, or cancels it.
    pub(crate) fn arm_git(&self, at_ms: Option<u64>) {
        let reg = self.lock();
        let Some(idle) = &reg.idle else { return };
        let cmd = at_ms.map_or(Cmd::Cancel(Deadline::Git), |at| Cmd::Arm(Deadline::Git, at));
        // A send fails only while the server shuts down.
        let _ = idle.hook.timer.send(cmd);
    }

    /// Arms the `usage.json` save deadline (ms on the daemon clock) on the timer thread, or cancels it.
    pub(crate) fn arm_usage(&self, at_ms: Option<u64>) {
        let reg = self.lock();
        let Some(idle) = &reg.idle else { return };
        let cmd = at_ms.map_or(Cmd::Cancel(Deadline::Usage), |at| Cmd::Arm(Deadline::Usage, at));
        // A send fails only while the server shuts down.
        let _ = idle.hook.timer.send(cmd);
    }

    /// Publishes the event `build` returns, if any, built under the registry lock as a subscription's snapshot is:
    /// what concurrent publishers read inside `build` reaches every subscriber in the order they read it, and never
    /// older than a snapshot sent before it. Not for terminal changes ([`Hub::publish`] tells their waiters).
    pub(crate) fn publish_built(&self, build: impl FnOnce() -> Option<EventBody>) {
        let mut reg = self.lock();
        if let Some(body) = build() {
            reg.broadcast(&body);
        }
    }

    /// Publishes one event to every subscriber under the next `seq`, encoded once. A subscriber whose queue
    /// overflows is shut down and unsubscribed; the others are unaffected. A terminal change also reaches the
    /// `agent wait`ers watching that terminal. Returns the event's `seq`.
    ///
    /// The terminals publish a terminal's changes under its info lock, so its waiters get them in the order they
    /// happened.
    pub(crate) fn publish(&self, body: &EventBody) -> u64 {
        self.publish_then(body, || ())
    }

    /// [`Hub::publish`], running `sequenced` once a terminal change has its `seq` and before any waiter has it (a
    /// test seam). The waits are locked before the `seq` is taken (waits → registry) and held until the waiters
    /// have the change, so terminal changes reach every waiter in `seq` order, also from concurrent terminals.
    fn publish_then(&self, body: &EventBody, sequenced: impl FnOnce()) -> u64 {
        if !matches!(
            body,
            EventBody::Status { .. } | EventBody::Upsert { .. } | EventBody::Remove { .. }
        ) {
            return self.lock().broadcast(body);
        }
        let waits = self.waits();
        let seq = self.lock().broadcast(body);
        sequenced();
        deliver(&waits, body);
        drop(waits);
        self.pulse.bump();
        seq
    }

    fn waits(&self) -> MutexGuard<'_, Vec<Arc<Waiter>>> {
        self.waits.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Arms the timer for the earliest timeout after `after_ms` among `waits`, whose lock the caller holds through
    /// the send: concurrent callers arm in the order they changed the waits, so a stale choice never replaces a
    /// newer one (none: cancels it).
    fn arm_wait(&self, waits: &[Arc<Waiter>], after_ms: u64) {
        let at_ms = waits
            .iter()
            .flat_map(|waiter| [waiter.deadline, waiter.again.load(Ordering::Relaxed)])
            .filter(|&at| at > after_ms)
            .min();
        let reg = self.lock();
        let Some(idle) = &reg.idle else { return };
        let cmd = at_ms.map_or(Cmd::Cancel(Deadline::Wait), |at| Cmd::Arm(Deadline::Wait, at));
        // A send fails only while the server shuts down.
        let _ = idle.hook.timer.send(cmd);
    }

    /// Registers `waiter`, which receives every change to its terminals from now on, and arms its timeout. `None`
    /// when its client already left: nothing would read the answer.
    pub(crate) fn wait_begin(&self, waiter: Waiter) -> Option<Arc<Waiter>> {
        let mut waits = self.waits();
        // Checked under the waits lock: a client that leaves after this finds the waiter and cancels it.
        if !self.lock().clients.contains_key(&waiter.client) {
            return None;
        }
        let waiter = Arc::new(waiter);
        waits.push(Arc::clone(&waiter));
        self.arm_wait(&waits, 0);
        Some(waiter)
    }

    /// `waiter`'s `agent wait` is over.
    pub(crate) fn wait_end(&self, waiter: &Arc<Waiter>) {
        let mut waits = self.waits();
        waits.retain(|other| !Arc::ptr_eq(other, waiter));
        self.arm_wait(&waits, 0);
    }

    /// Wakes `waiter` at `at_ms` on the daemon clock, if that is before its deadline.
    pub(crate) fn wait_at(&self, waiter: &Waiter, at_ms: u64) {
        let waits = self.waits();
        if waiter.again.swap(at_ms, Ordering::Relaxed) != at_ms {
            self.arm_wait(&waits, 0);
        }
    }

    /// The timer reached an `agent wait` timeout: wakes the waiters and keeps the timer on the next one.
    pub(crate) fn wait_due(&self, now_ms: u64) {
        self.pulse.bump();
        let waits = self.waits();
        self.arm_wait(&waits, now_ms);
    }

    /// Arms `deadline` on the timer thread at `at`. Without a timer thread (a server without idle exit) nothing
    /// fires.
    pub(crate) fn arm(&self, deadline: Deadline, at: Instant) {
        let reg = self.lock();
        let Some(idle) = &reg.idle else { return };
        let wait = at.saturating_duration_since(Instant::now());
        let at_ms = idle
            .hook
            .clock
            .mono_ms()
            .saturating_add(u64::try_from(wait.as_millis()).unwrap_or(u64::MAX));
        // A send fails only while the server shuts down.
        let _ = idle.hook.timer.send(Cmd::Arm(deadline, at_ms));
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

impl Host for Hub {
    fn publish(&self, body: &EventBody) {
        Hub::publish(self, body);
    }

    fn to_apps(&self, body: &EventBody) -> bool {
        self.to_apps_but(None, body)
    }

    fn to_current_app(&self, body: &EventBody) {
        self.to_app(body);
    }

    fn set_live(&self, running: &AtomicU32) {
        Hub::set_live(self, running);
    }

    fn flush_at(&self, key: u64, at: Instant) {
        self.arm(Deadline::Flush(key), at);
    }

    fn wake(&self) {
        self.pulse.bump();
    }

    fn wall_ms(&self) -> u64 {
        let clock = self.lock().idle.as_ref().map(|idle| Arc::clone(&idle.hook.clock));
        clock.map_or_else(super::clock::real_wall_ms, |clock| clock.wall_ms())
    }

    fn watched(&self, terminal: &zookeepr_proto::ids::TerminalId) -> bool {
        self.any_view(|view| crate::status::watched(view, terminal))
    }

    fn taken_from(&self, conn: u64, terminal: &zookeepr_proto::ids::TerminalId) {
        self.unshow(conn, terminal);
    }

    fn on_screen(&self, terminal: &zookeepr_proto::ids::TerminalId) -> bool {
        self.any_view(|view| crate::status::on_screen(view) == Some(terminal))
    }
}

/// What [`Hub::reply_ordered`] queues.
pub(crate) struct Answer {
    pub(crate) response: Response,
    /// Broadcast right behind the reply: the `op.done` that repeats it.
    pub(crate) announce: Option<EventBody>,
    /// The record the reply carries is gone: the `remove` that says so follows it.
    pub(crate) gone: Option<EventBody>,
}

impl From<Response> for Answer {
    fn from(response: Response) -> Answer {
        Answer {
            response,
            announce: None,
            gone: None,
        }
    }
}

/// An admitted launch or mutation ([`Hub::decide`]): pending work until it is dropped.
pub(crate) struct Work(Arc<Hub>);

impl Drop for Work {
    fn drop(&mut self) {
        let mut reg = self.0.lock();
        reg.gate.done();
        reg.retime();
    }
}

#[cfg(test)]
#[path = "hub_tests.rs"]
mod tests;
