//! The core socket server (PLAN §Autostart 2, §Security, §Threading model): `core.lock`, the owner-only bind,
//! the `SO_PEERCRED` check, the accept thread, the idle timer thread and the connection drain. The daemon's
//! start and shutdown sequences live in `daemon`.
//!
//! Only the holder of `core.lock` may touch the socket path: a [`CoreLock`] is the proof [`bind`] requires, so
//! a losing `core serve` can never unlink a live daemon's socket (Orca's rule, D10).

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use zookeepr_proto::ids::{ProjectId, TerminalId, WorktreeId};
use zookeepr_proto::msg::{Display, EventBody, Settings};

use super::clock::DaemonClock;
use super::conn::{self, CLIENT_STACK};
use super::core_file::CoreFile;
use super::hub::{Deadline, Hub, IdleHook};
use super::keeper::Shell;
use super::platform::{self, Listener, PathKind};
use super::resumer::Resumer;
use crate::agent::sys::Agents;
use crate::agent::update::sys::Service as Updates;
use crate::core::app;
use crate::core::dispatch::StopKind;
use crate::core::info::DaemonInfo;
use crate::core::lifecycle::hang_up_reason;
use crate::core::ops::Ops;
use crate::core::settings::Prefs;
use crate::core::startup::Run;
use crate::core::timer::{self, Cmd, Inbox, Recv};
use crate::env::Probe;
use crate::term::registry::Terminals;
use crate::term::{Host, Records, Watch};

mod facts;
mod follow;
mod git;
mod holding;
mod model;
mod records;
mod setup;
mod usage;

use crate::git::search::Search;
use crate::usage::Usage;
pub(crate) use git::CLOSE_WAIT;
use git::Git;
pub use model::Projects;
use model::{Model, WORKSPACE_FLUSH};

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

/// `test-hooks` seam: every peer is seen as this uid, so the refusal runs on the real socket without a second user.
pub const PEER_UID_HOOK: &str = "ZOOKEEPR_TEST_PEER_UID";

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

/// State shared by the accept thread, the client threads and the timer thread.
pub(crate) struct Shared {
    pub(crate) hub: Arc<Hub>,
    /// The daemon's terminals (their host is `hub`).
    pub(crate) terminals: Terminals,
    pub(crate) info: DaemonInfo,
    pub(crate) cap: usize,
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
    /// Project resolution, worktree listings and the refresh triggers (M2.G2–G5).
    pub(crate) git: Arc<Git>,
    keeper: Shell,
    /// Long operations of the last 10 min (`worktree.create`, `worktree.remove`).
    pub(crate) ops: Mutex<Ops<Box<dyn FnMut() -> u32 + Send>>>,
    /// The `test-hooks` hold points (none in other builds).
    pub(crate) holds: Arc<super::hold::Holds>,
    /// Harness lookup, the cached Codex probe and launch plans (M3.A4–A6).
    pub(crate) agents: Arc<Agents>,
    /// Auto-resume and safe mode (M3.A8, M3.A9).
    pub(crate) resumer: Arc<Resumer>,
    /// The usage readings and their `usage.json` (M4.Q3, Q13).
    pub(crate) usage: Arc<Usage>,
    /// The harnesses' versions and updates.
    pub(crate) updates: Updates,
    /// The agents' setup: skill and session hook (D41, D47).
    pub(crate) setup: setup::Setup,
}

