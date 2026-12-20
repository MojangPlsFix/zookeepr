//! The core's side of the PTY holders: one [`Link`] per holder it controls, the [`Remote`] that stands in for a
//! `Pty` in a session whose program a holder runs, the [`Held`] terminals a starting core adopts, and the planned
//! restart's handover.
//!
//! Each link has one reader thread. It hands every terminal's output and end to that terminal's channel, which the
//! terminal's own delivery thread drains into its session (as a PTY's reader thread did), so a terminal whose VT
//! work or sink is slow never stalls another's parse beyond its channel's bound. Writes to the holder go through
//! one mutex-guarded stream per link; the session's input queue keeps its own writer thread.
//!
//! A holder that dies takes its programs with it: unless the core is leaving, their records are marked lost (those
//! a starting core has not adopted yet too: their adoption then fails), then their sessions end, then the
//! auto-resume engine plans them (D41). A holder of another wire version cannot be taken over: it names what it
//! runs ([`Found::old`]), and drains.

use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use zookeepr_proto::layout::Layout;

use super::super::platform::{self, Stream};
use crate::core::holder::{self as rules, Handover, Replay, Step, Use};
use crate::core::holder_proto::{self as proto, ExitMsg, Frame, Goodbye, Previous, Screen};
use crate::pty::{self, Exit, Size, Spawn};

/// Chunks queued for one terminal's delivery thread before its holder's reader waits.
const CHANNEL: usize = 256;
/// How long a spawn waits for the holder's answer.
const SPAWN_WAIT: Duration = Duration::from_secs(15);
/// How long a new holder may take to listen.
const START_WAIT: Duration = Duration::from_secs(10);
/// How long each handover step may take per holder.
const STEP_WAIT: Duration = Duration::from_secs(5);
/// How long the delivery threads may take to parse what came before `bye`.
const BARRIER_WAIT: Duration = Duration::from_secs(5);
/// How long a stopping core waits for each holder's `bye`.
const STOP_WAIT: Duration = Duration::from_secs(3);
/// Stack size of the reader, delivery and writer threads (PLAN §Threading model).
const THREAD_STACK: usize = 128 * 1024;

/// What the daemon does when a holder dies under it.
pub trait Events: Send + Sync {
    /// Terminals `names` were lost with their holder: called before their sessions hear of the end, so their
    /// records say `lost` rather than `exited`.
    fn lost(&self, names: &[String]);
    /// Their sessions ended: the auto-resume engine plans them.
    fn resume(&self);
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
    /// Unclaimed, and its end is queued already: a holder that dies after that did not lose it.
    ended: bool,
}

