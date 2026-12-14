//! The core socket server (PLAN §Autostart 2, §Security, §Threading model): `core.lock`, the owner-only bind,
//! the `SO_PEERCRED` check, the accept thread, the idle timer thread and the connection drain. The daemon's
//! start and shutdown sequences live in `daemon`.
//!
//! Only the holder of `core.lock` may touch the socket path: a [`CoreLock`] is the proof [`bind`] requires, so
//! a losing `core serve` can never unlink a live daemon's socket (Orca's rule, D10).

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::Value;
use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::ids::{ProjectId, TerminalId, WorktreeId};
use zookeepr_proto::model::{EnvId, EnvPath, ProjectEvent, TermId, TermState, TerminalRec};
use zookeepr_proto::msg::{Display, EventBody, RecordKind, Settings};

use super::clock::DaemonClock;
use super::conn::{self, CLIENT_STACK};
use super::core_file::CoreFile;
use super::hub::{Deadline, Hub, IdleHook};
use super::platform::{self, Listener, PathKind};
use crate::core::app;
use crate::core::dispatch::StopKind;
use crate::core::info::DaemonInfo;
use crate::core::lifecycle::hang_up_reason;
use crate::core::settings::{self, Prefs, Push};
use crate::core::timer::{self, Cmd, Inbox, Recv};
use crate::env::Probe;
use crate::model::{Outcome, Service};
use crate::term::registry::Terminals;
use crate::term::{Facts, Host, Records};

/// How long a drain waits for clients to take their last frames before their sockets are shut down.
const DRAIN_GRACE: Duration = Duration::from_secs(1);

/// The exclusive `core.lock` of one instance, held for the daemon's lifetime and released by the OS on exit.
#[derive(Debug)]
pub struct CoreLock {
    _file: File,
}

impl CoreLock {
    /// Takes the lock without waiting; `None` when another process holds it.
    pub fn try_acquire(path: &Path) -> io::Result<Option<CoreLock>> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(CoreLock { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(err)) => Err(err),
        }
    }
}

/// What may be done with the socket path before binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Prebind {
    Bind,
    /// A stale socket from a dead daemon: only the lock holder gets here, so it is ours to unlink.
    UnlinkThenBind,
    /// Something that is not a socket: never deleted.
    Refuse,
}

fn prebind(kind: PathKind) -> Prebind {
    match kind {
        PathKind::Missing => Prebind::Bind,
        PathKind::Socket => Prebind::UnlinkThenBind,
        PathKind::Other => Prebind::Refuse,
    }
}

/// Binds the instance socket, owner-only. Requires the lock: a leftover socket is unlinked first.
fn bind(_lock: &CoreLock, socket: &Path) -> io::Result<Listener> {
    match prebind(platform::sys_path_kind(socket)?) {
        Prebind::Bind => {}
        Prebind::UnlinkThenBind => std::fs::remove_file(socket)?,
        Prebind::Refuse => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!(
                    "{} exists and is not a socket; refusing to replace it",
                    socket.display()
                ),
            ));
        }
    }
    platform::sys_bind_owner_only(socket)
}

/// Why a connecting peer was refused before any frame was read.
#[derive(Debug, PartialEq, Eq)]
pub enum PeerRefused {
    /// Its credentials could not be read.
    Unknown(String),
    /// It runs as another user (D45: same OS user only).
    OtherUser { peer: u32, ours: u32 },
}

/// The `SO_PEERCRED` rule: the peer's uid must equal ours, and unreadable credentials are a refusal.
pub fn check_peer(peer: io::Result<u32>, ours: u32) -> Result<(), PeerRefused> {
    match peer {
        Ok(uid) if uid == ours => Ok(()),
        Ok(uid) => Err(PeerRefused::OtherUser { peer: uid, ours }),
        Err(err) => Err(PeerRefused::Unknown(err.to_string())),
    }
}

/// Server parameters.
#[derive(Clone, Debug)]
pub struct Config {
    pub socket: PathBuf,
    /// Stream-0 outbound cap per client.
    pub queue_cap: usize,
    pub info: DaemonInfo,
}

/// The daemon's workspace model (M1.D11), with random project ids.
pub type Projects = Service<Box<dyn FnMut() -> u32 + Send>>;

/// The timer key of the workspace's debounced writes (terminal keys start at 1).
const WORKSPACE_FLUSH: u64 = 0;

