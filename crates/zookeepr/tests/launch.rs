//! The launcher starting real daemons under a temp `ZOOKEEPR_HOME` (M1.D5): two racing unmanaged clients start
//! exactly one daemon from its versioned copy, detached on the setsid path with only the allowlisted env
//! (AC-CORE-03, AC-CORE-04, AC-CORE-24, AC-CORE-27); an unmanaged caller autostarts over a stale socket
//! (AC-CLI-05 control, AC-CORE-06).
#![cfg(target_os = "linux")]

mod launch_home;

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};

use launch_home::{DEADLINE, Home, POLL};
use zookeepr::ipc::launch::{self, Caller, LaunchIo, RealIo, SpawnError, ensure_daemon};

/// Counts the spawns of a [`RealIo`].
struct Counting<'a> {
    io: RealIo<'a>,
    spawns: &'a AtomicU32,
}

impl LaunchIo for Counting<'_> {
    type Conn = <RealIo<'static> as LaunchIo>::Conn;
    type Lock = <RealIo<'static> as LaunchIo>::Lock;

    fn connect(&mut self) -> io::Result<Self::Conn> {
        self.io.connect()
    }
    fn try_spawn_lock(&mut self) -> io::Result<Option<Self::Lock>> {
        self.io.try_spawn_lock()
    }
    fn prepare(&mut self) -> io::Result<()> {
        self.io.prepare()
    }
    fn predecessor_gone(&mut self) -> io::Result<bool> {
        self.io.predecessor_gone()
    }
    fn spawn(&mut self) -> Result<(), SpawnError> {
        self.spawns.fetch_add(1, Ordering::SeqCst);
        self.io.spawn()
    }
    fn spawn_failure(&mut self) -> Option<String> {
        self.io.spawn_failure()
    }
    fn now(&self) -> Duration {
        self.io.now()
    }
    fn sleep(&mut self, duration: Duration) {
        self.io.sleep(duration);
    }
}

/// A `core serve` child of the test, killed and reaped however the test ends.
struct Serving(Child);

impl Drop for Serving {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// AC-WSL-06: a runtime dir that is a symlink resolving under `/mnt/wslg` is not used, even owned and mode 0700: the
/// daemon creates the state fallback run dir with mode 0700 and binds there. `/mnt` is a tmpfs of a private mount
/// namespace, so the machine's own `/mnt/wslg` is neither needed nor touched. Needs the `userns`
/// capability (testing/E2E.md §2.7).
#[test]
fn a_runtime_dir_resolving_under_wslg_is_rejected_by_the_daemon() {
    let namespaces = Command::new("unshare").args(["-Urm", "true"]).status();
    if !namespaces.is_ok_and(|s| s.success()) {
        return zookeepr_testkit::skip_without("userns", "unshare -Urm is refused");
    }
    // The control differs only in where the link points.
    for (target, rejected) in [("/mnt/wslg/runtime-dir", true), ("/mnt/other/runtime-dir", false)] {
        let root = std::env::temp_dir().join(format!("zkwg-{}-{}", std::process::id(), u8::from(rejected)));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("home")).unwrap();
        let link = root.join("link");
        std::os::unix::fs::symlink(target, &link).unwrap();
        // No ZOOKEEPR_HOME: the platform's own layout, all of it under `root`.
        let mut daemon = Serving(
            Command::new("unshare")
                .args(["-Urm", "sh", "-c"])
                .arg("mount -t tmpfs zk-test /mnt && mkdir -p -m 700 \"$1\" && exec \"$2\" core serve")
                .args(["sh", target, env!("CARGO_BIN_EXE_zookeepr")])
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("HOME", root.join("home"))
                .env("XDG_STATE_HOME", root.join("s"))
                .env("XDG_RUNTIME_DIR", &link)
                .spawn()
                .unwrap(),
        );
        // The daemon's view of the filesystem.
        let proc_root = format!("/proc/{}/root", daemon.0.id());
        let seen = |path: &Path| PathBuf::from(format!("{proc_root}{}", path.display()));
        let fallback = root.join("s/zookeepr/run");
        let runtime = Path::new(target).join("zookeepr");
        let socket = if rejected { &fallback } else { &runtime }.join("core.sock");
        let start = Instant::now();
        while !seen(&socket).exists() {
            assert_eq!(daemon.0.try_wait().unwrap(), None, "{target}: core serve exited");
            assert!(
                start.elapsed() < DEADLINE,
                "{target}: no socket at {}",
                socket.display()
            );
            thread::sleep(POLL);
        }
        if rejected {
            let mode = fs::metadata(&fallback).unwrap().permissions().mode();
            assert_eq!(mode & 0o7777, 0o700, "{}", fallback.display());
            assert!(!seen(&runtime).exists(), "the WSLg runtime dir was used");
        }
        drop(daemon);
        fs::remove_dir_all(&root).unwrap();
    }
}

