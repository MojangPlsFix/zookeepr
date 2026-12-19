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
pub mod policy;
pub mod versions;

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use zookeepr_proto::layout::{ENV_KEYS, Env, Layout};

pub use policy::{Caller, LaunchError, LaunchIo, SpawnError, ensure_daemon};

use super::platform::{self, Stream};
use super::server::CoreLock;
use detach::{Detach, SESSION_KEYS, WSL_KEYS};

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

/// What a direct (non-systemd) spawn starts; the platform turns it into a double-fork `setsid` or a breakaway
/// `CreateProcessW`.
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

/// The caller's environment as far as the launcher reads it: the layout keys, the allowlisted session facts
/// and, in `test-hooks` builds, the fault switch. Values that are not Unicode are left out.
pub fn caller_env() -> Env {
    let mut env = Env::new();
    let hooks: &[&str] = if cfg!(feature = "test-hooks") {
        &[FAULT_HOOK]
    } else {
        &[]
    };
    for &key in ENV_KEYS.iter().chain(&SESSION_KEYS).chain(&WSL_KEYS).chain(hooks) {
        if let Ok(value) = std::env::var(key) {
            env.insert(key, &value);
        }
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

/// The held `spawn.lock`, released on drop (and by the OS on exit).
#[derive(Debug)]
pub struct SpawnLock {
    _file: File,
}

fn try_lock(path: &Path) -> io::Result<Option<SpawnLock>> {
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

/// The real launcher effects.
pub struct RealIo<'a> {
    layout: &'a Layout,
    env: &'a Env,
    source: &'a Path,
    origin: Instant,
    copy: Option<copy::VersionedCopy>,
}

impl<'a> RealIo<'a> {
    pub fn new(layout: &'a Layout, env: &'a Env, source: &'a Path) -> Self {
        RealIo {
            layout,
            env,
            source,
            origin: Instant::now(),
            copy: None,
        }
    }

    fn systemd(&self) -> Detach {
        detach::choose(detach::systemd_private(self.layout.platform, self.env).is_some_and(|p| p.exists()))
    }

    /// `systemctl`/`systemd-run` reach the user manager through the caller's runtime dir.
    fn systemd_tool(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        if let Some(rt) = self.env.get("XDG_RUNTIME_DIR") {
            cmd.env("XDG_RUNTIME_DIR", rt);
        }
        cmd.stdin(Stdio::null());
        cmd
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

    fn spawn_systemd(&self, copy: &copy::VersionedCopy, env: &[(String, String)]) -> Result<(), SpawnError> {
        let argv = detach::systemd_argv(&self.layout.unit_name(&copy.key), &copy.bin, env, &["core", "serve"]);
        let out = self.systemd_tool(&argv[0]).args(&argv[1..]).output()?;
        if out.status.success() {
            return Ok(());
        }
        Err(SpawnError::Failed(io::Error::other(format!(
            "systemd-run exited with {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))))
    }
}

impl LaunchIo for RealIo<'_> {
    type Conn = Stream;
    type Lock = SpawnLock;

    fn connect(&mut self) -> io::Result<Stream> {
        if cfg!(feature = "test-hooks") && self.env.get(FAULT_HOOK) == Some(FAULT_CONNECT_EPERM) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Operation not permitted (FAULT connect.eperm)",
            ));
        }
        platform::sys_connect(&self.layout.socket)
    }

    fn try_spawn_lock(&mut self) -> io::Result<Option<SpawnLock>> {
        fs::create_dir_all(&self.layout.state)?;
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
        if self.systemd() == Detach::Direct {
            return Ok(true);
        }
        let listing = self
            .systemd_tool("systemctl")
            .args(detach::list_units_argv(&self.layout.unit_prefix()))
            .output();
        match listing {
            Ok(out) => Ok(!detach::units_busy(&String::from_utf8_lossy(&out.stdout))),
            // No systemctl: `spawn` falls back to setsid, so no unit of ours can exist.
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(true),
            Err(err) => Err(err),
        }
    }

    fn spawn(&mut self) -> Result<(), SpawnError> {
        let copy = self
            .copy
            .take()
            .ok_or_else(|| io::Error::other("spawn before prepare"))?;
        platform::sys_unlink_stale_socket(&self.layout.socket)?;
        let env = detach::daemon_env(self.layout, self.env, &self.bootstrap());
        if self.systemd() == Detach::Systemd {
            match self.spawn_systemd(&copy, &env) {
                Err(SpawnError::Failed(err)) if err.kind() == io::ErrorKind::NotFound => {
                    tracing::warn!("systemd-run not found; starting the core with setsid");
                }
                other => return other,
            }
        }
        platform::sys_spawn_daemon(&DaemonCommand {
            bin: copy.bin,
            args: vec!["core".to_owned(), "serve".to_owned()],
            cwd: copy.dir,
            env,
            log: self.layout.core_log(),
        })
    }

    fn now(&self) -> Duration {
        self.origin.elapsed()
    }

    fn sleep(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}
