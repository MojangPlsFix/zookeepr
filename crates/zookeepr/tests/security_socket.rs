//! INT-08/INT-11 · socket security (D45; AC-SEC-03): a peer whose uid differs from the daemon's is closed before
//! any frame is read and gets no `welcome`; a same-uid peer does. The other-uid case needs the `root` capability
//! (`just test-root`, CI's root step): it loosens the run dir to 0711 and the socket to 0666 solely to reach the
//! `SO_PEERCRED` check, then connects from a re-executed copy of this test binary that has called `setuid(65534)`.
#![cfg(target_os = "linux")]

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::json;
use zookeepr_proto::frame::{Kind, write_frame};
use zookeepr_proto::handshake::PROTO;

const DEADLINE: Duration = Duration::from_secs(10);
const CHILD_ENV: &str = "ZK_PEERCRED_CHILD_SOCKET";
const NOBODY: u32 = 65534;

struct Daemon {
    root: PathBuf,
    child: Child,
}

impl Daemon {
    fn start(tag: &str) -> Self {
        Self::start_with(tag, &[])
    }

    fn start_with(tag: &str, env: &[(&str, &str)]) -> Self {
        let root = std::env::temp_dir().join(format!("zksc-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("fakehome")).expect("home");
        let child = Command::new(env!("CARGO_BIN_EXE_zookeepr"))
            .args(["core", "serve"])
            .env_clear()
            .env("ZOOKEEPR_HOME", &root)
            .env("HOME", root.join("fakehome"))
            .env("PATH", "/usr/bin:/bin")
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .spawn()
            .expect("spawn core serve");
        let daemon = Self { root, child };
        let end = Instant::now() + DEADLINE;
        while !daemon.run().join("core.sock").exists() {
            assert!(Instant::now() < end, "core serve never bound");
            std::thread::sleep(Duration::from_millis(10));
        }
        daemon
    }

    fn run(&self) -> PathBuf {
        self.root.join("run")
    }

    fn socket(&self) -> PathBuf {
        self.run().join("core.sock")
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.root.join("state").join("core.log")).unwrap_or_default()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn hello(sock: &mut UnixStream) {
    let msg = json!({"hello":{"proto":PROTO,"client":"cli","build":"t"}});
    // The peer may already be closed; the read decides.
    let _ = write_frame(sock, 0, Kind::Msg, &serde_json::to_vec(&msg).expect("json"));
}

/// Whether a daemon at `socket` answers a hello with any byte (a `welcome`) rather than closing.
fn gets_welcome(sock: &mut UnixStream) -> bool {
    sock.set_read_timeout(Some(DEADLINE)).expect("timeout");
    hello(sock);
    let mut byte = [0u8; 1];
    matches!(sock.read(&mut byte), Ok(n) if n > 0)
}

/// The re-executed child: connects as uid 65534 and reports what the daemon did. Does nothing in a normal run.
#[test]
fn peercred_child() {
    // not-a-skip: this is the re-executed child's half
    let Ok(path) = std::env::var(CHILD_ENV) else { return };
    let Ok(mut sock) = UnixStream::connect(Path::new(&path)) else {
        println!("connect-failed");
        std::process::exit(4);
    };
    if gets_welcome(&mut sock) {
        println!("welcome");
        std::process::exit(3);
    }
    println!("refused");
}

#[test]
fn same_uid_gets_welcome() {
    let daemon = Daemon::start("same");
    let mut sock = UnixStream::connect(daemon.socket()).expect("connect");
    assert!(gets_welcome(&mut sock), "a same-uid peer receives welcome");
    assert!(!daemon.log().contains("peer_uid_mismatch"), "{}", daemon.log());
}

/// Always runs: the daemon is told (`test-hooks`) that every peer has another uid, so the real accept path
/// refuses before any frame is read, logs `peer_uid_mismatch` and the client sees a close, not a `welcome`.
#[cfg(feature = "test-hooks")]
#[test]
fn foreign_peer_uid_refused_on_the_real_socket() {
    let ours = rustix::process::geteuid().as_raw();
    let daemon = Daemon::start_with("foreign", &[("ZOOKEEPR_TEST_PEER_UID", &(ours + 1).to_string())]);
    let mut sock = UnixStream::connect(daemon.socket()).expect("connect");
    assert!(!gets_welcome(&mut sock), "a foreign-uid peer must not receive welcome");
    let end = Instant::now() + DEADLINE;
    while !daemon.log().contains("peer_uid_mismatch") {
        assert!(
            Instant::now() < end,
            "core.log never recorded peer_uid_mismatch:\n{}",
            daemon.log()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The real other-uid connection, refused by the real `SO_PEERCRED` call; needs root to take another uid.
#[test]
fn other_uid_refused_by_peercred() {
    if rustix::process::geteuid().as_raw() != 0 {
        return zookeepr_testkit::skip_without("root", "connecting as another uid needs root");
    }
    let daemon = Daemon::start("other");
    // Reach the peer check: the 0700 dir and 0600 socket would stop uid 65534 earlier.
    let set = |p: &Path, mode| std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).expect("chmod");
    set(&daemon.root, 0o755);
    set(&daemon.run(), 0o711);
    set(&daemon.socket(), 0o666);
    let copy_dir = std::env::temp_dir().join(format!("zksc-bin-{}", std::process::id()));
    std::fs::create_dir_all(&copy_dir).expect("copy dir");
    set(&copy_dir, 0o755);
    let exe = copy_dir.join("peercred");
    std::fs::copy(std::env::current_exe().expect("exe"), &exe).expect("copy test binary");
    set(&exe, 0o755);
    let out = Command::new(&exe)
        .args(["--exact", "peercred_child", "--nocapture", "--test-threads=1"])
        .env(CHILD_ENV, daemon.socket())
        .uid(NOBODY)
        .gid(NOBODY)
        .output()
        .expect("run the other-uid child");
    let _ = std::fs::remove_dir_all(&copy_dir);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout} / {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("refused") && !stdout.contains("welcome"), "{stdout}");
    // The refusal names the uid the kernel reported for the child, so it is `SO_PEERCRED` that refused it.
    let refusal = format!("OtherUser {{ peer: {NOBODY}, ours: 0 }}");
    let end = Instant::now() + DEADLINE;
    while !daemon.log().contains(&refusal) {
        assert!(
            Instant::now() < end,
            "core.log never recorded `{refusal}`:\n{}",
            daemon.log()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // The daemon still serves its own user.
    let mut sock = UnixStream::connect(daemon.socket()).expect("connect");
    assert!(gets_welcome(&mut sock));
}
