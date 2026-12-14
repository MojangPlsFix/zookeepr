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
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use zookeepr_proto::msg::EventBody;

use super::clock::DaemonClock;
use super::conn::{self, CLIENT_STACK};
use super::hub::{Deadline, Hub, IdleHook};
use super::platform::{self, Listener, PathKind};
use crate::core::dispatch::StopKind;
use crate::core::info::DaemonInfo;
use crate::core::timer::{self, Cmd, Inbox, Recv};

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

/// State shared by the accept thread, the client threads and the timer thread.
pub(crate) struct Shared {
    pub(crate) hub: Hub,
    pub(crate) info: DaemonInfo,
    pub(crate) cap: usize,
    pub(crate) draining: AtomicBool,
    pub(crate) clock: Arc<DaemonClock>,
    /// The timer thread's inbox, when idle exit runs.
    timer: Option<Sender<Cmd<Deadline>>>,
    our_uid: u32,
    stop: Mutex<Option<StopKind>>,
    stopped: Condvar,
}

impl Shared {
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
        let shared = Arc::new(Shared {
            hub: Hub::default(),
            info: config.info,
            cap: config.queue_cap,
            draining: AtomicBool::new(false),
            clock: Arc::new(DaemonClock::real()),
            timer: None,
            our_uid: platform::sys_euid(),
            stop: Mutex::new(None),
            stopped: Condvar::new(),
        });
        Self::serve(lock, listener, shared, config.socket, None)
    }

    /// [`Server::start`] for the daemon: the idle deadline (60 s after the load last became idle) is measured on
    /// `life.clock` by a timer thread that sleeps until it, and ends the daemon with [`StopKind::Idle`].
    pub fn start_daemon(lock: CoreLock, config: Config, life: Lifecycle) -> io::Result<Server> {
        let listener = bind(&lock, &config.socket)?;
        let (tx, rx) = mpsc::channel();
        let hook = IdleHook {
            clock: Arc::clone(&life.clock),
            timer: tx.clone(),
        };
        let shared = Arc::new(Shared {
            hub: Hub::with_idle(hook, life.live_terminals, life.pending),
            info: config.info,
            cap: config.queue_cap,
            draining: AtomicBool::new(false),
            clock: Arc::clone(&life.clock),
            timer: Some(tx),
            our_uid: platform::sys_euid(),
            stop: Mutex::new(None),
            stopped: Condvar::new(),
        });
        let timer = {
            let shared = Arc::clone(&shared);
            let mut inbox = TimerInbox { rx, clock: life.clock };
            thread::Builder::new()
                .name("zk-timer".to_owned())
                .stack_size(CLIENT_STACK)
                .spawn(move || {
                    timer::run(&mut inbox, |Deadline::Idle| {
                        if shared.hub.idle_expired() {
                            tracing::info!("idle for 60 s with no live terminals and no clients; exiting");
                            shared.request_stop(StopKind::Idle);
                        }
                    });
                })?
        };
        Self::serve(lock, listener, shared, config.socket, Some(timer))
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

    /// Drains and stops serving (the same as dropping the server).
    pub fn shutdown(self) {}

    fn drain(&mut self) {
        self.shared.draining.store(true, Ordering::Release);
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