/// The workspace model `project.*` and the terminals' records run on: `None` without one (or once the drain took
/// it back), when nothing persists. Its events are published after its lock is released.
pub(crate) struct Model {
    slot: Mutex<Option<Projects>>,
    hub: Arc<Hub>,
}

impl Model {
    fn new(hub: Arc<Hub>) -> Model {
        Model {
            slot: Mutex::new(None),
            hub,
        }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Option<Projects>> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Broadcasts model changes as `upsert` / `remove` events.
    pub(crate) fn publish(&self, events: &[ProjectEvent]) {
        for event in events {
            self.hub.publish(&upsert_or_remove(event));
        }
    }

    /// Runs `change` on the model and publishes its events; `None` without a model. A `debounced` change arms the
    /// timer for its write.
    fn change<T>(
        &self,
        debounced: bool,
        change: impl FnOnce(&mut Projects) -> Result<Outcome<T>, ErrorBody>,
    ) -> Option<Result<T, ErrorBody>> {
        let mut guard = self.lock();
        let model = guard.as_mut()?;
        let done = change(model);
        let writer = Arc::clone(model.writer());
        drop(guard);
        Some(done.map(|done| {
            if debounced {
                self.arm_flush(writer.wait_ms());
            }
            self.publish(&done.events);
            done.value
        }))
    }

    /// Arms the timer for a debounced write due in `wait_ms`, if one is pending.
    fn arm_flush(&self, wait_ms: Option<u64>) {
        if let Some(ms) = wait_ms {
            self.hub
                .flush_at(WORKSPACE_FLUSH, Instant::now() + Duration::from_millis(ms));
        }
    }

    /// The timer reached a debounce deadline: the due write is published (a failure is retried after another
    /// window).
    fn flush_due(&self) {
        let Some(writer) = self.lock().as_ref().map(|model| Arc::clone(model.writer())) else {
            return;
        };
        writer.poll();
        if let Some(err) = writer.take_background_error() {
            tracing::warn!(%err, "cannot publish workspace.json; retrying");
        }
        self.arm_flush(writer.wait_ms());
    }
}

/// A cosmetic change's outcome: logged, never an answer.
fn cosmetic<T>(what: &str, id: &TermId, done: Option<Result<T, ErrorBody>>) {
    if let Some(Err(err)) = done {
        tracing::warn!(terminal = %id, error = %err.message, "cannot record the terminal {what}");
    }
}

fn unchanged<T>(value: T) -> Outcome<T> {
    Outcome {
        value,
        events: Vec::new(),
    }
}

impl Records for Model {
    fn terminals(&self) -> Vec<TerminalRec> {
        self.lock()
            .as_ref()
            .map(|model| model.workspace().terminals.clone())
            .unwrap_or_default()
    }

    fn add(&self, rec: TerminalRec) -> Result<EnvPath, ErrorBody> {
        let (id, start) = (rec.id.clone(), rec.worktree.clone());
        self.change(false, |model| {
            let added = model.record_terminal(rec)?;
            let joined = model.workspace().terminals.iter().find(|t| t.id == id);
            Ok(Outcome {
                value: joined.map_or_else(|| start.clone(), |t| t.worktree.clone()),
                events: added.events,
            })
        })
        .unwrap_or(Ok(start))
    }

    fn remove(&self, id: &TermId) -> Result<(), ErrorBody> {
        self.change(false, |model| model.forget_terminal(id)).unwrap_or(Ok(()))
    }

    fn end(&self, id: &TermId, state: TermState) -> Result<(), ErrorBody> {
        self.change(false, |model| {
            model
                .set_terminal_states(|rec| (rec.id == *id && rec.state == TermState::Running).then(|| state.clone()))
                .map(|_| unchanged(()))
        })
        .unwrap_or(Ok(()))
    }

    fn set_cwd(&self, id: &TermId, cwd: &str) {
        let done = self.change(true, |model| model.set_terminal_cwd(id, cwd).map(unchanged));
        cosmetic("cwd", id, done);
    }

    fn set_title(&self, id: &TermId, title: Option<&str>) -> Result<(), ErrorBody> {
        self.change(true, |model| model.rename_terminal(id, title).map(unchanged))
            .map_or(Ok(()), |done| done.map(drop))
    }