/// The core's connection to one holder.
pub struct Link {
    key: String,
    build: String,
    current: AtomicBool,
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
    fn send(&self, bytes: &[u8]) -> io::Result<()> {
        if self.dead.load(Ordering::Acquire) {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        lock(&self.writer).write_all(bytes)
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
    pub exit: Option<Exit>,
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
        })
    }

    /// Connects the daemon's reaction to a holder's death; only the first call counts.
    pub fn set_events(&self, events: Arc<dyn Events>) {
        let _ = self.events.set(events);
    }

    /// At the start: takes over every holder still running and returns what they hold. A holder of another build
    /// (or a second one of this build) drains, as does one of another wire version, which only names its
    /// terminals; a record whose holder is gone is forgotten.
    pub fn connect_all(&self) -> Found {
        let mut found = Found::default();
        for key in super::keys(&self.layout) {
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
                Err(err) if matches!(err.kind(), io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound) => {
                    tracing::info!(holder = %key, "holder gone; forgetting its record");
                    super::forget(&self.layout, &key);
                }
                Err(err) => tracing::warn!(holder = %key, %err, "cannot take over a holder"),
            }
        }
        found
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
        };
        stream.write_all(&proto::json(proto::HELLO, 0, &hello))?;
        let mut reader = platform::sys_try_clone(&stream)?;
        let welcome: proto::Welcome = match proto::read(&mut reader)? {
            Some(frame) if frame.kind == proto::WELCOME => frame.parse()?,
            Some(frame) if frame.kind == proto::MISMATCH => return Ok(Reached::Old(frame.parse()?)),
            _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "the holder sent no welcome")),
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
            current: AtomicBool::new(used == Use::Current),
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
                let exit = t.exit.map(exit_of);
                if let Some(exit) = exit {
                    // Delivered after the adoption's replay.
                    let _ = tx.try_send(Msg::Exited(exit, None));
                }
                slots.insert(
                    t.id,
                    Slot {
                        name: t.name.clone(),
                        tx,
                        unclaimed: true,
                        ended: exit.is_some(),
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
                    },
                    exit,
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
        links.push(Arc::clone(&link));
        drop(links);
        let events = Arc::clone(&self.events);
        let reading = Arc::clone(&link);
        spawn_thread(format!("zk-hold-{key}"), move || read(&reading, reader, &events))?;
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
    /// (`done` → `stored`). Returns the terminals whose holder still runs them: their records stay running.
    pub fn hand_over(&self, flush: &dyn Fn(), screens: &dyn Fn(&str) -> Option<Screen>) -> HashSet<String> {
        self.leaving.store(true, Ordering::Release);
        let links: Vec<Arc<Link>> = lock(&self.links).clone();
        for link in &links {
            link.step(Step::Goodbye);
            if link.send(&proto::json(proto::GOODBYE, 0, &Goodbye::Handover)).is_err() {
                link.step(Step::Lost);
            }
        }
        for link in &links {
            link.wait_past(Handover::Leaving, STEP_WAIT);
        }
        flush();
        for link in links.iter().filter(|link| *lock(&link.handover) == Handover::Bye) {
            let names: Vec<(u32, String)> = lock(&link.slots)
                .iter()
                .map(|(id, slot)| (*id, slot.name.clone()))
                .collect();
            let mut sent = true;
            for (id, name) in names {
                if let Some(screen) = screens(&name) {
                    sent &= link.send(&proto::frame(proto::SCREEN, id, &screen.encode())).is_ok();
                }
            }
            sent &= link.send(&proto::frame(proto::DONE, 0, &[])).is_ok();
            link.step(if sent { Step::Sent } else { Step::Lost });
        }
        for link in &links {
            let state = link.wait_past(Handover::Sent, STEP_WAIT);
            tracing::info!(holder = %link.key, ?state, "handover");
        }
        links
            .iter()
            .filter(|link| !link.dead.load(Ordering::Acquire))
            .flat_map(|link| {
                lock(&link.slots)
                    .values()
                    .map(|slot| slot.name.clone())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// `core stop`: every holder ends its programs and exits.
    pub fn shutdown(&self) {
        self.leaving.store(true, Ordering::Release);
        let links: Vec<Arc<Link>> = lock(&self.links).clone();
        for link in &links {
            link.step(Step::Goodbye);
            let _ = link.send(&proto::json(proto::GOODBYE, 0, &Goodbye::Shutdown));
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
    let slots: Vec<Slot> = lock(&link.slots).drain().map(|(_, slot)| slot).collect();
    if link.leaving() {
        return;
    }
    tracing::error!(holder = %link.key, build = %link.build, %ended, terminals = slots.len(), "PTY holder lost");
    let events = events.get();
    // Unclaimed ones too, unless their end is queued already: a starting core that has not adopted them yet finds
    // their records lost, and an adoption that comes after this finds no slot ([`Remote::adopt`]); neither records
    // an ordinary end.
    let slots: Vec<Slot> = slots.into_iter().filter(|slot| !slot.ended).collect();
    let names: Vec<String> = slots.iter().map(|slot| slot.name.clone()).collect();
    if let Some(events) = events {
        events.lost(&names);
    }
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
            let tx = {
                let mut slots = lock(&link.slots);
                match slots.get_mut(&frame.id) {
                    Some(slot) if slot.unclaimed => {
                        slot.ended = true;
                        Some(slot.tx.clone())
                    }
                    Some(_) => slots.remove(&frame.id).map(|slot| slot.tx),
                    None => None,
                }
            };
            if let (Some(tx), Ok(exit)) = (tx, frame.parse::<ExitMsg>()) {
                let _ = tx.send(Msg::Exited(exit_of(exit), None));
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

/// The stand-in for a `Pty` in a session whose program a holder runs.
pub struct Remote {
    link: Arc<Link>,
    id: u32,
    pid: u32,
    ended: Arc<AtomicBool>,
}

impl Remote {
    /// Starts `spec` as terminal `name` in the current holder (a new one when there is none); like `Pty::spawn`.
    pub fn spawn<O, E, I>(
        holders: &Holders,
        name: &str,
        spec: &Spawn,
        output: O,
        exited: E,
        input: I,
    ) -> io::Result<Remote>
    where
        O: FnMut(&[u8]) + Send + 'static,
        E: FnOnce(Exit) + Send + 'static,
        I: IntoIterator<Item = Vec<u8>> + Send + 'static,
    {
        let link = holders.current()?;
        let id = link.next.fetch_add(1, Ordering::AcqRel);
        let (tx, rx) = mpsc::sync_channel(CHANNEL);
        let (answer, answered) = mpsc::channel();
        lock(&link.slots).insert(
            id,
            Slot {
                name: name.to_owned(),
                tx,
                unclaimed: false,
                ended: false,
            },
        );
        lock(&link.waiting).insert(id, answer);
        let msg = proto::Spawn {
            name: name.to_owned(),
            argv: spec.argv.iter().map(|arg| pty::os_bytes(arg)).collect(),
            cwd: pty::os_bytes(spec.cwd.as_os_str()),
            env: spec
                .env
                .iter()
                .map(|(k, v)| (pty::os_bytes(k), pty::os_bytes(v)))
                .collect(),
            cols: spec.size.cols,
            rows: spec.size.rows,
        };
        let sent = link.send(&proto::json(proto::SPAWN, id, &msg));
        let pid = match sent.map(|()| answered.recv_timeout(SPAWN_WAIT)) {
            Ok(Ok(Ok(pid))) => pid,
            failed => {
                lock(&link.waiting).remove(&id);
                let err = match failed {
                    Ok(Ok(Err(err))) => io::Error::other(err),
                    Ok(Err(RecvTimeoutError::Timeout)) => {
                        link.discard(id);
                        io::Error::new(io::ErrorKind::TimedOut, "the PTY holder did not answer")
                    }
                    Ok(Err(RecvTimeoutError::Disconnected)) => io::Error::other("the PTY holder is gone"),
                    Err(err) => err,
                    Ok(Ok(Ok(_))) => io::Error::other("unreachable"),
                };
                lock(&link.slots).remove(&id);
                return Err(err);
            }
        };
        Remote::start(link, id, pid, rx, output, exited, input)
    }

    /// Takes over `held` (its replay is the caller's): its output and end from now on, input from `input`. Fails
    /// with [`io::ErrorKind::NotConnected`] when its holder died before: the terminal was lost.
    pub fn adopt<O, E, I>(held: Held, output: O, exited: E, input: I) -> io::Result<Remote>
    where
        O: FnMut(&[u8]) + Send + 'static,
        E: FnOnce(Exit) + Send + 'static,
        I: IntoIterator<Item = Vec<u8>> + Send + 'static,
    {
        {
            let mut slots = lock(&held.link.slots);
            match slots.get_mut(&held.id) {
                // Its end is queued: nothing more comes for it.
                Some(slot) if slot.ended => drop(slots.remove(&held.id)),
                Some(slot) => slot.unclaimed = false,
                None => return Err(io::Error::new(io::ErrorKind::NotConnected, "the PTY holder is gone")),
            }
        }
        Remote::start(held.link, held.id, held.pid, held.rx, output, exited, input)
    }

    fn start<O, E, I>(
        link: Arc<Link>,
        id: u32,
        pid: u32,
        rx: Receiver<Msg>,
        mut output: O,
        exited: E,
        input: I,
    ) -> io::Result<Remote>
    where
        O: FnMut(&[u8]) + Send + 'static,
        E: FnOnce(Exit) + Send + 'static,
        I: IntoIterator<Item = Vec<u8>> + Send + 'static,
    {
        let ended = Arc::new(AtomicBool::new(false));
        let (ack, acked) = mpsc::channel();
        lock(&link.acks).insert(id, ack);
        let (delivering, done) = (Arc::clone(&link), Arc::clone(&ended));
        spawn_thread(format!("pty-r-{pid}"), move || {
            for msg in rx {
                match msg {
                    Msg::Output(bytes) => output(&bytes),
                    Msg::Barrier(ack) => {
                        let _ = ack.send(());
                    }
                    Msg::Exited(exit, lost) => {
                        done.store(true, Ordering::Release);
                        lock(&delivering.acks).remove(&id);
                        exited(exit);
                        if lost.is_none() && !delivering.leaving() {
                            let _ = delivering.send(&proto::frame(proto::RELEASE, id, &[]));
                        }
                        return;
                    }
                }
            }
        })?;
        let writing = Arc::clone(&link);
        spawn_thread(format!("pty-w-{pid}"), move || {
            // One item in flight: the next is taken from the queue once the holder wrote this one whole, so the
            // queue's budget and a send's Enter delay count as with a local PTY.
            for item in input {
                if writing.send(&proto::frame(proto::INPUT, id, &item)).is_err() || acked.recv().is_err() {
                    break;
                }
            }
        })?;
        Ok(Remote { link, id, pid, ended })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn resize(&self, size: Size) -> io::Result<()> {
        let msg = proto::Size {
            cols: size.cols,
            rows: size.rows,
        };
        self.link.send(&proto::json(proto::RESIZE, self.id, &msg))
    }

    /// Hangs the program up now; the holder kills it after the grace.
    pub fn kill(&self) {
        let _ = self.link.send(&proto::frame(proto::KILL, self.id, &[]));
    }

    /// Whether its end was delivered (a weak handle for the program in front).
    pub fn alive(&self) -> Weak<AtomicBool> {
        Arc::downgrade(&self.ended)
    }

    /// Resizes down a row and back, a moment apart, so a full-screen program repaints a screen rebuilt from its
    /// tail.
    pub fn nudge(&self, size: Size) {
        let (link, id) = (Arc::clone(&self.link), self.id);
        let _ = spawn_thread(format!("zk-nudge-{}", self.pid), move || {
            let send = |rows: u16| {
                let msg = proto::Size { cols: size.cols, rows };
                let _ = link.send(&proto::json(proto::RESIZE, id, &msg));
            };
            send(size.rows.saturating_sub(1).max(1));
            thread::sleep(Duration::from_millis(50));
            send(size.rows);
        });
    }
}

impl Drop for Remote {
    /// A dropped session hangs its program up, unless the core is leaving: then the holder keeps it.
    fn drop(&mut self) {
        if !self.link.leaving() && !self.ended.load(Ordering::Acquire) {
            self.kill();
        }
    }
}

#[cfg(test)]
#[path = "link_tests.rs"]
mod tests;
