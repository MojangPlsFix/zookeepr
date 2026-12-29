//! The core's side of the PTY holders: one [`Link`] per holder it controls, the [`Remote`] that stands in for a
//! `Pty` in a session whose program a holder runs (`remote`), the [`Held`] terminals a starting core adopts, and the planned
//! restart's handover.
//!
//! Each link has one reader thread. It hands every terminal's output and end to that terminal's channel, which the
//! terminal's own delivery thread drains into its session (as a PTY's reader thread did), so a terminal whose VT
//! work or sink is slow never stalls another's parse beyond its channel's bound. Writes to the holder go through
//! one mutex-guarded stream per link; the session's input queue keeps its own writer thread.
//!
//! A holder that dies takes its programs with it: unless the core is leaving, their records are marked lost (those
//! a starting core has not adopted yet too: their adoption then fails), then their sessions end, then the
//! auto-resume engine plans them (D41), unless the computer or the login ends. One that drained and exits after its
//! last terminal is no loss ([`rules::drained`]). A holder of another wire version cannot be taken over: it names what it
//! runs ([`Found::old`]), and drains.

use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use zookeepr_proto::layout::Layout;

use super::super::platform::{self, Stream};
use crate::core::ending::Unit;
use crate::core::holder::{self as rules, Handover, Replay, Step, Use};
use crate::core::holder_proto::{self as proto, ExitMsg, Frame, Goodbye, Previous, Screen};
use crate::ipc::clock::real_wall_ms;
use crate::pty::{Exit, Size};

mod remote;

pub use remote::Remote;

/// The output of one terminal its holder sends before the terminal's delivery thread gives credit: the link's reader never
/// waits for one terminal while others have output.
const WINDOW: u32 = 256 << 10;
/// Chunks queued for one terminal's delivery thread before its holder's reader waits, which only a holder without credit
/// brings about: past the window ([`proto::cost`]) come at most the turn that filled it, a handover's rest and the end.
const CHANNEL: usize = (WINDOW as usize >> 10) + 8;
/// How long a new holder may take to listen.
const START_WAIT: Duration = Duration::from_secs(10);
/// How long each handover step may take per holder.
const STEP_WAIT: Duration = Duration::from_secs(5);
/// How long the delivery threads may take to parse what came before `bye`.
const BARRIER_WAIT: Duration = Duration::from_secs(5);
/// How long a stopping core waits for each holder's `bye`.
const STOP_WAIT: Duration = Duration::from_secs(3);
/// How often, and how far apart, a holder whose connection broke off is asked whether it still listens (one second):
/// one that is dying drops its connections before its listener.
const PROBES: usize = 20;
const PROBE_EVERY: Duration = Duration::from_millis(50);
/// Stack size of the reader, delivery and writer threads (PLAN §Threading model).
const THREAD_STACK: usize = 128 * 1024;

/// What the daemon does when a holder dies under it.
pub trait Events: Send + Sync {
    /// A holder ended with its terminals: called before their sessions hear of the end, so their records say `lost`
    /// rather than `exited`. Returns whether they are to come back now ([`Events::resume`]): not when the computer or
    /// the login ends too.
    fn lost(&self, lost: &Lost) -> bool;
    /// Their sessions ended: the auto-resume engine plans them.
    fn resume(&self);
}

/// A holder that ended under a core that goes on.
pub struct Lost {
    /// The names of the terminals it ran.
    pub names: Vec<String>,
    /// How its connection ended.
    pub ended: String,
    /// When: as its line in the log has it.
    pub at_ms: u64,
    /// The login it ran in.
    pub unit: Option<Unit>,
}

/// What a terminal's delivery thread gets.
enum Msg {
    Output(Vec<u8>),
    /// The program ended. `Some` when lost with its holder (nothing to release): dropped once the session heard it.
    Exited(Exit, Option<Sender<()>>),
    /// Everything before this was delivered.
    Barrier(Sender<()>),
}