    fn move_to(&self, id: &TermId, order: usize) -> Result<(), ErrorBody> {
        self.change(true, |model| model.move_terminal(id, order))
            .map_or(Ok(()), |done| done.map(drop))
    }
}

/// The wire event of a model change.
fn upsert_or_remove(event: &ProjectEvent) -> EventBody {
    match event {
        ProjectEvent::Upsert { project } => EventBody::Upsert {
            kind: RecordKind::Project,
            value: serde_json::to_value(project).unwrap_or(Value::Null),
        },
        ProjectEvent::Remove { id } => EventBody::Remove {
            kind: RecordKind::Project,
            id: id.as_str().to_owned(),
        },
    }
}

/// State shared by the accept thread, the client threads and the timer thread.
pub(crate) struct Shared {
    pub(crate) hub: Arc<Hub>,
    /// The daemon's terminals (their host is `hub`).
    pub(crate) terminals: Terminals,
    pub(crate) info: DaemonInfo,
    pub(crate) cap: usize,
    pub(crate) draining: AtomicBool,
    pub(crate) clock: Arc<DaemonClock>,
    /// The timer thread's inbox, when idle exit runs.
    timer: Option<Sender<Cmd<Deadline>>>,
    our_uid: u32,
    stop: Mutex<Option<StopKind>>,
    stopped: Condvar,
    /// The app's pushed settings and display facts.
    prefs: Mutex<Prefs>,
    /// Where they persist; `None` keeps them in memory only.
    core_file: Option<Arc<CoreFile>>,
    /// The workspace model `project.*` and the terminals' records run on.
    pub(crate) projects: Arc<Model>,
}

/// The facts the terminals of a daemon described by `info` and serving `socket` need; `core` is `core serve`'s
/// shell-integration dir and start-time probe.
fn term_facts(info: &DaemonInfo, socket: &Path, core: Option<(PathBuf, Arc<Probe>)>) -> Facts {
    let (shell_dir, probe) = core.unzip();
    let bin_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    Facts {
        env: info.env.id.parse().unwrap_or(EnvId::Native),
        home: PathBuf::from(&info.env.home),
        socket: socket.to_path_buf(),
        bin_dir,
        shell_dir,
        probe,
        persistence: info.persistence,
    }
}

impl Shared {
    fn new(
        hub: Hub,
        config: Config,
        clock: Arc<DaemonClock>,
        timer: Option<Sender<Cmd<Deadline>>>,
        terminals: Option<(PathBuf, Arc<Probe>)>,
    ) -> Self {
        let hub = Arc::new(hub);
        let facts = term_facts(&config.info, &config.socket, terminals);
        let projects = Arc::new(Model::new(Arc::clone(&hub)));
        Shared {
            terminals: Terminals::new(
                Arc::clone(&hub) as Arc<dyn Host>,
                facts,
                Arc::clone(&projects) as Arc<dyn Records>,
            ),
            hub,
            info: config.info,
            cap: config.queue_cap,
            draining: AtomicBool::new(false),
            clock,
            timer,
            our_uid: platform::sys_euid(),
            stop: Mutex::new(None),
            stopped: Condvar::new(),
            prefs: Mutex::new(Prefs::default()),
            core_file: None,
            projects,
        }
    }

    /// Applies an app push; a change is committed to `core.json` before this returns.
    pub(crate) fn apply_prefs(&self, push: Push) -> Result<(), String> {
        let mut prefs = self.prefs.lock().unwrap_or_else(PoisonError::into_inner);
        if !prefs.apply(push) {
            return Ok(());
        }
        match &self.core_file {
            Some(file) => file.update(|record| prefs.store(&mut record.rest)),
            None => Ok(()),
        }
    }

    fn lock_prefs(&self) -> std::sync::MutexGuard<'_, Prefs> {
        self.prefs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The settings in force and the last display facts.
    pub(crate) fn prefs_now(&self) -> (Settings, Option<Display>) {
        let prefs = self.lock_prefs();
        (prefs.effective_settings(), prefs.display.clone())
    }

    /// The cell size in px for the terminals' size reports.
    pub(crate) fn cell(&self) -> (u32, u32) {
        settings::cell_px(self.lock_prefs().display.as_ref())
    }

