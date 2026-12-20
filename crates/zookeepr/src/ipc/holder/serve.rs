//! `zookeepr core holder <key>`: the PTY holder process. It spawns, pumps, resizes, hangs up and reaps; it never
//! parses output or decides policy. Every terminal's output lands in its tail ([`Tail`]), and while a controller is
//! connected (and not leaving) also in that controller's outbox, whose writer thread is the only one to touch its
//! socket: a core that stops reading only makes the readers wait once [`OUT_LIMIT`] bytes are queued, never anyone
//! holding the state lock. Between controllers output goes to the tails alone.
//!
//! A `hello` with the token of the holder's record claims the controller role (the previous controller is cut
//! off). A handover `goodbye` seals the controller's output with `bye`; the screens that follow are kept for the
//! next controller once `done` came (`stored`). A shutdown `goodbye` hangs every program up, waits a moment for
//! them, says `bye` and exits. The holder also exits when it holds no terminal and drains or has no controller
//! ([`rules::exits`]), and when no controller came within [`FIRST_CONTROLLER`] of its start. One no core can reach
//! any more (its record or socket left the run dir, which it watches, while no controller is connected) ends its
//! programs the way a shutdown does and exits ([`rules::unreachable_ends`]).
//!
//! A `hello` of another wire version (with the token) is answered with `mismatch`, the names of what it runs: the
//! holder drains, and while no controller of its own version took over it forgets each terminal once its program
//! ended ([`rules::released_on_exit`]), so it exits after the last one. Terminal ids are never reused: a program
//! that a controller asked for but that started only once that controller was gone is killed and forgotten, and
//! the welcome's `next_id` keeps the next controller past it.
//!
//! Derived from herdr-core crates/herdr-core/src/holder.rs, Apache-2.0; modified: no core supervision (the clients
//! autostart cores), a token, the terminal's name, screens kept in memory, the PTY layer of `crate::pty`.

use std::collections::{HashMap, VecDeque};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::super::daemon::{JOB_HOOK, hook};
use super::super::platform::{self, Stream};
use crate::core::holder::{self as rules, Tail};
use crate::core::holder_proto::{self as proto, ExitMsg, Frame, Goodbye, Previous, Screen};
use crate::pty::{self, Exit, Pty, Size, Spawn};

mod reach;

/// Output queued for a controller before the readers wait for it to catch up.
const OUT_LIMIT: usize = 4 << 20;
/// How long a stopping holder waits for its programs after the hangup (their kill follows at `pty::KILL_GRACE`).
const STOP_GRACE: Duration = Duration::from_millis(1500);
/// How long a `bye` may take to reach a stopping holder's controller.
const BYE_WAIT: Duration = Duration::from_secs(1);
/// A holder whose core never connected exits after this.
const FIRST_CONTROLLER: Duration = Duration::from_secs(30);
/// Stack size of the per-connection and escalation threads.
const THREAD_STACK: usize = 128 * 1024;

struct Term {
    name: String,
    /// 0 while the program is being started.
    pid: u32,
    pty: Option<Pty>,
    input: Option<Sender<Vec<u8>>>,
    size: Size,
    tail: Tail,
    exit: Option<Exit>,
    /// The handed-over screen, until the next welcome.
    screen: Option<Screen>,
    /// Output position the handed-over screen covers.
    saved: u64,
    /// The controller that asked for it.
    generation: u64,
    /// It started after its controller was gone: nobody knows it. Killed, and forgotten once it ended.
    orphan: bool,
}

/// The frames on their way to one controller.
#[derive(Default)]
struct Outbox {
    state: Mutex<Out>,
    changed: Condvar,
}

#[derive(Default)]
struct Out {
    frames: VecDeque<Vec<u8>>,
    bytes: usize,
    closed: bool,
}

impl Outbox {
    fn lock(&self) -> MutexGuard<'_, Out> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues `frame` (never blocks); dropped once closed.
    fn push(&self, frame: Vec<u8>) {
        let mut out = self.lock();
        if !out.closed {
            out.bytes += frame.len();
            out.frames.push_back(frame);
            self.changed.notify_all();
        }
    }