struct Slot {
    name: String,
    tx: SyncSender<Msg>,
    /// A starting core has not adopted it yet.
    unclaimed: bool,
    /// How its program ended, once the holder said so (shared with its [`Held`]): a holder that dies after that
    /// did not lose it.
    end: Arc<OnceLock<Exit>>,
}

/// The core's connection to one holder.
pub struct Link {
    key: String,
    build: String,
    pid: u32,
    /// The login it runs in.
    unit: Option<Unit>,
    current: AtomicBool,
    /// It knows `clear` ([`proto::Welcome::clears`]).
    clears: bool,
    writer: Mutex<Stream>,
    reader: Stream,
    slots: Mutex<HashMap<u32, Slot>>,
    next: AtomicU32,
    waiting: Mutex<HashMap<u32, Sender<Result<u32, String>>>>,
    /// Each held terminal's writer waits here for the holder's `written`.
    acks: Mutex<HashMap<u32, Sender<()>>>,
    handover: Mutex<Handover>,
    changed: Condvar,
    dead: AtomicBool,
    /// The core is leaving (a handover or a stop): exits are not released, terminals never killed by a drop.
    leaving: Arc<AtomicBool>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Link {
    fn clears(&self) -> bool {
        self.clears
    }

    fn send(&self, bytes: &[u8]) -> io::Result<()> {
        if self.dead.load(Ordering::Acquire) {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        lock(&self.writer).write_all(bytes)
    }

    /// [`Link::send`] to a holder that may have stopped reading: past `wait` the connection is cut, which ends the write.
    /// The handover then fails, and the holder keeps its programs.
    fn send_within(&self, bytes: &[u8], wait: Duration) -> io::Result<()> {
        thread::scope(|scope| {
            let (sending, sent) = mpsc::channel::<()>();
            thread::Builder::new()
                .stack_size(THREAD_STACK)
                .spawn_scoped(scope, move || {
                    if sent.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
                        tracing::warn!(holder = %self.key, "the holder reads nothing; cutting its connection");
                        let _ = platform::sys_shutdown(&self.reader);
                    }
                })?;
            let done = self.send(bytes);
            drop(sending);
            done
        })
    }

    fn leaving(&self) -> bool {
        self.leaving.load(Ordering::Acquire)
    }

    /// Kills and forgets terminal `id` (nobody can address it).
    fn discard(&self, id: u32) {
        lock(&self.slots).remove(&id);
        let _ = self.send(&proto::frame(proto::KILL, id, &[]));
        let _ = self.send(&proto::frame(proto::RELEASE, id, &[]));
    }

    fn step(&self, step: Step) {
        let mut state = lock(&self.handover);
        *state = state.on(step);
        self.changed.notify_all();
    }

    /// Waits while the handover is at `at`, at most `wait`; a timeout fails it.
    fn wait_past(&self, at: Handover, wait: Duration) -> Handover {
        let deadline = Instant::now() + wait;
        let mut state = lock(&self.handover);
        while *state == at {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                *state = state.on(Step::Lost);
                break;
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        *state
    }
}

/// Every holder this core controls.
pub struct Holders {
    layout: Layout,
    build: String,
    links: Mutex<Vec<Arc<Link>>>,
    /// Serialises the start of a new holder.
    starting: Mutex<()>,
    events: Arc<OnceLock<Arc<dyn Events>>>,
    leaving: Arc<AtomicBool>,
    /// How long each handover step may take per holder.
    step_wait: Duration,
}

/// What a starting core found in the running holders.
#[derive(Default)]
pub struct Found {
    /// The terminals of the holders it took over.
    pub held: Vec<Held>,
    /// The names of the terminals that holders of another wire version run: those drain, unseen and never resumed.
    pub old: Vec<String>,
}

/// What a `hello` reached.
enum Reached {
    Taken(Vec<Held>),
    /// A holder of another wire version.
    Old(proto::Mismatch),
}

/// A terminal a holder runs, found by a starting core: adopt it or [`Held::discard`] it.
pub struct Held {
    link: Arc<Link>,
    pub id: u32,
    pub name: String,
    pub pid: u32,
    pub size: Size,
    end: Arc<OnceLock<Exit>>,
    pub tail: Vec<u8>,
    pub raw_offset: u64,
    pub saved_offset: u64,
    pub screen: Option<Screen>,
    pub previous: Previous,
    rx: Receiver<Msg>,
}

impl Held {
    /// How its screen is rebuilt ([`rules::replay`]).
    pub fn replay(&self, safe_mode: bool) -> Replay {
        rules::replay(
            self.previous,
            self.screen.is_some(),
            self.raw_offset,
            self.saved_offset,
            self.tail.len(),
            safe_mode,
        )
    }

    /// How its program ended, as far as the holder has said: empty while it runs, filled by an end reported later.
    /// An end that only a holder's death implies is never put there.
    pub fn end(&self) -> Arc<OnceLock<Exit>> {
        Arc::clone(&self.end)
    }

    /// Kills and forgets it.
    pub fn discard(self) {
        self.link.discard(self.id);
    }
}

fn exit_of(msg: ExitMsg) -> Exit {
    Exit {
        code: msg.code,
        signal: msg.signal,
    }
}

fn spawn_thread(name: String, run: impl FnOnce() + Send + 'static) -> io::Result<()> {
    #[cfg(test)]
    tests::thread_start(&name)?;
    thread::Builder::new()
        .name(name)
        .stack_size(THREAD_STACK)
        .spawn(run)
        .map(drop)
}

impl Holders {
    pub fn new(layout: Layout, build: String) -> Arc<Holders> {
        Arc::new(Holders {
            layout,
            build,
            links: Mutex::default(),
            starting: Mutex::default(),
            events: Arc::default(),
            leaving: Arc::default(),
            step_wait: STEP_WAIT,
        })
    }

    /// Connects the daemon's reaction to a holder's death; only the first call counts.
    pub fn set_events(&self, events: Arc<dyn Events>) {
        let _ = self.events.set(events);
    }

    /// At the start: takes over every holder still running and returns what they hold. A holder of another build
    /// (or a second one of this build) drains, as does one of another wire version, which only names its
    /// terminals; a record whose holder is gone is forgotten.
    ///
    /// Fails when a holder that lives cannot be taken over: its programs run on, and a start that went ahead would
    /// mark their records lost and run them a second time. So does a holder still running under `previous`, the run
    /// dir the last core used, when this one uses another (`XDG_RUNTIME_DIR` differs).
    pub fn connect_all(&self, previous: Option<&Path>) -> io::Result<Found> {
        if let Some(run) = previous.filter(|run| *run != self.layout.run) {
            let mut there = self.layout.clone();
            there.run = run.to_owned();
            if super::any_live(&there) {
                return Err(io::Error::other(format!(
                    "a PTY holder of the last core still runs terminals under {}, and this start uses {}; start \
                     zookeepr with the same XDG_RUNTIME_DIR, or delete {} to end them",
                    run.display(),
                    self.layout.run.display(),
                    run.join("h-*.json").display()
                )));
            }
        }
        let mut found = Found::default();
        for key in super::keys(&self.layout)? {
            match self.connect(&key) {
                Ok(Reached::Taken(held)) => found.held.extend(held),
                Ok(Reached::Old(old)) => {
                    tracing::warn!(
                        holder = %key,
                        version = old.version,
                        build = %old.build,
                        terminals = old.terminals.len(),
                        "a holder of another wire version drains; its terminals are not shown or resumed"
                    );
                    found.old.extend(old.terminals);
                }
                Err(err) if self.outlives(&key, &err) => {
                    return Err(io::Error::new(
                        err.kind(),
                        format!(
                            "cannot take over the PTY holder {key} ({err}); its terminals run on, so the core does \
                             not start rather than run their programs a second time. Try again; to end them, delete \
                             {}",
                            super::record_path(&self.layout, &key).display()
                        ),
                    ));
                }
                Err(err) => tracing::info!(holder = %key, %err, "holder gone; forgetting its record"),
            }
        }
        Ok(found)
    }

    /// Whether holder `key` still listens after its connection failed with `err`.
    fn outlives(&self, key: &str, err: &io::Error) -> bool {
        let live = || super::live(&self.layout, key);
        live()
            && (!rules::broke_off(err.kind())
                || (1..PROBES).all(|_| {
                    thread::sleep(PROBE_EVERY);
                    live()
                }))
    }

    fn connect(&self, key: &str) -> io::Result<Reached> {
        let record = super::read_record(&self.layout, key)?;
        let stream = platform::sys_connect(&super::socket_path(&self.layout, key))?;
        self.take_over(key, stream, &record.token)
    }

    fn take_over(&self, key: &str, mut stream: Stream, token: &str) -> io::Result<Reached> {
        let hello = proto::Hello {
            version: proto::VERSION,
            token: token.to_owned(),
            build: self.build.clone(),
            window: Some(WINDOW),
        };
        stream.write_all(&proto::json(proto::HELLO, 0, &hello))?;
        let mut reader = platform::sys_try_clone(&stream)?;
        let welcome: proto::Welcome = match proto::read(&mut reader)? {
            Some(frame) if frame.kind == proto::WELCOME => frame.parse()?,
            Some(frame) if frame.kind == proto::MISMATCH => return Ok(Reached::Old(frame.parse()?)),
            Some(_) => return Err(io::Error::new(io::ErrorKind::InvalidData, "the holder sent no welcome")),
            None => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the holder hung up")),
        };
        let mut tails = HashMap::new();
        let mut screens = HashMap::new();
        for held in &welcome.terminals {
            let frames = if held.screen { 2 } else { 1 };
            for _ in 0..frames {
                match proto::read(&mut reader)? {
                    Some(Frame {
                        kind: proto::TAIL,
                        id,
                        payload,
                    }) => tails.insert(id, payload),
                    Some(Frame {
                        kind: proto::SCREEN,
                        id,
                        payload,
                    }) => screens.insert(id, payload),
                    _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "the holder sent no tail")),
                };
            }
        }
        let mut links = lock(&self.links);
        // A holder that died is no longer anyone's: it goes, and a new one may become current.
        links.retain(|link| !link.dead.load(Ordering::Acquire));
        let have_current = links.iter().any(|link| link.current.load(Ordering::Acquire));
        let used = rules::holder_use(&welcome.build, &self.build, welcome.draining, have_current);
        let link = Arc::new(Link {
            key: key.to_owned(),
            build: welcome.build.clone(),
            pid: welcome.pid,
            unit: platform::sys_login_unit(welcome.pid),
            current: AtomicBool::new(used == Use::Current),
            clears: welcome.clears,
            writer: Mutex::new(stream),
            reader: platform::sys_try_clone(&reader)?,
            slots: Mutex::default(),
            next: AtomicU32::new(rules::first_id(welcome.next_id, welcome.terminals.iter().map(|t| t.id))),
            waiting: Mutex::default(),
            acks: Mutex::default(),
            handover: Mutex::new(Handover::Open),
            changed: Condvar::new(),
            dead: AtomicBool::new(false),
            leaving: Arc::clone(&self.leaving),
        });
        if used == Use::Drain {
            tracing::info!(holder = %key, build = %welcome.build, "holder drains: it takes no new terminals");
            link.send(&proto::frame(proto::DRAIN, 0, &[]))?;
        }
        let mut held = Vec::with_capacity(welcome.terminals.len());
        {
            let mut slots = lock(&link.slots);
            for t in welcome.terminals {
                let (tx, rx) = mpsc::sync_channel(CHANNEL);
                let end = Arc::new(OnceLock::new());
                if let Some(exit) = t.exit.map(exit_of) {
                    let _ = end.set(exit);
                    // Delivered after the adoption's replay.
                    let _ = tx.try_send(Msg::Exited(exit, None));
                }
                slots.insert(
                    t.id,
                    Slot {
                        name: t.name.clone(),
                        tx,
                        unclaimed: true,
                        end: Arc::clone(&end),
                    },
                );
                held.push(Held {
                    link: Arc::clone(&link),
                    id: t.id,
                    name: t.name,
                    pid: t.pid,
                    size: Size {
                        cols: t.cols,
                        rows: t.rows,
                        cell: t.cell,
                    },
                    end,
                    tail: tails.remove(&t.id).unwrap_or_default(),
                    raw_offset: t.raw_offset,
                    saved_offset: t.saved_offset,
                    screen: screens.remove(&t.id).and_then(|bytes| Screen::decode(&bytes)),
                    previous: welcome.previous,
                    rx,
                });
            }
        }
        tracing::info!(
            holder = %key,
            pid = welcome.pid,
            build = %welcome.build,
            previous = ?welcome.previous,
            terminals = held.len(),
            "took over a holder"
        );
        let events = Arc::clone(&self.events);
        let reading = Arc::clone(&link);
        spawn_thread(format!("zk-hold-{key}"), move || read(&reading, reader, &events))?;
        // Listed only once its reader runs: an unread link never answers a spawn.
        links.push(link);
        drop(links);
        Ok(Reached::Taken(held))
    }

