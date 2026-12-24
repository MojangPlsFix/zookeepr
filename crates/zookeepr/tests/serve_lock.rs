//! `zookeepr core serve` as a real process under a temp `ZOOKEEPR_HOME` (M1.D6): a busy `core.lock` exits 0
//! and leaves the socket alone (AC-CORE-05), the lock holder replaces a stale socket (AC-CORE-06), the run dir
//! and socket are owner-only even under umask 000 (AC-SEC-01), and `core.stop` ends the daemon with exit 0.
#![cfg(unix)]

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr::ipc::server::CoreLock;
use zookeepr::layout::{RealFacts, current_platform};
use zookeepr_proto::frame::{Kind, Origin, read_frame, write_frame};
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::layout::{Env, Inputs, Layout, resolve};
use zookeepr_proto::msg::{DaemonMsg, Reply, decode_daemon_msg};

const DEADLINE: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(10);

struct Home {
    root: PathBuf,
    layout: Layout,
}

impl Home {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zksl-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("fakehome")).expect("home");
        let mut env = Env::new();
        env.insert("ZOOKEEPR_HOME", root.to_str().expect("utf-8 temp dir"));
        let layout = resolve(&Inputs {
            platform: current_platform(),
            env: &env,
            cwd: "/",
            facts: &RealFacts::new(),
        })
        .expect("layout");
        Self { root, layout }
    }

    fn serve(&self) -> Child {
        Command::new(env!("CARGO_BIN_EXE_zookeepr"))
            .args(["core", "serve"])
            .env_clear()
            .env("ZOOKEEPR_HOME", &self.root)
            .env("HOME", self.root.join("fakehome"))
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .spawn()
            .expect("spawn core serve")
    }

    /// A stale socket from a dead daemon at the layout's socket path; returns its inode. A hard link keeps the
    /// inode allocated, so a replacement socket never reuses its number.
    fn stale_socket(&self) -> u64 {
        std::fs::create_dir_all(&self.layout.run).expect("run dir");
        std::fs::set_permissions(&self.layout.run, std::fs::Permissions::from_mode(0o700)).expect("chmod");
        drop(UnixListener::bind(&self.layout.socket).expect("bind"));
        std::fs::hard_link(&self.layout.socket, self.root.join("stale.keep")).expect("pin inode");
        inode(&self.layout.socket)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn inode(path: &Path) -> u64 {
    std::fs::metadata(path).expect("metadata").ino()
}

fn wait_exit(child: &mut Child) -> ExitStatus {
    let end = Instant::now() + DEADLINE;
    loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            return status;
        }
        if Instant::now() > end {
            let _ = child.kill();
            panic!("core serve did not exit within {DEADLINE:?}");
        }
        thread::sleep(POLL);
    }
}

struct Client(UnixStream);

impl Client {
    /// Connects once the daemon is accepting, then completes the handshake.
    fn connect(home: &Home, child: &mut Child) -> (Client, u32) {
        let end = Instant::now() + DEADLINE;
        let sock = loop {
            if let Ok(sock) = UnixStream::connect(&home.layout.socket) {
                break sock;
            }
            assert!(child.try_wait().expect("try_wait").is_none(), "core serve exited early");
            assert!(Instant::now() < end, "core serve never accepted");
            thread::sleep(POLL);
        };
        sock.set_read_timeout(Some(DEADLINE)).expect("timeout");
        let mut client = Client(sock);
        client.send(&json!({"hello":{"proto":PROTO,"client":"cli","build":"t"}}));
        let Some(DaemonMsg::Welcome(w)) = client.recv() else {
            panic!("expected welcome");
        };
        (client, w.pid)
    }

    fn send(&mut self, msg: &Value) {
        write_frame(&mut self.0, 0, Kind::Msg, &serde_json::to_vec(msg).expect("json")).expect("send");
    }

