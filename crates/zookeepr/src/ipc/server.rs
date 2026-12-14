//! `zookeepr core serve` (PLAN §Autostart 2, §Security, §Threading model): `core.lock`, the owner-only bind,
//! the `SO_PEERCRED` check, the accept thread and the drain on `core.stop` / `core.restart`.
//!
//! Only the holder of `core.lock` may touch the socket path: a [`CoreLock`] is the proof [`bind`] requires, so
//! a losing `core serve` can never unlink a live daemon's socket (Orca's rule, D10).

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use zookeepr_proto::handshake::Persistence;
use zookeepr_proto::layout::Layout;
use zookeepr_proto::mgmt::StartClass;
use zookeepr_proto::msg::EventBody;

use super::conn::{self, CLIENT_STACK};
use super::hub::Hub;
use super::platform::{self, Listener, PathKind};
use crate::core::dispatch::StopKind;
use crate::core::info::{BUILD, DaemonInfo, PROTO_HOOK, env_info, layout_paths, proto_override};
use crate::core::queue::{QUEUE_CAP_HOOK, queue_cap};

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

/// State shared by the accept thread and the client threads.
pub(crate) struct Shared {
    pub(crate) hub: Hub,
    pub(crate) info: DaemonInfo,
    pub(crate) cap: usize,
    pub(crate) draining: AtomicBool,
    our_uid: u32,
    stop: Mutex<Option<StopKind>>,
    stopped: Condvar,
}

impl Shared {
    /// Records the first accepted `core.stop` / `core.restart` and wakes [`Server::wait_stop`].
    pub(crate) fn request_stop(&self, kind: StopKind) {
        let mut stop = self.stop.lock().unwrap_or_else(PoisonError::into_inner);
        stop.get_or_insert(kind);
        self.stopped.notify_all();
    }
}

/// A bound, serving core socket. Dropping it drains: admission closes, clients get their queued frames within
/// [`DRAIN_GRACE`], then every socket is shut down. The socket file stays for the next lock holder.
pub struct Server {
    shared: Arc<Shared>,
    socket: PathBuf,
    accept: Option<JoinHandle<()>>,
    _lock: CoreLock,
}

impl Server {
    /// Binds `config.socket` under `lock` and starts the accept thread.
    pub fn start(lock: CoreLock, config: Config) -> io::Result<Server> {
        let listener = bind(&lock, &config.socket)?;
        let shared = Arc::new(Shared {
            hub: Hub::default(),
            info: config.info,
            cap: config.queue_cap,
            draining: AtomicBool::new(false),
            our_uid: platform::sys_euid(),
            stop: Mutex::new(None),
            stopped: Condvar::new(),
        });
        let accept = {
            let shared = Arc::clone(&shared);
            thread::Builder::new()
                .name("zk-accept".to_owned())
                .stack_size(CLIENT_STACK)
                .spawn(move || accept_loop(&listener, &shared))?
        };
        Ok(Server {
            shared,
            socket: config.socket,
            accept: Some(accept),
            _lock: lock,
        })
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

/// A `test-hooks` override, read only in builds with that feature.
fn hook(name: &str) -> Option<String> {
    if cfg!(feature = "test-hooks") {
        std::env::var(name).ok()
    } else {
        None
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The daemon's self-description for `layout`, from the process env.
fn daemon_info(layout: &Layout) -> DaemonInfo {
    let var = |key: &str| std::env::var(key).ok();
    let home = var("HOME").or_else(|| var("USERPROFILE")).unwrap_or_default();
    DaemonInfo {
        proto: proto_override(hook(PROTO_HOOK).as_deref()),
        build: BUILD.to_owned(),
        pid: std::process::id(),
        started_ms: now_ms(),
        env: env_info(
            layout.platform,
            var("WSL_DISTRO_NAME").as_deref(),
            &home,
            var("SHELL").as_deref(),
            platform::sys_euid(),
        ),
        // Start classification and safe mode arrive with M1.D7.
        start_class: StartClass::Clean,
        safe_mode: false,
        persistence: Persistence::Durable,
        features: Vec::new(),
        warnings: Vec::new(),
        paths: layout_paths(layout),
    }
}

/// `zookeepr core serve`: the process exit code. A busy `core.lock` means another daemon serves: exit 0.
pub fn run() -> i32 {
    let layout = match crate::layout::resolve_current() {
        Ok(layout) => layout,
        Err(err) => {
            eprintln!("zookeepr core serve: {err}");
            return 1;
        }
    };
    if let Err(err) = std::fs::create_dir_all(&layout.state) {
        eprintln!("zookeepr core serve: {}: {err}", layout.state.display());
        return 1;
    }
    let lock = match CoreLock::try_acquire(&layout.core_lock()) {
        Ok(Some(lock)) => lock,
        Ok(None) => return 0,
        Err(err) => {
            eprintln!("zookeepr core serve: {}: {err}", layout.core_lock().display());
            return 1;
        }
    };
    if let Err(err) = crate::log::init_daemon(&layout.state) {
        eprintln!("zookeepr core serve: logging disabled: {err}");
    }
    if let Err(err) = crate::layout::prepare_run_dir(&layout) {
        tracing::error!(%err, "cannot use the run dir");
        eprintln!("zookeepr core serve: {err}");
        return 1;
    }
    let config = Config {
        socket: layout.socket.clone(),
        queue_cap: queue_cap(hook(QUEUE_CAP_HOOK).as_deref()),
        info: daemon_info(&layout),
    };
    let server = match Server::start(lock, config) {
        Ok(server) => server,
        Err(err) => {
            tracing::error!(%err, socket = %layout.socket.display(), "cannot bind the core socket");
            eprintln!("zookeepr core serve: {}: {err}", layout.socket.display());
            return 1;
        }
    };
    tracing::info!(pid = std::process::id(), socket = %layout.socket.display(), "core serve started");
    let kind = server.wait_stop();
    server.shutdown();
    tracing::info!(?kind, "core serve exiting");
    0
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::atomic::AtomicU32;

    use super::*;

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

    #[test]
    fn hooks_are_ignored_without_the_feature() {
        if !cfg!(feature = "test-hooks") {
            assert_eq!(hook("PATH"), None);
        }
        assert!(now_ms() > 1_700_000_000_000);
    }
}