    /// Records the first accepted stop reason and wakes [`Server::wait_stop`].
    pub(crate) fn request_stop(&self, kind: StopKind) {
        let mut stop = self.stop.lock().unwrap_or_else(PoisonError::into_inner);
        stop.get_or_insert(kind);
        self.stopped.notify_all();
    }

    /// Whether `test.clock` is served.
    pub(crate) fn test_clock(&self) -> bool {
        self.clock.is_virtual()
    }

    /// Advances the virtual clock by `ms` and returns its new reading once every timer due by it has fired (a
    /// real clock does not move).
    pub(crate) fn advance_clock(&self, ms: u64) -> u64 {
        let now = self.clock.advance(ms);
        self.sync_timers();
        now
    }

    /// Returns once the timer thread has fired every deadline due by the clock's current reading.
    pub(crate) fn sync_timers(&self) {
        let Some(timer) = &self.timer else { return };
        let (ack, done) = mpsc::channel();
        if timer.send(Cmd::Sync(ack)).is_ok() {
            // An error means the timer thread has quit (shutdown): nothing more will fire.
            let _ = done.recv();
        }
    }
}

/// A handle that ends the daemon from another thread (the SIGTERM watcher).
#[derive(Clone)]
pub struct StopHandle(Arc<Shared>);

impl StopHandle {
    pub fn request(&self, kind: StopKind) {
        self.0.request_stop(kind);
    }
}

/// The timer thread's inbox over the daemon clock: real waits use `recv_timeout`; with the virtual clock time
/// moves only by `test.clock`, which sends `Sync`, so every wait is a plain `recv`.
struct TimerInbox {
    rx: Receiver<Cmd<Deadline>>,
    clock: Arc<DaemonClock>,
}

impl Inbox<Deadline> for TimerInbox {
    fn now_ms(&self) -> u64 {
        self.clock.mono_ms()
    }

    fn recv(&mut self) -> Recv<Deadline> {
        self.rx.recv().map_or(Recv::Closed, Recv::Cmd)
    }

    fn recv_until(&mut self, deadline_ms: u64) -> Recv<Deadline> {
        if self.clock.is_virtual() {
            return self.recv();
        }
        let wait = Duration::from_millis(deadline_ms.saturating_sub(self.now_ms()));
        match self.rx.recv_timeout(wait) {
            Ok(cmd) => Recv::Cmd(cmd),
            Err(RecvTimeoutError::Timeout) => Recv::Timeout,
            Err(RecvTimeoutError::Disconnected) => Recv::Closed,
        }
    }
}

/// Idle exit for [`Server::start_daemon`].
pub struct Lifecycle {
    pub clock: Arc<DaemonClock>,
    /// Live terminals and pending work at start.
    pub live_terminals: u32,
    pub pending: u32,
}

/// A bound, serving core socket. Dropping it drains: admission closes, clients get their queued frames within
/// [`DRAIN_GRACE`], then every socket is shut down. The socket file stays for the next lock holder.
pub struct Server {
    shared: Arc<Shared>,
    socket: PathBuf,
    accept: Option<JoinHandle<()>>,
    timer: Option<JoinHandle<()>>,
    _lock: CoreLock,
}

impl Server {
    /// Binds `config.socket` under `lock` and starts the accept thread. No idle exit: the server runs until a
    /// stop request.
    pub fn start(lock: CoreLock, config: Config) -> io::Result<Server> {
        let listener = bind(&lock, &config.socket)?;
        let socket = config.socket.clone();
        let shared = Arc::new(Shared::new(
            Hub::default(),
            config,
            Arc::new(DaemonClock::real()),
            None,
            None,
        ));
        Self::serve(lock, listener, shared, socket, None)
    }

    /// [`Server::start`] for the daemon: the idle deadline (60 s after the load last became idle) is measured on
    /// `life.clock` by a timer thread that sleeps until it, and ends the daemon with [`StopKind::Idle`]. Pushed
    /// settings and display facts are kept in memory only.
    pub fn start_daemon(lock: CoreLock, config: Config, life: Lifecycle) -> io::Result<Server> {
        Self::daemon(lock, config, life, None, None, None)
    }

    /// [`Server::start_daemon`] with `core.json`: the settings and display facts it carries from previous runs
    /// apply from the start, and every changed push is committed to it.
    pub fn start_persisted(lock: CoreLock, config: Config, life: Lifecycle, core: Arc<CoreFile>) -> io::Result<Server> {
        Self::daemon(lock, config, life, Some(core), None, None)
    }