    fn recv(&mut self) -> Option<DaemonMsg> {
        let frame = read_frame(&mut self.0, Origin::Daemon).expect("read")?;
        Some(decode_daemon_msg(frame.payload()).expect("message"))
    }

    fn call(&mut self, id: u64, m: &str) -> Value {
        self.send(&json!({"id":id,"m":m,"p":{}}));
        match self.recv() {
            Some(DaemonMsg::Response(r)) if r.id == id => match r.reply {
                Reply::Ok(v) => v,
                other => panic!("{m} failed: {other:?}"),
            },
            other => panic!("expected the {m} response, got {other:?}"),
        }
    }
}

#[test]
fn busy_core_lock_exits_zero_and_leaves_the_socket() {
    let home = Home::new();
    std::fs::create_dir_all(&home.layout.state).expect("state");
    let stale = home.stale_socket();
    let held = CoreLock::try_acquire(&home.layout.core_lock())
        .expect("lock")
        .expect("free");

    let mut child = home.serve();
    assert_eq!(wait_exit(&mut child).code(), Some(0));
    assert_eq!(
        inode(&home.layout.socket),
        stale,
        "a non-holder never unlinks or rebinds"
    );
    assert!(UnixStream::connect(&home.layout.socket).is_err(), "nothing was bound");
    assert!(!home.layout.core_log().exists(), "a losing serve never starts logging");
    drop(held);
}

fn stop(mut client: Client, daemon: &mut Child, id: u64) {
    assert_eq!(client.call(id, "core.stop"), json!({"stopped":true,"terminals":0}));
    assert!(client.recv().is_none(), "EOF after the drain");
    assert_eq!(wait_exit(daemon).code(), Some(0));
}

#[test]
fn fresh_home_is_private_under_umask_000() {
    // AC-SEC-01: the daemon creates its run dir 0700 and its socket 0600 whatever umask it inherits.
    let home = Home::new();
    rustix::process::umask(rustix::fs::Mode::empty());
    let mut daemon = home.serve();
    let (client, _) = Client::connect(&home, &mut daemon);
    let run = std::fs::metadata(&home.layout.run).expect("run dir");
    assert_eq!(run.permissions().mode() & 0o777, 0o700);
    let socket = std::fs::metadata(&home.layout.socket).expect("socket");
    assert_eq!(socket.permissions().mode() & 0o777, 0o600);
    // AC-SEC-19: nobody else gets to `workspace.json` or the log either.
    let state = std::fs::metadata(&home.layout.state).expect("state dir");
    assert_eq!(state.permissions().mode() & 0o777, 0o700);
    stop(client, &mut daemon, 1);
}

#[test]
fn holder_replaces_stale_socket_serves_and_stops() {
    let home = Home::new();
    let stale = home.stale_socket();
    let mut daemon = home.serve();
    let (mut client, pid) = Client::connect(&home, &mut daemon);
    assert_eq!(pid, daemon.id());

    let socket = std::fs::metadata(&home.layout.socket).expect("socket");
    assert_ne!(socket.ino(), stale, "the lock holder replaced the stale socket");
    assert_eq!(socket.permissions().mode() & 0o777, 0o600);

    let status = client.call(1, "core.status");
    assert_eq!(
        (status["running"].clone(), status["pid"].clone()),
        (json!(true), json!(pid))
    );
    assert_eq!(status["paths"]["socket"], json!(home.layout.socket.to_str()));

    // AC-CORE-05: a second serve on the same home exits 0 without touching the socket.
    let mut second = home.serve();
    assert_eq!(wait_exit(&mut second).code(), Some(0));
    assert_eq!(inode(&home.layout.socket), socket.ino());
    assert_eq!(client.call(2, "core.status")["pid"], json!(pid));

    stop(client, &mut daemon, 3);
    assert!(
        home.layout.socket.exists(),
        "the socket file stays for the next lock holder"
    );
    let log = std::fs::read_to_string(home.layout.core_log()).expect("core.log");
    assert_eq!(log.matches("core serve started").count(), 1, "{log}");
}