impl Shared {
    pub(super) fn new(
        hub: Hub,
        config: Config,
        clock: Arc<DaemonClock>,
        timer: Option<Sender<Cmd<Deadline>>>,
        terminals: Option<(PathBuf, Arc<Probe>)>,
    ) -> Self {
        let hub = Arc::new(hub);
        let probe = terminals.as_ref().map(|(_, probe)| Arc::clone(probe));
        let wsl = config.info.env.kind == zookeepr_proto::handshake::EnvKind::Wsl;
        let agents = Arc::new(Agents::new(probe.clone(), wsl));
        let setup = setup::Setup::new(PathBuf::from(&config.info.env.home), probe.clone(), &agents);
        let facts = facts::term_facts(&config.info, &config.socket, terminals, &hub);
        let usage = Arc::new(usage::service(&facts.env, &hub, &clock));
        let known = Arc::clone(&agents);
        let search = Search::new(probe, wsl, Box::new(move || known.terminal_path()));
        let git = Arc::new(Git::new(search, !clock.is_virtual()));
        let projects = Arc::new(Model::new(Arc::clone(&hub), Arc::clone(&git)));
        hub.set_safe_mode(config.info.safe_mode);
        hub.set_ends(|ends| ends.session = config.info.logout_ends);
        let resumer = Arc::new(Resumer::new(Arc::clone(&hub), Arc::clone(&clock), config.info.clone()));
        let terminals = Terminals::new(
            Arc::clone(&hub) as Arc<dyn Host>,
            facts,
            Arc::clone(&projects) as Arc<dyn Records>,
        );
        terminals.set_watch(Arc::clone(&resumer) as Arc<dyn Watch>);
        Shared {
            terminals,
            hub,
            info: config.info,
            cap: config.queue_cap,
            clock,
            timer,
            our_uid: platform::sys_euid(),
            stop: Mutex::new(None),
            stopped: Condvar::new(),
            prefs: Mutex::new(Prefs::default()),
            core_file: None,
            projects,
            git,
            keeper: Shell::off(),
            ops: Mutex::new(Ops::new(Box::new(crate::model::random_ids()))),
            holds: Arc::new(super::hold::Holds::from_env()),
            agents,
            resumer,
            usage,
            updates: Updates::default(),
            setup,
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
        self.usage.sync();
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
        if kind == StopKind::Signal {
            self.0.terminals.system_stops();
        }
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
    /// The bound socket until [`Server::open`] hands it to the accept thread.
    listener: Option<Listener>,
    accept: Option<JoinHandle<()>>,
    timer: Option<JoinHandle<()>>,
    lock: Option<CoreLock>,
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
        Self::opened(Self::serve(lock, listener, shared, socket, None)?)
    }

    /// [`Server::start`] for the daemon: the idle deadline (60 s after the load last became idle) is measured on
    /// `life.clock` by a timer thread that sleeps until it, and ends the daemon with [`StopKind::Idle`]. Pushed
    /// settings and display facts are kept in memory only.
    pub fn start_daemon(lock: CoreLock, config: Config, life: Lifecycle) -> io::Result<Server> {
        Self::opened(Self::daemon(lock, config, life, None, None, None, Shell::off())?)
    }

    /// [`Server::start_daemon`] with `core.json`: the settings and display facts it carries from previous runs
    /// apply from the start, and every changed push is committed to it.
    pub fn start_persisted(lock: CoreLock, config: Config, life: Lifecycle, core: Arc<CoreFile>) -> io::Result<Server> {
        Self::opened(Self::daemon(lock, config, life, Some(core), None, None, Shell::off())?)
    }

    /// [`Server::start_persisted`] for `core serve`: new shells get the shell integration in `terms.0` (M1.T12)
    /// while the setting is on, terminals the login-shell `PATH` of the probe `terms.1`, `project.*` runs on
    /// `projects` until [`Server::take_projects`], and `keeper` keeps a WSL distro running. Bound, it serves
    /// nothing until [`Server::open`]: the start plans its resume first ([`Server::resume_start`]).
    pub fn start_core(
        lock: CoreLock,
        config: Config,
        life: Lifecycle,
        core: Arc<CoreFile>,
        terms: (PathBuf, Arc<Probe>),
        projects: Projects,
        keeper: Shell,
    ) -> io::Result<Server> {
        facts::install_serving()?;
        Self::daemon(lock, config, life, Some(core), Some(terms), Some(projects), keeper)
    }

    fn daemon(
        lock: CoreLock,
        config: Config,
        life: Lifecycle,
        core: Option<Arc<CoreFile>>,
        terminals: Option<(PathBuf, Arc<Probe>)>,
        projects: Option<Projects>,
        keeper: Shell,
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
        shared.projects.keep_closed(shared.prefs_now().0.closed);
        shared.hub.arm_keeper(keeper.deadline());
        shared.keeper = keeper;
        let shared = Arc::new(shared);
        shared.usage.start(shared.prefs_now().0.usage);
        let timer = {
            let shared = Arc::clone(&shared);
            let mut inbox = TimerInbox { rx, clock: life.clock };
            let wsl = shared.info.env.kind == zookeepr_proto::handshake::EnvKind::Wsl;
            thread::Builder::new()
                .name("zk-timer".to_owned())
                .stack_size(CLIENT_STACK)
                .spawn(move || {
                    timer::run(&mut inbox, |deadline| match deadline {
                        // Its keeper holds the distro, without which a detached tmux ends.
                        Deadline::Idle if wsl && !shared.terminals.detached().programs.is_empty() => {
                            shared.hub.stay_idle();
                        }
                        Deadline::Idle => {
                            if shared.hub.close_if_idle() {
                                tracing::info!("idle for 60 s with no live terminals and no clients; exiting");
                                shared.request_stop(StopKind::Idle);
                            }
                        }
                        Deadline::Flush(WORKSPACE_FLUSH) => shared.projects.flush_due(),
                        Deadline::Flush(key) => shared.terminals.flush(key),
                        Deadline::Keeper => shared.keeper.tick(&shared),
                        Deadline::Git => shared.git.tick(&shared),
                        Deadline::Resume => Resumer::wake(&shared),
                        Deadline::Wait => shared.hub.wait_due(shared.clock.mono_ms()),
                        Deadline::Loss => shared.settle_losses(),
                        Deadline::Usage => shared.usage.tick(),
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
        shared.git.bind(&shared);
        Ok(Server {
            shared,
            socket,
            listener: Some(listener),
            accept: None,
            timer,
            lock: Some(lock),
        })
    }

    /// `server`, serving at once: every server but `core serve`'s, which opens once its resume is planned.
    fn opened(mut server: Server) -> io::Result<Server> {
        // On error, dropping `server` stops the timer thread.
        server.open()?;
        Ok(server)
    }

    /// Starts accepting connections: from now on requests are served. A no-op once open.
    pub fn open(&mut self) -> io::Result<()> {
        let Some(listener) = self.listener.take() else {
            return Ok(());
        };
        let shared = Arc::clone(&self.shared);
        let accept = thread::Builder::new()
            .name("zk-accept".to_owned())
            .stack_size(CLIENT_STACK)
            .spawn(move || accept_loop(&listener, &shared))?;
        self.accept = Some(accept);
        Ok(())
    }

    /// Auto-resume at daemon start, once bound and before [`Server::open`] serves (PLAN §Autostart 3.v), so no
    /// request interleaves with the plan: nothing in `safe_mode`. Until then the lost terminals count as
    /// pending work (`Lifecycle::pending`). First pasted files that no record names go.
    /// `ended`: the runs a boot since the last core ended.
    pub fn resume_start(&self, safe_mode: bool, ended: Vec<Run>) {
        self.shared.terminals.sweep_files();
        self.shared.resumer.start(&self.shared, safe_mode, ended);
        self.shared.setup.sync(self.shared.prefs_now().0.resume.harness_hooks);
        super::command::look(&self.shared);
    }

    /// A handle that requests a stop from another thread.
    pub fn stop_handle(&self) -> StopHandle {
        StopHandle(Arc::clone(&self.shared))
    }

    /// Takes the workspace model back for the drain (after [`Server::close_admission`]); a request still
    /// running finishes first.
    pub fn take_projects(&self) -> Option<Projects> {
        self.shared.projects.take()
    }

    /// Closes admission (`Shared::close_admission`).
    pub fn close_admission(&self) {
        self.shared.close_admission();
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
    /// with `focus:true`, D44). Returns whether a window was asked; with no app it is dropped, never replayed later.
    pub fn request_focus(
        &self,
        project: Option<ProjectId>,
        worktree: Option<WorktreeId>,
        terminal: Option<TerminalId>,
    ) -> bool {
        let body = app::focus_requested(&self.shared.info.env.id, project, worktree, terminal);
        self.shared.hub.ask_focus(&body)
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

    /// Hangs up every terminal for a shutdown of `kind`; their attach streams close ([`hang_up_reason`]).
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

    /// [`Server::shutdown`] for `core serve`: `core.lock` stays taken until this process ends, so a successor
    /// starts only once the whole process is gone, not while it still waits for children (AC-UPG-13).
    pub fn shutdown_for_exit(mut self) {
        // Never closed: the OS releases it with the process.
        std::mem::forget(self.lock.take());
    }

    /// Starts saving the usage readings through `store` (`usage.json`), first taking what `file` holds.
    pub fn attach_usage(
        &self,
        store: Arc<dyn crate::usage::Committer>,
        file: Option<crate::usage::store::UsageFile>,
        claude_root: Option<std::path::PathBuf>,
    ) {
        self.shared.usage.attach(store, file, claude_root);
    }

    /// The daemon's hold points (the usage fixture transport waits on one).
    #[cfg(feature = "test-hooks")]
    pub fn holds(&self) -> Arc<super::hold::Holds> {
        Arc::clone(&self.shared.holds)
    }

    /// Tells the app about newly kept errors from now on.
    pub fn tell_errors(&self) {
        crate::errors::tell(Arc::clone(&self.shared.hub));
    }

    /// The harnesses' versions and updates.
    pub fn updates(&self) -> &Updates {
        &self.shared.updates
    }

    /// Registers the usage providers this daemon runs (the credential roots of its layout).
    pub fn register_usage(&self, providers: crate::usage::provider::Providers) {
        self.shared.usage.register(providers);
    }

    fn drain(&mut self) {
        self.shared.hub.close_admission();
        self.shared.git.stop();
        self.shared.usage.stop();
        self.shared.usage.flush();
        self.shared.updates.close();
        self.shared.projects.clones.close();
        self.shared.terminals.close_starts();
        self.shared.resumer.close();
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
            // The accept thread checks the hub's admission after each accept; a connection of our own wakes it.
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
    // Whoever is refused tries again within moments: said once, not once a try.
    let mut refusing = false;
    loop {
        let stream = match platform::sys_accept(listener) {
            Ok(stream) => stream,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => {
                if shared.hub.draining() {
                    return;
                }
                tracing::warn!(%err, "accept failed");
                // A persistent failure (EMFILE) must not spin a core at 100 %.
                thread::sleep(Duration::from_millis(50));
                continue;
            }
        };
        if shared.hub.draining() {
            let _ = platform::sys_shutdown(&stream);
            return;
        }
        let peer = match crate::ipc::daemon::hook(PEER_UID_HOOK).and_then(|v| v.parse::<u32>().ok()) {
            Some(uid) => Ok(uid),
            None => platform::sys_peer_uid(&stream),
        };
        if let Err(refused) = check_peer(peer, shared.our_uid) {
            tracing::warn!(?refused, "peer_uid_mismatch: refusing a connection from another user");
            let _ = platform::sys_shutdown(&stream);
            continue;
        }
        let started = conn::spawn(stream, shared);
        if let Err(err) = &started
            && !refusing
        {
            tracing::error!(%err, "cannot start client threads");
        }
        refusing = started.is_err();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::atomic::{AtomicU32, Ordering};

    use zookeepr_proto::handshake::Persistence;
    use zookeepr_proto::mgmt::StartClass;

    use super::*;
    use crate::core::info::{VERSION, env_info};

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
            build: VERSION.to_owned(),
            pid: 1,
            started_ms: 0,
            env: env_info(zookeepr_proto::layout::Platform::Linux, None, "/", None, 0),
            start_class: StartClass::Clean,
            safe_mode: false,
            logout_ends: false,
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
        server.shared.request_stop(StopKind::Stop {
            resume: false,
            for_good: false,
            removed: false,
        });
        assert_eq!(server.wait_stop(), StopKind::Restart);
        server.shutdown();
    }
}
