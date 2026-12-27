//! The client side of `zookeepr::ipc` (M1.D5; D10, D11, D43, PLAN §Autostart, §Detaching per OS): connect to
//! the instance socket and, for unmanaged callers, autostart the daemon from its versioned copy, detached.
//! Endpoint resolution, autostart and the launcher exist only here; the app reaches every environment through
//! `zookeepr core connect`.
//!
//! Decisions are pure: `policy` (the errno table and the autostart sequence over [`LaunchIo`]), `versions`
//! (copy naming, the collector's choice), `detach` (env allowlist, `systemd-run` argv, Windows flags) and
//! `backoff` (the reconnect schedule). This module and `copy` are the IO shell; syscalls are in `platform`.

pub mod backoff;
pub mod copy;
pub mod detach;
mod failure;
pub mod policy;
pub mod versions;

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use zookeepr_proto::layout::{ENV_KEYS, Env, Layout};

pub(crate) use failure::ENDS;
pub use policy::{Caller, LaunchError, LaunchIo, SpawnError, decide, ensure_daemon};

use super::platform::{self, Stream};
use super::server::CoreLock;
use detach::{LOGIN_KEYS, SESSION_KEYS, WSL_KEYS};

/// The fault switch of `test-hooks` builds; `connect.eperm` makes every connect fail with `EPERM`.
pub const FAULT_HOOK: &str = "ZOOKEEPR_TEST_FAULT";
const FAULT_CONNECT_EPERM: &str = "connect.eperm";

/// The product version of the versioned copy's `<ver>`.
pub use crate::core::info::VERSION;

/// This executable's build, `<ver>+<hash8>` ([`copy::exe_build`]), worked out once: what the daemon reports in
/// `welcome`, `core.status` and `core.json`, and what `--version` prints. The bare version when the executable
/// cannot be read.
pub fn own_build() -> &'static str {
    static BUILD: LazyLock<String> = LazyLock::new(|| {
        std::env::current_exe()
            .and_then(|exe| copy::exe_build(&exe, VERSION))
            .unwrap_or_else(|err| {
                tracing::warn!(%err, "cannot read this executable for its build");
                VERSION.to_owned()
            })
    });
    &BUILD
}

/// What a detached start runs; the platform turns it into a transient user service, a double-fork `setsid` or a
/// breakaway `CreateProcessW`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DaemonCommand {
    pub bin: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// The complete environment on Unix; overrides on top of the inherited one on Windows.
    pub env: Vec<(String, String)>,
    /// stdout and stderr go here (append); stdin is the null device.
    pub log: PathBuf,
}

/// The caller's environment as far as the launcher reads it: the layout keys, the allowlisted session facts, the SSH
/// login and, in `test-hooks` builds, the fault switch. Values that are not Unicode are left out. `$XDG_RUNTIME_DIR` is the
/// user's own, also where an SSH login names another's.
pub fn caller_env() -> Env {
    let mut env = Env::new();
    let hooks: &[&str] = if cfg!(feature = "test-hooks") {
        &[FAULT_HOOK]
    } else {
        &[]
    };
    let keys = ENV_KEYS.iter().chain(&SESSION_KEYS).chain(&WSL_KEYS);
    for &key in keys.chain(&LOGIN_KEYS).chain(hooks) {
        if let Ok(value) = std::env::var(key) {
            env.insert(key, &value);
        }
    }
    if let Some(own) = platform::sys_own_runtime_dir(&env) {
        env.insert("XDG_RUNTIME_DIR", &own);
    }
    env
}

/// Connects to the instance at `layout` as the caller `env` describes (managed when `ZOOKEEPR_SOCKET` is
/// set), autostarting a daemon from a versioned copy of `source` when allowed.
pub fn connect(layout: &Layout, env: &Env, source: &Path) -> Result<Stream, LaunchError> {
    let caller = Caller::from_socket_var(env.get("ZOOKEEPR_SOCKET"));
    ensure_daemon(
        &mut RealIo::new(layout, env, source),
        caller,
        &layout.socket.to_string_lossy(),
    )
}

/// Connects, starting the daemon whatever the caller (`core restart` starting its own build).
pub fn start(layout: &Layout, env: &Env, source: &Path) -> Result<Stream, LaunchError> {
    ensure_daemon(
        &mut RealIo::new(layout, env, source),
        Caller::Unmanaged,
        &layout.socket.to_string_lossy(),
    )
}

/// The app came over SSH to the core at the other end of `core`. Where that core and its terminals would end with the last
/// logout, a `core keepalive` stays in this login's session, and so the session, the user's systemd manager and the
/// core's unit stay, until the core ends. A core has one; the next is refused and ends.
pub fn keep_login(layout: &Layout, env: &Env, exe: &Path, core: &Stream) {
    if !platform::sys_core_needs_login(env, core) {
        return;
    }
    let started = platform::sys_spawn_daemon(&DaemonCommand {
        bin: exe.to_owned(),
        args: vec!["core".to_owned(), "keepalive".to_owned()],
        cwd: PathBuf::from("/"),
        env: detach::daemon_env(layout, env, &[], answers),
        log: PathBuf::from("/dev/null"),
    });
    if let Err(err) = started {
        eprintln!("zookeepr core connect: terminals may end with this connection: {err:?}");
    }
}