    /// The start adopted what it could: every terminal left unclaimed is killed and released.
    pub fn finish_adoption(&self) {
        for link in lock(&self.links).iter() {
            let unclaimed: Vec<u32> = lock(&link.slots)
                .iter()
                .filter(|(_, slot)| slot.unclaimed)
                .map(|(id, _)| *id)
                .collect();
            for id in unclaimed {
                link.discard(id);
            }
        }
    }

    /// The holder new terminals start in: the current one, else a new holder of this build.
    fn current(&self) -> io::Result<Arc<Link>> {
        let _starting = lock(&self.starting);
        let found = lock(&self.links)
            .iter()
            .find(|link| link.current.load(Ordering::Acquire) && !link.dead.load(Ordering::Acquire))
            .cloned();
        if let Some(link) = found {
            return Ok(link);
        }
        let key = super::launch(&self.layout)?;
        let record = super::read_record(&self.layout, &key)?;
        let socket = super::socket_path(&self.layout, &key);
        let deadline = Instant::now() + START_WAIT;
        let stream = loop {
            match platform::sys_connect(&socket) {
                Ok(stream) => break stream,
                Err(err) if Instant::now() >= deadline => {
                    super::forget(&self.layout, &key);
                    return Err(io::Error::other(format!("the PTY holder did not start: {err}")));
                }
                Err(_) => thread::sleep(Duration::from_millis(10)),
            }
        };
        if let Reached::Old(old) = self.take_over(&key, stream, &record.token)? {
            return Err(io::Error::other(format!(
                "the new PTY holder speaks wire version {}, not {}",
                old.version,
                proto::VERSION
            )));
        }
        lock(&self.links)
            .iter()
            .find(|link| link.key == key)
            .cloned()
            .filter(|link| link.current.load(Ordering::Acquire))
            .ok_or_else(|| io::Error::other("the new PTY holder is not of this build"))
    }