    /// [`Server::start_persisted`] for `core serve`: new shells get the shell integration in `shell_dir` (the
    /// versioned core dir's, M1.T12) while the setting is on, terminals get the login-shell `PATH` of `probe` (run
    /// once at the daemon's start), and `project.*` runs on `projects` until [`Server::take_projects`].
    pub fn start_core(
        lock: CoreLock,
        config: Config,
        life: Lifecycle,
        core: Arc<CoreFile>,
        shell_dir: PathBuf,
        probe: Arc<Probe>,
        projects: Projects,
    ) -> io::Result<Server> {
        Self::daemon(lock, config, life, Some(core), Some((shell_dir, probe)), Some(projects))
    }

    fn daemon(
        lock: CoreLock,
        config: Config,
        life: Lifecycle,
        core: Option<Arc<CoreFile>>,
        terminals: Option<(PathBuf, Arc<Probe>)>,
        projects: Option<Projects>,
    ) -> io::Result<Server> {
        let listener = bind(&lock, &config.socket)?;
        let socket = config.socket.clone();
        let (tx, rx) = mpsc::channel();
        let hook = IdleHook {
            clock: Arc::clone(&life.clock),
            timer: tx.clone(),
        };
        let mut shared = Shared::new(
            Hub::with_idle(hook, life.live_terminals, life.pending),
            config,
            Arc::clone(&life.clock),
            Some(tx),
            terminals,
        );
        if let Some(core) = core {
            let (prefs, warnings) = core.prefs();
            for warning in &warnings {
                tracing::warn!(%warning, "ignoring a stored setting");
            }
            shared.prefs = Mutex::new(prefs);
            shared.core_file = Some(core);
        }
        *shared.projects.lock() = projects;
        let shared = Arc::new(shared);
        let timer = {
            let shared = Arc::clone(&shared);
            let mut inbox = TimerInbox { rx, clock: life.clock };
            thread::Builder::new()
                .name("zk-timer".to_owned())
                .stack_size(CLIENT_STACK)
                .spawn(move || {
                    timer::run(&mut inbox, |deadline| match deadline {
                        Deadline::Idle => {
                            if shared.hub.idle_expired() {
                                tracing::info!("idle for 60 s with no live terminals and no clients; exiting");
                                shared.request_stop(StopKind::Idle);
                            }
                        }
                        Deadline::Flush(WORKSPACE_FLUSH) => shared.projects.flush_due(),
                        Deadline::Flush(key) => shared.terminals.flush(key),
                    });
                })?
        };
        Self::serve(lock, listener, shared, socket, Some(timer))
    }

    fn serve(
        lock: CoreLock,
        listener: Listener,
        shared: Arc<Shared>,
        socket: PathBuf,
        timer: Option<JoinHandle<()>>,
    ) -> io::Result<Server> {
        let accept = {
            let shared = Arc::clone(&shared);
            thread::Builder::new()
                .name("zk-accept".to_owned())
                .stack_size(CLIENT_STACK)
                .spawn(move || accept_loop(&listener, &shared))
        };
        let mut server = Server {
            shared,
            socket,
            accept: None,
            timer,
            _lock: lock,
        };
        // On error, dropping `server` stops the timer thread.
        server.accept = Some(accept?);
        Ok(server)
    }

    /// A handle that requests a stop from another thread.
    pub fn stop_handle(&self) -> StopHandle {
        StopHandle(Arc::clone(&self.shared))
    }

    /// Takes the workspace model back for the drain (after [`Server::close_admission`]); a request still
    /// running finishes first.
    pub fn take_projects(&self) -> Option<Projects> {
        self.shared.projects.lock().take()
    }

    /// Closes admission: from now on every request is answered `busy`.
    pub fn close_admission(&self) {
        self.shared.draining.store(true, Ordering::Release);
    }

    /// Updates the live-terminal and pending counts that `core.status`, `restart_if_idle` and idle exit see.
    pub fn set_terminals(&self, live_terminals: u32, pending: u32) {
        self.shared.hub.set_terminals(live_terminals, pending);
    }

    /// Publishes an event to every subscribed client; returns its `seq`.
    pub fn publish(&self, body: &EventBody) -> u64 {
        self.shared.hub.publish(body)
    }