/// `zookeepr core detach <args>`: starts `zookeepr <args>` and ends. An error is a line in the daemon's log. The exit code.
pub fn run_detach(args: &[std::ffi::OsString]) -> i32 {
    if let Err(err) = platform::sys_detach(args) {
        eprintln!("zookeepr core detach: {err}");
        return policy::EXIT_TRANSPORT;
    }
    0
}

/// The held `spawn.lock`, released on drop (and by the OS on exit).
#[derive(Debug)]
pub struct SpawnLock {
    _file: File,
}

/// Takes the lock at `path` without waiting; `None` while a launcher holds it.
pub(super) fn try_lock(path: &Path) -> io::Result<Option<SpawnLock>> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(SpawnLock { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(err)) => Err(err),
    }
}

/// `connect` to `socket` as the caller `env` describes, or the `test-hooks` fault in its place.
pub fn connect_socket(env: &Env, socket: &Path) -> io::Result<Stream> {
    if cfg!(feature = "test-hooks") && env.get(FAULT_HOOK) == Some(FAULT_CONNECT_EPERM) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Operation not permitted (FAULT connect.eperm)",
        ));
    }
    platform::sys_connect(socket)
}

/// Whether something accepts connections on `socket`.
pub(super) fn answers(socket: &Path) -> bool {
    platform::sys_connect(socket).is_ok()
}

/// The real launcher effects.
pub struct RealIo<'a> {
    layout: &'a Layout,
    env: &'a Env,
    source: &'a Path,
    origin: Instant,
    copy: Option<copy::VersionedCopy>,
    /// How long `core.log` was when the core was started.
    log_from: u64,
}

impl<'a> RealIo<'a> {
    pub fn new(layout: &'a Layout, env: &'a Env, source: &'a Path) -> Self {
        RealIo {
            layout,
            env,
            source,
            origin: Instant::now(),
            copy: None,
            log_from: 0,
        }
    }

    /// The `test-hooks` bootstrap file's `[env]` entries; release builds never open it (AC-CORE-48).
    fn bootstrap(&self) -> Vec<(String, String)> {
        if !cfg!(feature = "test-hooks") {
            return Vec::new();
        }
        self.layout
            .home
            .as_ref()
            .and_then(|home| fs::read_to_string(home.join("test").join("bootstrap.toml")).ok())
            .map(|text| detach::parse_bootstrap(&text))
            .unwrap_or_default()
    }
}

impl LaunchIo for RealIo<'_> {
    type Conn = Stream;
    type Lock = SpawnLock;

    fn connect(&mut self) -> io::Result<Stream> {
        connect_socket(self.env, &self.layout.socket)
    }

    fn try_spawn_lock(&mut self) -> io::Result<Option<SpawnLock>> {
        crate::layout::prepare_state_dir(self.layout)?;
        try_lock(&self.layout.spawn_lock())
    }

    fn prepare(&mut self) -> io::Result<()> {
        let copy = copy::ensure(self.layout, VERSION, self.source)?;
        if let Err(err) = copy::collect(self.layout, &copy) {
            tracing::warn!(core = %self.layout.core.display(), %err, "cannot collect old core copies");
        }
        self.copy = Some(copy);
        Ok(())
    }

    fn predecessor_gone(&mut self) -> io::Result<bool> {
        if CoreLock::try_acquire(&self.layout.core_lock())?.is_none() {
            return Ok(false);
        }
        Ok(!platform::sys_service_busy(&self.layout.unit_prefix(), self.env)?)
    }

    fn spawn(&mut self) -> Result<(), SpawnError> {
        let copy = self
            .copy
            .take()
            .ok_or_else(|| io::Error::other("spawn before prepare"))?;
        platform::sys_unlink_stale_socket(&self.layout.socket)?;
        let env = detach::daemon_env(self.layout, self.env, &self.bootstrap(), answers);
        self.log_from = fs::metadata(self.layout.core_log()).map_or(0, |log| log.len());
        let cmd = DaemonCommand {
            bin: copy.bin,
            args: platform::SERVE_ARGS.iter().map(|&arg| arg.to_owned()).collect(),
            cwd: copy.dir,
            env,
            log: self.layout.core_log(),
        };
        platform::sys_start_detached(&self.layout.unit_name(&copy.key), self.env, &cmd)
    }

    fn spawn_failure(&mut self) -> Option<String> {
        failure::told(&self.layout.core_log(), self.log_from)
    }

    fn now(&self) -> Duration {
        self.origin.elapsed()
    }

    fn sleep(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}
