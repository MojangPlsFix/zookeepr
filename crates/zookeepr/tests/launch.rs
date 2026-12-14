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
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use launch_home::Home;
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
    fn now(&self) -> Duration {
        self.io.now()
    }
    fn sleep(&mut self, duration: Duration) {
        self.io.sleep(duration);
    }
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