/// AC-ENV-23: the core died and its PTY holder still runs in the state dir, where a login without a runtime dir had
/// started them. The next caller has one: its core starts beside the holder and goes on with the terminal.
#[test]
fn a_core_starts_where_its_holders_are() {
    let root = std::env::temp_dir().join(format!("zkmv{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (home, runtime) = (root.join("home"), root.join("rt"));
    fs::create_dir_all(&home).unwrap();
    fs::create_dir(&runtime).unwrap();
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
    let cli = |runtime: Option<&Path>, args: &[&str]| -> serde_json::Value {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_zookeepr"));
        cmd.args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &home);
        if let Some(runtime) = runtime {
            cmd.env("XDG_RUNTIME_DIR", runtime);
        }
        let out = cmd.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{args:?}: {text}");
        serde_json::from_str::<serde_json::Value>(&text).unwrap()["result"].clone()
    };
    cli(None, &["project", "add", "--folder", home.to_str().unwrap()]);
    let worktrees = cli(None, &["worktree", "list"]);
    let worktree = worktrees[0]["id"].as_str().unwrap();
    cli(None, &["terminal", "new", "--worktree", worktree, "--", "sleep", "600"]);
    let status = cli(None, &["core", "status"]);
    let pid = i32::try_from(status["pid"].as_i64().unwrap()).unwrap();
    rustix::process::kill_process(
        rustix::process::Pid::from_raw(pid).unwrap(),
        rustix::process::Signal::KILL,
    )
    .unwrap();

    cli(Some(&runtime), &["worktree", "list"]);
    let next = cli(Some(&runtime), &["core", "status"]);
    assert_eq!(next["paths"]["run"], status["paths"]["run"]);
    assert_eq!(
        (&next["live_terminals"], next["pid"] == status["pid"]),
        (&serde_json::json!(1), false)
    );
    cli(Some(&runtime), &["core", "stop"]);
    fs::remove_dir_all(&root).unwrap();
}

fn proc_link(pid: u32, name: &str) -> PathBuf {
    fs::read_link(format!("/proc/{pid}/{name}")).unwrap()
}

#[test]
fn two_racing_clients_start_one_daemon() {
    // AC-CORE-04 (two in-process launchers), AC-CORE-03 (the daemon runs from <core>/<ver>-<hash8>/), and on
    // the setsid path (no XDG_RUNTIME_DIR): AC-CORE-27 detach facts and the AC-CORE-24 allowlist.
    let home = Home::new(None);
    let source = PathBuf::from(env!("CARGO_BIN_EXE_zookeepr"));
    let spawns = AtomicU32::new(0);
    let barrier = Arc::new(Barrier::new(2));
    thread::scope(|s| {
        let racers: Vec<_> = (0..2)
            .map(|_| {
                let barrier = Arc::clone(&barrier);
                let (home, source, spawns) = (&home, &source, &spawns);
                s.spawn(move || {
                    let mut io = Counting {
                        io: RealIo::new(&home.layout, &home.env, source),
                        spawns,
                    };
                    barrier.wait();
                    ensure_daemon(&mut io, Caller::Unmanaged, "core.sock").map(drop)
                })
            })
            .collect();
        for racer in racers {
            assert_eq!(racer.join().unwrap(), Ok(()));
        }
    });
    assert_eq!(spawns.load(Ordering::SeqCst), 1, "exactly one daemon was spawned");
    assert!(home.layout.spawn_lock().exists());

    let pid = home.daemon_pid();
    let exe = proc_link(pid, "exe");
    let core = fs::canonicalize(&home.layout.core).unwrap();
    let dir = exe.parent().unwrap();
    assert_eq!(dir.parent(), Some(core.as_path()), "{}", exe.display());
    let name = dir.file_name().unwrap().to_str().unwrap();
    assert!(launch::versions::is_version_dir(name), "{name}");
    assert!(name.starts_with(&format!("{}-", launch::VERSION)), "{name}");

    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let fields: Vec<&str> = stat.rsplit_once(')').unwrap().1.split_whitespace().collect();
    let (ppid, sid): (u32, u32) = (fields[1].parse().unwrap(), fields[3].parse().unwrap());
    assert_eq!(sid, pid, "the daemon leads its own session");
    assert_ne!(ppid, std::process::id(), "the daemon is not the launcher's child");
    assert_eq!(proc_link(pid, "fd/0"), Path::new("/dev/null"));
    let log = fs::canonicalize(home.layout.core_log()).unwrap();
    assert_eq!((proc_link(pid, "fd/1"), proc_link(pid, "fd/2")), (log.clone(), log));

    let environ = fs::read(format!("/proc/{pid}/environ")).unwrap();
    let mut keys: Vec<String> = environ
        .split(|b| *b == 0)
        .filter(|kv| !kv.is_empty())
        .map(|kv| String::from_utf8_lossy(kv).split('=').next().unwrap().to_owned())
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "HOME",
            "ZOOKEEPR_ENV",
            "ZOOKEEPR_HOME",
            "ZOOKEEPR_SOCKET",
            "ZOOKEEPR_STATE_DIR"
        ]
    );

    // A third client connects to the running daemon without spawning.
    home.connect().unwrap();
    assert_eq!(home.daemon_pid(), pid);
    home.stop();
}

#[test]
fn unmanaged_stale_socket_autostarts() {
    // AC-CLI-05 control / AC-CORE-06: the same stale socket with ZOOKEEPR_SOCKET unset autostarts.
    let home = Home::new(None);
    fs::create_dir_all(&home.layout.run).unwrap();
    fs::set_permissions(&home.layout.run, fs::Permissions::from_mode(0o700)).unwrap();
    drop(UnixListener::bind(&home.layout.socket).unwrap());
    home.connect().unwrap();
    home.stop();
}