    /// Routes a `focus_requested` for a target in this daemon's environment to the attached app (a request
    /// with `focus:true`, D44). Returns whether it was sent; with no app it is dropped, never replayed later.
    pub fn request_focus(
        &self,
        project: Option<ProjectId>,
        worktree: Option<WorktreeId>,
        terminal: Option<TerminalId>,
    ) -> bool {
        let body = app::focus_requested(&self.shared.info.env.id, project, worktree, terminal);
        self.shared.hub.to_app(&body)
    }

    /// The settings in force: the app's last push (this run or a previous one), else the defaults.
    pub fn settings(&self) -> Settings {
        self.shared.prefs_now().0
    }

    /// The app's last display facts (this run or a previous one), for query replies while headless.
    pub fn display(&self) -> Option<Display> {
        self.shared.lock_prefs().display.clone()
    }

    /// The daemon's terminals.
    pub fn terminals(&self) -> &Terminals {
        &self.shared.terminals
    }

    /// Hangs up every terminal for a shutdown of `kind`; their attach streams close (`killed` for `core.stop`,
    /// else `lost`).
    pub fn hang_up(&self, kind: StopKind) {
        self.shared.terminals.hang_up(&hang_up_reason(kind));
    }

    /// Blocks until a client's `core.stop` or `core.restart` is accepted.
    pub fn wait_stop(&self) -> StopKind {
        let mut stop = self.shared.stop.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(kind) = *stop {
                return kind;
            }
            stop = self.shared.stopped.wait(stop).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Advances the daemon's virtual clock by `ms`; returns the new reading once every timer due by it has fired.
    /// The in-process form of the `test-hooks` wire method (tests drive idle exit with it in every build).
    pub fn advance_clock(&self, ms: u64) -> u64 {
        self.shared.advance_clock(ms)
    }

    /// Drains and stops serving (the same as dropping the server).
    pub fn shutdown(self) {}

    fn drain(&mut self) {
        self.shared.draining.store(true, Ordering::Release);
        // A server dropped without a daemon drain (tests) still leaves no program running.
        self.shared.terminals.hang_up(&hang_up_reason(StopKind::Restart));
        if let Some(timer) = self.timer.take() {
            if let Some(tx) = &self.shared.timer {
                let _ = tx.send(Cmd::Quit);
            }
            if timer.join().is_err() {
                tracing::error!("timer thread panicked");
            }
        }
        if let Some(accept) = self.accept.take() {
            // The accept thread checks `draining` after each accept; a connection of our own wakes it.
            match platform::sys_connect(&self.socket) {
                Ok(_) => {
                    if accept.join().is_err() {
                        tracing::error!("accept thread panicked");
                    }
                }
                Err(err) => tracing::warn!(%err, "cannot wake the accept thread; leaving it parked"),
            }
        }
        for queue in self.shared.hub.queues() {
            queue.close();
        }
        if !self.shared.hub.wait_empty(Instant::now() + DRAIN_GRACE) {
            for queue in self.shared.hub.queues() {
                queue.kill();
            }
            self.shared.hub.wait_empty(Instant::now() + DRAIN_GRACE);
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.drain();
    }
}

fn accept_loop(listener: &Listener, shared: &Arc<Shared>) {
    loop {
        let stream = match platform::sys_accept(listener) {
            Ok(stream) => stream,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => {
                if shared.draining.load(Ordering::Acquire) {
                    return;
                }
                tracing::warn!(%err, "accept failed");
                // A persistent failure (EMFILE) must not spin a core at 100 %.
                thread::sleep(Duration::from_millis(50));
                continue;
            }
        };
        if shared.draining.load(Ordering::Acquire) {
            let _ = platform::sys_shutdown(&stream);
            return;
        }
        if let Err(refused) = check_peer(platform::sys_peer_uid(&stream), shared.our_uid) {
            tracing::warn!(?refused, "refusing a connection from another user");
            let _ = platform::sys_shutdown(&stream);
            continue;
        }
        if let Err(err) = conn::spawn(stream, shared) {
            tracing::error!(%err, "cannot start client threads");
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::atomic::AtomicU32;

    use zookeepr_proto::handshake::Persistence;
    use zookeepr_proto::mgmt::StartClass;

    use super::*;
    use crate::core::info::{BUILD, env_info};

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "zks-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("temp dir");
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A stale socket at `path`; a hard link keeps its inode allocated, so a replacement never reuses the number.
    fn stale_socket(path: &Path) -> u64 {
        drop(UnixListener::bind(path).expect("bind"));
        std::fs::hard_link(path, path.with_extension("keep")).expect("pin inode");
        assert_eq!(
            UnixStream::connect(path).expect_err("stale").kind(),
            io::ErrorKind::ConnectionRefused
        );
        std::fs::metadata(path).expect("stale socket").ino()
    }

    #[test]
    fn peer_uid_mismatch_refused() {
        // AC-SEC-03 (unit, injected creds).
        assert_eq!(check_peer(Ok(1000), 1000), Ok(()));
        assert_eq!(
            check_peer(Ok(1001), 1000),
            Err(PeerRefused::OtherUser { peer: 1001, ours: 1000 })
        );
        assert_eq!(
            check_peer(Ok(0), 1000),
            Err(PeerRefused::OtherUser { peer: 0, ours: 1000 })
        );
        let unknown = check_peer(Err(io::Error::other("no creds")), 1000);
        assert!(matches!(unknown, Err(PeerRefused::Unknown(m)) if m.contains("no creds")));
    }

    #[test]
    fn unlink_only_with_core_lock() {
        // AC-CORE-06 (unit): a stale socket survives every attempt by a non-holder and is replaced by the holder.
        let tmp = Temp::new();
        let (lock_path, socket) = (tmp.0.join("core.lock"), tmp.0.join("core.sock"));
        let stale = stale_socket(&socket);

        let holder = CoreLock::try_acquire(&lock_path).expect("lock").expect("free");
        assert!(
            CoreLock::try_acquire(&lock_path).expect("lock").is_none(),
            "second holder"
        );
        assert_eq!(
            std::fs::metadata(&socket).expect("socket").ino(),
            stale,
            "non-holder touched the socket"
        );
        drop(holder);

        let lock = CoreLock::try_acquire(&lock_path)
            .expect("lock")
            .expect("free after drop");
        let listener = bind(&lock, &socket).expect("bind");
        let fresh = std::fs::metadata(&socket).expect("socket");
        assert_ne!(fresh.ino(), stale, "holder must replace the stale socket");
        assert_eq!(fresh.permissions().mode() & 0o777, 0o600, "owner-only socket");
        UnixStream::connect(&socket).expect("fresh socket accepts");
        drop(listener);
    }

    #[test]
    fn holder_never_deletes_what_is_not_a_socket() {
        assert_eq!(prebind(PathKind::Missing), Prebind::Bind);
        assert_eq!(prebind(PathKind::Socket), Prebind::UnlinkThenBind);
        assert_eq!(prebind(PathKind::Other), Prebind::Refuse);

        let tmp = Temp::new();
        let socket = tmp.0.join("core.sock");
        std::fs::write(&socket, b"keep").expect("file");
        let lock = CoreLock::try_acquire(&tmp.0.join("core.lock"))
            .expect("lock")
            .expect("free");
        let err = bind(&lock, &socket).expect_err("refused");
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&socket).expect("kept"), b"keep");

        let missing = tmp.0.join("fresh.sock");
        drop(bind(&lock, &missing).expect("bind on a free path"));
        assert_eq!(platform::sys_path_kind(&missing).expect("kind"), PathKind::Socket);
    }

    #[test]
    fn stop_request_keeps_the_first_kind() {
        let tmp = Temp::new();
        let lock = CoreLock::try_acquire(&tmp.0.join("core.lock"))
            .expect("lock")
            .expect("free");
        let info = DaemonInfo {
            proto: 1,
            build: BUILD.to_owned(),
            pid: 1,
            started_ms: 0,
            env: env_info(zookeepr_proto::layout::Platform::Linux, None, "/", None, 0),
            start_class: StartClass::Clean,
            safe_mode: false,
            persistence: Persistence::Durable,
            features: Vec::new(),
            warnings: Vec::new(),
            paths: serde_json::Map::new(),
        };
        let server = Server::start(
            lock,
            Config {
                socket: tmp.0.join("core.sock"),
                queue_cap: 1024,
                info,
            },
        )
        .expect("start");
        server.shared.request_stop(StopKind::Restart);
        server.shared.request_stop(StopKind::Stop);
        assert_eq!(server.wait_stop(), StopKind::Restart);
        server.shutdown();
    }
}