    /// Planned restart: every holder seals its output (`goodbye` → `bye`), `flush` lets the sessions write their
    /// pending input, `screens` gives each terminal's exact screen, which the holder keeps for the next core
    /// (`done` → `stored`). Returns the terminals whose holder still runs them: their records stay running. A handover
    /// that fails costs screens (the next core has the tails), never programs: a holder whose connection broke off keeps
    /// its terminals as long as it lives.
    pub fn hand_over(&self, flush: &dyn Fn(), screens: &dyn Fn(&str) -> Option<Screen>) -> HashSet<String> {
        self.leave();
        let links: Vec<Arc<Link>> = lock(&self.links).clone();
        let goodbye = proto::json(proto::GOODBYE, 0, &Goodbye::Handover);
        for link in &links {
            link.step(Step::Goodbye);
            if link.send_within(&goodbye, self.step_wait).is_err() {
                link.step(Step::Lost);
            }
        }
        for link in &links {
            link.wait_past(Handover::Leaving, self.step_wait);
        }
        flush();
        for link in links.iter().filter(|link| *lock(&link.handover) == Handover::Bye) {
            let names: Vec<(u32, String)> = lock(&link.slots)
                .iter()
                .map(|(id, slot)| (*id, slot.name.clone()))
                .collect();
            let mut sent = true;
            for (id, name) in names {
                let Some(screen) = screens(&name).map(|screen| screen.encode()) else {
                    continue;
                };
                if screen.len() > proto::MAX_PAYLOAD {
                    // An older holder would drop the whole handover for it.
                    tracing::warn!(terminal = %name, bytes = screen.len(), "its screen is too large to hand over");
                    continue;
                }
                sent &= link
                    .send_within(&proto::frame(proto::SCREEN, id, &screen), self.step_wait)
                    .is_ok();
            }
            // Before `done` leaves: `stored` may be read before this thread runs again.
            link.step(Step::Sent);
            sent &= link
                .send_within(&proto::frame(proto::DONE, 0, &[]), self.step_wait)
                .is_ok();
            if !sent {
                link.step(Step::Lost);
            }
        }
        for link in &links {
            let state = link.wait_past(Handover::Sent, self.step_wait);
            tracing::info!(holder = %link.key, ?state, "handover");
        }
        links
            .iter()
            .filter(|link| {
                // A send that failed says so before the reader does.
                let sound = !link.dead.load(Ordering::Acquire) && *lock(&link.handover) != Handover::Failed;
                sound || {
                    let lives = self.outlives(&link.key, &io::ErrorKind::BrokenPipe.into());
                    tracing::warn!(holder = %link.key, lives, "the connection broke off in the handover");
                    lives
                }
            })
            .flat_map(|link| {
                lock(&link.slots)
                    .values()
                    .map(|slot| slot.name.clone())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// The core is leaving: from now on a dropped session does not end its program, which stays with its holder.
    pub fn leave(&self) {
        self.leaving.store(true, Ordering::Release);
    }

    /// The holders, and the processes that go with their systemd units: the holders themselves, their terminals and all
    /// that was ever started there. None where a holder has no unit of its own (started without systemd): its end takes
    /// nothing along but its terminals.
    pub fn units(&self) -> (Vec<u32>, Vec<u32>) {
        let links = lock(&self.links).iter().map(|link| link.pid).collect::<Vec<_>>();
        let prefix = self.layout.holder_unit_prefix();
        let units = links.iter().flat_map(|pid| platform::sys_unit_processes(*pid, &prefix));
        let units = units.collect();
        (links, units)
    }

    /// `core stop`: every holder ends its programs and exits.
    pub fn shutdown(&self) {
        self.leave();
        let links: Vec<Arc<Link>> = lock(&self.links).clone();
        for link in &links {
            link.step(Step::Goodbye);
            let _ = link.send_within(&proto::json(proto::GOODBYE, 0, &Goodbye::Shutdown), STOP_WAIT);
        }
        for link in &links {
            link.wait_past(Handover::Leaving, STOP_WAIT);
        }
    }
}

/// The reader thread of `link`: routes every frame until the holder is gone.
fn read(link: &Link, mut stream: Stream, events: &OnceLock<Arc<dyn Events>>) {
    let ended = loop {
        match proto::read(&mut stream) {
            Ok(Some(frame)) => on_frame(link, frame),
            Ok(None) => break "EOF".to_owned(),
            Err(err) => break err.to_string(),
        }
    };
    link.dead.store(true, Ordering::Release);
    let _ = platform::sys_shutdown(&link.reader);
    link.step(Step::Lost);
    lock(&link.acks).clear();
    for (_, waiting) in lock(&link.waiting).drain() {
        let _ = waiting.send(Err("the PTY holder is gone".to_owned()));
    }
    if link.leaving() {
        // The handover asks whether the holder still runs what it holds.
        return;
    }
    let slots: Vec<Slot> = lock(&link.slots).drain().map(|(_, slot)| slot).collect();
    if rules::drained(link.current.load(Ordering::Acquire), slots.len()) {
        tracing::info!(holder = %link.key, build = %link.build, %ended, "a drained holder ended after its last terminal");
        return;
    }
    // Whether it is an error, the daemon says ([`crate::core::ending`]).
    let at_ms = real_wall_ms();
    tracing::warn!(holder = %link.key, build = %link.build, %ended, terminals = slots.len(), "PTY holder lost");
    let events = events.get();
    // Unclaimed ones too, unless their end is queued already: a starting core that has not adopted them yet finds
    // their records lost, and an adoption that comes after this finds no slot ([`Remote::adopt`]); neither records
    // an ordinary end.
    let slots: Vec<Slot> = slots.into_iter().filter(|slot| slot.end.get().is_none()).collect();
    let loss = Lost {
        names: slots.iter().map(|slot| slot.name.clone()).collect(),
        ended,
        at_ms,
        unit: link.unit.clone(),
    };
    let events = events.filter(|events| events.lost(&loss));
    let lost = Exit {
        code: None,
        signal: None,
    };
    let (heard, ended) = mpsc::channel::<()>();
    for slot in slots {
        let _ = slot
            .tx
            .send(Msg::Exited(lost, (!slot.unclaimed).then(|| heard.clone())));
    }
    drop(heard);
    // Every session ends before the resume plans it: a session still live is not launched again (it would stay
    // pending). Each delivery thread drops its sender once its session heard the end.
    let _ = ended.recv_timeout(BARRIER_WAIT);
    if let Some(events) = events {
        events.resume();
    }
}

fn on_frame(link: &Link, frame: Frame) {
    match frame.kind {
        proto::OUTPUT => {
            let tx = lock(&link.slots).get(&frame.id).map(|slot| slot.tx.clone());
            if let Some(tx) = tx {
                let _ = tx.send(Msg::Output(frame.payload));
            }
        }
        proto::EXITED => {
            // An unclaimed one stays until its adoption (or discard) takes it, its end queued.
            let exit = frame.parse::<ExitMsg>().map(exit_of);
            let tx = {
                let mut slots = lock(&link.slots);
                if let (Some(slot), Ok(exit)) = (slots.get(&frame.id), &exit) {
                    let _ = slot.end.set(*exit);
                }
                match slots.get(&frame.id) {
                    Some(slot) if slot.unclaimed => Some(slot.tx.clone()),
                    Some(_) => slots.remove(&frame.id).map(|slot| slot.tx),
                    None => None,
                }
            };
            if let (Some(tx), Ok(exit)) = (tx, exit) {
                let _ = tx.send(Msg::Exited(exit, None));
            }
        }
        proto::SPAWNED | proto::SPAWN_FAILED => {
            let result = if frame.kind == proto::SPAWNED {
                frame
                    .parse::<proto::Spawned>()
                    .map(|s| s.pid)
                    .map_err(|err| err.to_string())
            } else {
                Err(frame
                    .parse::<proto::SpawnFailed>()
                    .map_or_else(|err| err.to_string(), |f| f.error))
            };
            if let Some(waiting) = lock(&link.waiting).remove(&frame.id) {
                let _ = waiting.send(result);
            }
        }
        proto::BYE => {
            // Every output frame before it reached the channels; wait until the sessions parsed it.
            let txs: Vec<SyncSender<Msg>> = lock(&link.slots).values().map(|slot| slot.tx.clone()).collect();
            let deadline = Instant::now() + BARRIER_WAIT;
            for tx in txs {
                let (ack, acked) = mpsc::channel();
                if tx.send(Msg::Barrier(ack)).is_ok() {
                    let _ = acked.recv_timeout(deadline.saturating_duration_since(Instant::now()));
                }
            }
            link.step(Step::Bye);
        }
        proto::STORED => link.step(Step::Stored),
        proto::WRITTEN => {
            if let Some(ack) = lock(&link.acks).get(&frame.id) {
                let _ = ack.send(());
            }
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "link_tests.rs"]
pub(crate) mod tests;