    /// The next frame to write; `None` once closed.
    fn pop(&self) -> Option<Vec<u8>> {
        let mut out = self.lock();
        loop {
            if out.closed {
                return None;
            }
            if let Some(frame) = out.frames.pop_front() {
                return Some(frame);
            }
            out = self.changed.wait(out).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// A popped frame of `len` bytes was written.
    fn written(&self, len: usize) {
        let mut out = self.lock();
        out.bytes = out.bytes.saturating_sub(len);
        self.changed.notify_all();
    }

    /// Waits while more than `limit` bytes are queued (a slow controller holds its readers back).
    fn wait_room(&self, limit: usize) {
        let mut out = self.lock();
        while !out.closed && out.bytes > limit {
            out = self.changed.wait(out).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Waits until everything queued was written, at most until `deadline`; returns whether it was.
    fn drained(&self, deadline: Instant) -> bool {
        let mut out = self.lock();
        while !out.closed && out.bytes > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            out = self
                .changed
                .wait_timeout(out, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        out.bytes == 0
    }

    fn close(&self) {
        self.lock().closed = true;
        self.changed.notify_all();
    }
}

/// The connected controller.
struct Ctl {
    generation: u64,
    out: Arc<Outbox>,
    stream: Stream,
    /// It said a handover `goodbye`: its output ended with `bye`.
    leaving: bool,
    /// Its handover screens are kept.
    stored: bool,
}

impl Ctl {
    fn cut(&self) {
        self.out.close();
        let _ = platform::sys_shutdown(&self.stream);
    }
}

#[derive(Default)]
struct State {
    terms: HashMap<u32, Term>,
    ctl: Option<Ctl>,
    previous: Previous,
    draining: bool,
    stopping: bool,
    generation: u64,
    /// A controller connected at least once.
    seen: bool,
    /// Past every terminal id ever started here.
    next_id: u32,
    /// A core of another wire version said `hello` since the last controller of this version took over.
    foreign: bool,
}

struct Holder {
    state: Mutex<State>,
    changed: Condvar,
    token: String,
    instance: String,
    socket: PathBuf,
    record: PathBuf,
}

/// Runs the holder `key` of this instance; returns the exit code of a failed start (a running holder exits from
/// its threads).
pub fn run(key: &str) -> i32 {
    if let Some(name) = hook(JOB_HOOK)
        && let Err(err) = platform::sys_join_job(&name)
    {
        eprintln!("zookeepr core holder: cannot join the test job {name}: {err}");
        return 1;
    }
    // Windows: every program it starts is in its kill-on-close job; the holder's end ends them (never orphans).
    let job = platform::sys_own_job();
    if let Err(err) = &job {
        eprintln!("zookeepr core holder: no job of its own, programs may outlive it: {err}");
    }
    let layout = match crate::layout::resolve_current() {
        Ok(layout) => layout,
        Err(err) => {
            eprintln!("zookeepr core holder: {err}");
            return 1;
        }
    };
    let record = match super::read_record(&layout, key) {
        Ok(record) => record,
        Err(err) => {
            eprintln!("zookeepr core holder {key}: no record: {err}");
            return 1;
        }
    };
    let socket = super::socket_path(&layout, key);
    let listener = match platform::sys_bind_owner_only(&socket) {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!("zookeepr core holder {key}: {}: {err}", socket.display());
            return 1;
        }
    };
    let holder = Arc::new(Holder {
        state: Mutex::default(),
        changed: Condvar::new(),
        token: record.token,
        instance: super::random_hex(8).unwrap_or_default(),
        socket,
        record: super::record_path(&layout, key),
    });
    eprintln!("zookeepr core holder {key}: pid {} listening", std::process::id());
    let watchdog = Arc::clone(&holder);
    let _ = thread::Builder::new()
        .name("zk-hold-watch".to_owned())
        .stack_size(THREAD_STACK)
        .spawn(move || watchdog.watch());
    let reach = Arc::clone(&holder);
    let run_dir = layout.run;
    let _ = thread::Builder::new()
        .name("zk-hold-reach".to_owned())
        .stack_size(THREAD_STACK)
        .spawn(move || reach.watch_reach(&run_dir));
    loop {
        match platform::sys_accept(&listener) {
            Ok(stream) => {
                let holder = Arc::clone(&holder);
                let spawned = thread::Builder::new()
                    .name("zk-hold-conn".to_owned())
                    .stack_size(THREAD_STACK)
                    .spawn(move || {
                        if let Err(err) = holder.serve(stream) {
                            eprintln!("zookeepr core holder: controller connection: {err}");
                        }
                    });
                if let Err(err) = spawned {
                    eprintln!("zookeepr core holder: cannot serve a connection: {err}");
                }
            }
            Err(err) => {
                eprintln!("zookeepr core holder: accept failed: {err}");
                thread::sleep(Duration::from_millis(25));
            }
        }
    }
}

fn exit_msg(exit: Exit) -> ExitMsg {
    ExitMsg {
        code: exit.code,
        signal: exit.signal,
    }
}

/// Sends the kill of `kill` once its grace has passed (the hangup was sent already).
fn escalate(mut kill: pty::Kill) {
    let spawned = thread::Builder::new()
        .name("zk-hold-kill".to_owned())
        .stack_size(64 << 10)
        .spawn(move || {
            if let Some(wait) = kill.deadline().checked_duration_since(Instant::now()) {
                thread::sleep(wait);
            }
            kill.poll(Instant::now());
        });
    if let Err(err) = spawned {
        eprintln!("zookeepr core holder: cannot start a kill timer: {err}");
    }
}

impl Holder {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn exit(&self) -> ! {
        let _ = std::fs::remove_file(&self.record);
        let _ = std::fs::remove_file(&self.socket);
        eprintln!("zookeepr core holder: exiting");
        std::process::exit(0)
    }

    fn exit_if_done(&self, st: &State) {
        if rules::exits(st.draining, st.ctl.is_some(), st.terms.len()) {
            self.exit();
        }
    }

    /// Forgets every ended terminal that no controller will release.
    fn release_ended(st: &mut State) {
        if rules::released_on_exit(st.foreign, st.ctl.is_some()) {
            st.terms.retain(|_, t| t.exit.is_none());
        }
    }

    /// Exits when no controller came in time and nothing runs.
    fn watch(&self) {
        let deadline = Instant::now() + FIRST_CONTROLLER;
        let mut st = self.lock();
        while !st.seen {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                eprintln!("zookeepr core holder: no core connected");
                self.exit_if_done(&st);
                return;
            }
            st = self
                .changed
                .wait_timeout(st, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn serve(self: &Arc<Self>, mut stream: Stream) -> io::Result<()> {
        let Some(hello) = proto::read(&mut stream)? else {
            return Ok(());
        };
        if hello.kind != proto::HELLO {
            return Ok(());
        }
        let hello: proto::Hello = hello.parse()?;
        if !rules::token_matches(&hello.token, &self.token) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "hello refused"));
        }
        if hello.version != proto::VERSION {
            return self.mismatch(&mut stream, &hello);
        }
        let Some((generation, out)) = self.claim(&stream, &hello.build)? else {
            return Ok(());
        };
        let writer = platform::sys_try_clone(&stream)?;
        let (holder, out_w) = (Arc::clone(self), Arc::clone(&out));
        thread::Builder::new()
            .name("zk-hold-out".to_owned())
            .stack_size(THREAD_STACK)
            .spawn(move || holder.write_out(generation, writer, &out_w))?;
        let result = self.commands(&mut stream, generation);
        self.left(generation);
        result
    }

    /// A core of another wire version said `hello`: it cannot be this holder's controller. It hears the names of the
    /// terminals here, which it keeps out of auto-resume, and the holder drains: it takes no new terminal, forgets
    /// each one as it ends while no controller of its version is connected, and exits after the last.
    fn mismatch(&self, stream: &mut Stream, hello: &proto::Hello) -> io::Result<()> {
        let reply = {
            let mut st = self.lock();
            if st.stopping {
                return Ok(());
            }
            st.draining = true;
            st.foreign = true;
            let mut names: Vec<String> = st
                .terms
                .values()
                .filter(|t| t.pid != 0 && !t.orphan)
                .map(|t| t.name.clone())
                .collect();
            names.sort_unstable();
            Self::release_ended(&mut st);
            eprintln!(
                "zookeepr core holder: a core of wire version {} ({}) cannot take over; draining {} terminals",
                hello.version,
                hello.build,
                names.len()
            );
            let mismatch = proto::Mismatch {
                version: proto::VERSION,
                build: crate::ipc::launch::own_build().to_owned(),
                terminals: names,
            };
            proto::json(proto::MISMATCH, 0, &mismatch)
        };
        let written = stream.write_all(&reply);
        self.exit_if_done(&self.lock());
        written
    }

    /// Makes the connection the controller: the previous one is cut off and remembered as crashed unless its
    /// screens were stored. Its outbox starts with the welcome, the tails and the kept screens.
    fn claim(&self, stream: &Stream, build: &str) -> io::Result<Option<(u64, Arc<Outbox>)>> {
        let mut st = self.lock();
        if st.stopping {
            return Ok(None);
        }
        if let Some(old) = st.ctl.take() {
            old.cut();
            st.previous = rules::left(old.stored);
        }
        st.generation += 1;
        st.seen = true;
        st.foreign = false;
        self.changed.notify_all();
        let mut ids: Vec<u32> = st
            .terms
            .iter()
            .filter(|(_, t)| t.pid != 0 && !t.orphan)
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        let out = Arc::new(Outbox::default());
        let held = ids
            .iter()
            .map(|id| {
                let t = &st.terms[id];
                proto::Held {
                    id: *id,
                    name: t.name.clone(),
                    pid: t.pid,
                    cols: t.size.cols,
                    rows: t.size.rows,
                    exit: t.exit.map(exit_msg),
                    raw_offset: t.tail.start(),
                    saved_offset: t.saved,
                    screen: t.screen.is_some(),
                }
            })
            .collect();
        let welcome = proto::Welcome {
            version: proto::VERSION,
            build: crate::ipc::launch::own_build().to_owned(),
            pid: std::process::id(),
            instance: self.instance.clone(),
            previous: st.previous,
            draining: st.draining,
            terminals: held,
            next_id: st.next_id,
        };
        out.push(proto::json(proto::WELCOME, 0, &welcome));
        for id in &ids {
            let Some(t) = st.terms.get_mut(id) else { continue };
            out.push(proto::frame(proto::TAIL, *id, &t.tail.to_vec()));
            if let Some(screen) = t.screen.take() {
                out.push(proto::frame(proto::SCREEN, *id, &screen.encode()));
            }
        }
        eprintln!(
            "zookeepr core holder: controller {} ({build}) took over {} terminals",
            st.generation,
            ids.len()
        );
        let generation = st.generation;
        st.ctl = Some(Ctl {
            generation,
            out: Arc::clone(&out),
            stream: platform::sys_try_clone(stream)?,
            leaving: false,
            stored: false,
        });
        Ok(Some((generation, out)))
    }

    fn write_out(&self, generation: u64, mut stream: Stream, out: &Outbox) {
        while let Some(frame) = out.pop() {
            if stream.write_all(&frame).is_err() {
                out.close();
                let _ = platform::sys_shutdown(&stream);
                self.left(generation);
                return;
            }
            out.written(frame.len());
        }
    }

    /// Controller `generation` is gone (if it still is the controller).
    fn left(&self, generation: u64) {
        let mut st = self.lock();
        if st.ctl.as_ref().is_some_and(|ctl| ctl.generation == generation)
            && let Some(ctl) = st.ctl.take()
        {
            ctl.cut();
            st.previous = rules::left(ctl.stored);
            eprintln!("zookeepr core holder: controller {generation} left ({:?})", st.previous);
            Self::release_ended(&mut st);
            self.exit_if_done(&st);
            self.end_if_unreachable(st);
        }
    }

    /// The controller's outbox, unless it is leaving or another one took over.
    fn outbox(st: &State, generation: u64) -> Option<Arc<Outbox>> {
        st.ctl
            .as_ref()
            .filter(|ctl| ctl.generation == generation)
            .map(|ctl| Arc::clone(&ctl.out))
    }

    fn commands(self: &Arc<Self>, stream: &mut Stream, generation: u64) -> io::Result<()> {
        let mut staged: HashMap<u32, Screen> = HashMap::new();
        while let Some(frame) = proto::read(stream)? {
            if Self::outbox(&self.lock(), generation).is_none() {
                return Ok(());
            }
            match frame.kind {
                proto::SPAWN => self.spawn(generation, &frame)?,
                proto::INPUT => {
                    if let Some(input) = self.lock().terms.get(&frame.id).and_then(|t| t.input.as_ref()) {
                        let _ = input.send(frame.payload);
                    }
                }
                proto::RESIZE => {
                    let size: proto::Size = frame.parse()?;
                    if let Some(t) = self.lock().terms.get_mut(&frame.id) {
                        t.size = Size {
                            cols: size.cols,
                            rows: size.rows,
                        };
                        if let Some(pty) = t.pty.as_ref().filter(|_| t.exit.is_none()) {
                            let _ = pty.resize(t.size);
                        }
                    }
                }
                proto::KILL => {
                    let st = self.lock();
                    if let Some(pty) = st
                        .terms
                        .get(&frame.id)
                        .filter(|t| t.exit.is_none())
                        .and_then(|t| t.pty.as_ref())
                    {
                        escalate(pty.kill(Instant::now()));
                    }
                }
                proto::RELEASE => {
                    let mut st = self.lock();
                    // Dropping the PTY hangs up whatever still holds the terminal.
                    st.terms.remove(&frame.id);
                    eprintln!("zookeepr core holder: terminal {} released", frame.id);
                    self.exit_if_done(&st);
                }
                proto::DRAIN => {
                    let mut st = self.lock();
                    st.draining = true;
                    self.exit_if_done(&st);
                }
                proto::GOODBYE => match frame.parse::<Goodbye>()? {
                    Goodbye::Handover => self.goodbye_handover(generation),
                    Goodbye::Shutdown => self.shutdown(generation),
                },
                proto::SCREEN => {
                    if let Some(screen) = Screen::decode(&frame.payload) {
                        staged.insert(frame.id, screen);
                    }
                }
                proto::DONE => self.store(generation, &mut staged),
                _ => {}
            }
        }
        Ok(())
    }

    /// Seals the controller's output: what was read so far is what its screens cover.
    fn goodbye_handover(&self, generation: u64) {
        let mut st = self.lock();
        let State { terms, ctl, .. } = &mut *st;
        let Some(ctl) = ctl.as_mut().filter(|ctl| ctl.generation == generation) else {
            return;
        };
        ctl.leaving = true;
        for t in terms.values_mut() {
            t.saved = t.tail.end();
            t.screen = None;
        }
        ctl.out.push(proto::frame(proto::BYE, 0, &[]));
    }

    /// Keeps the handover's screens for the next controller.
    fn store(&self, generation: u64, staged: &mut HashMap<u32, Screen>) {
        let mut st = self.lock();
        let State { terms, ctl, .. } = &mut *st;
        let Some(ctl) = ctl.as_mut().filter(|ctl| ctl.generation == generation && ctl.leaving) else {
            return;
        };
        for (id, screen) in staged.drain() {
            if let Some(t) = terms.get_mut(&id) {
                t.screen = Some(screen);
            }
        }
        ctl.stored = true;
        ctl.out.push(proto::frame(proto::STORED, 0, &[]));
    }

    /// `core stop`: every program is hung up (and killed after the grace), then the holder exits.
    fn shutdown(&self, generation: u64) -> ! {
        self.stop(self.lock(), Some(generation))
    }

    /// Hangs every program up (killed after the grace), waits a moment for them, says `bye` to controller
    /// `generation` (if it still is the controller) and exits.
    fn stop(&self, mut st: MutexGuard<'_, State>, generation: Option<u64>) -> ! {
        st.stopping = true;
        for t in st.terms.values().filter(|t| t.exit.is_none()) {
            if let Some(pty) = &t.pty {
                escalate(pty.kill(Instant::now()));
            }
        }
        let deadline = Instant::now() + STOP_GRACE;
        while st.terms.values().any(|t| t.exit.is_none() && t.pty.is_some()) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            st = self
                .changed
                .wait_timeout(st, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        let out = generation.and_then(|generation| Self::outbox(&st, generation));
        drop(st);
        if let Some(out) = out {
            out.push(proto::frame(proto::BYE, 0, &[]));
            out.drained(Instant::now() + BYE_WAIT);
        }
        self.exit()
    }

    fn spawn(self: &Arc<Self>, generation: u64, frame: &Frame) -> io::Result<()> {
        let spec: proto::Spawn = frame.parse()?;
        let id = frame.id;
        let reply = |holder: &Holder, kind: u8, msg: &dyn erased::Msg| {
            if let Some(out) = Self::outbox(&holder.lock(), generation) {
                out.push(msg.frame(kind, id));
            }
        };
        {
            let mut st = self.lock();
            if let Some(t) = st.terms.get(&id) {
                let again = rules::spawned_again(t.name == spec.name, t.generation == generation, t.pid);
                drop(st);
                match again {
                    Some(pid) => reply(self, proto::SPAWNED, &proto::Spawned { pid }),
                    None => reply(
                        self,
                        proto::SPAWN_FAILED,
                        &proto::SpawnFailed {
                            error: format!("terminal id {id} is in use in the PTY holder"),
                        },
                    ),
                }
                return Ok(());
            }
            if let Some(why) = rules::spawn_refusal(st.draining, st.stopping) {
                drop(st);
                reply(self, proto::SPAWN_FAILED, &proto::SpawnFailed { error: why.to_owned() });
                return Ok(());
            }
            let size = Size {
                cols: spec.cols,
                rows: spec.rows,
            };
            // In place before the program starts: its first output and a quick exit find it.
            st.next_id = st.next_id.max(id.saturating_add(1));
            st.terms.insert(
                id,
                Term {
                    name: spec.name.clone(),
                    pid: 0,
                    pty: None,
                    input: None,
                    size,
                    tail: Tail::default(),
                    exit: None,
                    screen: None,
                    saved: 0,
                    generation,
                    orphan: false,
                },
            );
        }
        let pty_spec = Spawn {
            argv: spec.argv.into_iter().map(pty::os_string).collect(),
            cwd: PathBuf::from(pty::os_string(spec.cwd)),
            env: spec
                .env
                .into_iter()
                .map(|(k, v)| (pty::os_string(k), pty::os_string(v)))
                .collect(),
            size: Size {
                cols: spec.cols,
                rows: spec.rows,
            },
        };
        let (input, queued) = mpsc::channel::<Vec<u8>>();
        let (out_h, exit_h) = (Arc::clone(self), Arc::clone(self));
        let started = Pty::spawn(
            &pty_spec,
            move |bytes: &[u8]| out_h.output(id, bytes),
            move |exit| exit_h.exited(id, exit),
            Acked {
                holder: Arc::clone(self),
                id,
                queued,
                written: false,
            },
        );
        let mut st = self.lock();
        match started {
            Ok(started) => {
                let pid = started.pid();
                let current = Self::outbox(&st, generation).is_some();
                let Some(t) = st.terms.get_mut(&id) else {
                    return Ok(());
                };
                t.pid = pid;
                if current {
                    if t.exit.is_none() {
                        t.input = Some(input);
                    }
                    t.pty = Some(started);
                    drop(st);
                    reply(self, proto::SPAWNED, &proto::Spawned { pid });
                } else if t.exit.is_some() {
                    // Its controller left while it started, and it ended already: nobody knows it.
                    let gone = st.terms.remove(&id);
                    self.exit_if_done(&st);
                    drop(st);
                    drop((gone, started));
                } else {
                    // Its controller left while it started: nobody knows it. Forgotten once it ended.
                    escalate(started.kill(Instant::now()));
                    t.orphan = true;
                    t.pty = Some(started);
                }
            }
            Err(err) => {
                st.terms.remove(&id);
                drop(st);
                let name = pty_spec
                    .argv
                    .first()
                    .map(|arg| arg.to_string_lossy().into_owned())
                    .unwrap_or_default();
                reply(
                    self,
                    proto::SPAWN_FAILED,
                    &proto::SpawnFailed {
                        error: format!("{name}: {err}"),
                    },
                );
            }
        }
        Ok(())
    }

    /// A chunk of terminal `id`'s output (its PTY reader thread).
    fn output(&self, id: u32, bytes: &[u8]) {
        let out = {
            let mut st = self.lock();
            let State { terms, ctl, .. } = &mut *st;
            let Some(t) = terms.get_mut(&id) else {
                return;
            };
            t.tail.push(bytes);
            match ctl.as_ref().filter(|ctl| !ctl.leaving) {
                Some(ctl) if t.exit.is_none() => {
                    ctl.out.push(proto::frame(proto::OUTPUT, id, bytes));
                    Some(Arc::clone(&ctl.out))
                }
                _ => None,
            }
        };
        if let Some(out) = out {
            out.wait_room(OUT_LIMIT);
        }
    }

    /// Terminal `id`'s program ended (its PTY waiter thread, after the last output).
    fn exited(&self, id: u32, exit: Exit) {
        let mut st = self.lock();
        let released = rules::released_on_exit(st.foreign, st.ctl.is_some());
        let State { terms, ctl, .. } = &mut *st;
        let Some(t) = terms.get_mut(&id) else {
            self.changed.notify_all();
            return;
        };
        t.exit = Some(exit);
        t.input = None;
        if t.orphan || released {
            // Nobody will release it: forgotten now (its PTY is dropped once the lock is free).
            let gone = terms.remove(&id);
            self.changed.notify_all();
            self.exit_if_done(&st);
            drop(st);
            drop(gone);
            return;
        }
        if let Some(ctl) = ctl.as_ref().filter(|ctl| !ctl.leaving) {
            ctl.out.push(proto::json(proto::EXITED, id, &exit_msg(exit)));
        }
        self.changed.notify_all();
    }
}

/// Terminal `id`'s input as the PTY writer takes it: asking for the next item means the previous one was written
/// whole, which the controller hears as `written`.
struct Acked {
    holder: Arc<Holder>,
    id: u32,
    queued: mpsc::Receiver<Vec<u8>>,
    written: bool,
}

impl Iterator for Acked {
    type Item = Vec<u8>;

    fn next(&mut self) -> Option<Vec<u8>> {
        if std::mem::take(&mut self.written)
            && let Some(ctl) = &self.holder.lock().ctl
        {
            // Also while the controller leaves: its handover waits for its input to be written.
            ctl.out.push(proto::frame(proto::WRITTEN, self.id, &[]));
        }
        let item = self.queued.recv().ok()?;
        self.written = true;
        Some(item)
    }
}

#[cfg(test)]
#[path = "serve_tests.rs"]
mod tests;

/// JSON replies of different types through one closure.
mod erased {
    pub trait Msg {
        fn frame(&self, kind: u8, id: u32) -> Vec<u8>;
    }

    impl<T: serde::Serialize> Msg for T {
        fn frame(&self, kind: u8, id: u32) -> Vec<u8> {
            crate::core::holder_proto::json(kind, id, self)
        }
    }
}
