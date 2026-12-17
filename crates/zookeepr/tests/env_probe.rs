//! The environment probe of a real `core serve` (M1.W6, AC-WSL-46): one login-shell run per daemon start, never
//! again on status calls, terminal starts or the passage of (virtual) time. Needs the `test-hooks` virtual clock.
#![cfg(all(target_os = "linux", feature = "test-hooks"))]

use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr::env::probe::MARKER;
use zookeepr_proto::frame::{Kind, Origin, read_frame, write_frame};
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::msg::{DaemonMsg, Reply, decode_daemon_msg};

const DEADLINE: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(10);

/// A temp `ZOOKEEPR_HOME` whose `SHELL` is a recorder: it logs every argv it gets, then runs `/bin/sh` with it.
struct Home {
    root: PathBuf,
}

impl Home {
    fn new() -> Home {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zkprobe-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("fakehome")).expect("home");
        std::fs::create_dir_all(root.join("test")).expect("test dir");
        std::fs::write(root.join("test/clock.json"), r#"{"now_ms":1765612300000}"#).expect("clock");
        let shell = root.join("recsh");
        let log = root.join("spawns.log");
        std::fs::write(
            &shell,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexec /bin/sh \"$@\"\n",
                log.display()
            ),
        )
        .expect("recorder");
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        Home { root }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_zookeepr"));
        cmd.args(args)
            .env_clear()
            .env("ZOOKEEPR_HOME", &self.root)
            .env("ZOOKEEPR_TEST_CLOCK", "virtual")
            .env("HOME", self.root.join("fakehome"))
            .env("SHELL", self.root.join("recsh"))
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null());
        cmd
    }

    fn socket(&self) -> PathBuf {
        self.root.join("run").join("core.sock")
    }

    /// Login-shell probes the recorder saw: runs whose script prints the PATH marker.
    fn probes(&self) -> usize {
        std::fs::read_to_string(self.root.join("spawns.log"))
            .unwrap_or_default()
            .lines()
            .filter(|argv| argv.contains(MARKER))
            .count()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct Client {
    sock: UnixStream,
    next: u64,
}

impl Client {
    fn try_connect(socket: &Path) -> Option<Client> {
        let sock = UnixStream::connect(socket).ok()?;
        sock.set_read_timeout(Some(DEADLINE)).expect("timeout");
        let mut c = Client { sock, next: 1 };
        c.send(&json!({"hello":{"proto":PROTO,"client":"cli","build":"t"}}));
        matches!(c.recv(), Some(DaemonMsg::Welcome(_))).then_some(c)
    }

    fn send(&mut self, msg: &Value) {
        write_frame(&mut self.sock, 0, Kind::Msg, &serde_json::to_vec(msg).unwrap()).expect("send");
    }

    fn recv(&mut self) -> Option<DaemonMsg> {
        match read_frame(&mut self.sock, Origin::Daemon) {
            Ok(Some(frame)) => Some(decode_daemon_msg(frame.payload()).expect("message")),
            _ => None,
        }
    }

    fn call(&mut self, m: &str, p: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"id":id,"m":m,"p":p}));
        loop {
            match self.recv().expect("daemon closed the connection") {
                DaemonMsg::Response(r) if r.id == id => match r.reply {
                    Reply::Ok(v) => return v,
                    other => panic!("{m} failed: {other:?}"),
                },
                _ => {}
            }
        }
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < DEADLINE, "{what} within {DEADLINE:?}");
        thread::sleep(POLL);
    }
}

fn serve(home: &Home) -> (Child, Client) {
    let mut daemon = home.command(&["core", "serve"]).spawn().expect("spawn core serve");
    let mut client = None;
    wait_until("core serve up", || {
        if let Some(status) = daemon.try_wait().expect("try_wait") {
            panic!("core serve exited early: {status}");
        }
        client = Client::try_connect(&home.socket());
        client.is_some()
    });
    (daemon, client.expect("connected"))
}

/// AC-WSL-46: the daemon start runs the login-shell probe once, before any terminal asks for it; 200
/// `core.status` calls, 5 `terminal.new` calls and 10 min of virtual time later there is still exactly one.
#[test]
fn single_probe_per_start() {
    let home = Home::new();
    let (mut daemon, mut cli) = serve(&home);
    wait_until("the start-time probe", || home.probes() == 1);

    for _ in 0..200 {
        assert_eq!(cli.call("core.status", json!({}))["running"], true);
    }
    let cwd = home.root.join("fakehome");
    // A terminal belongs to a project (2026-12-14).
    let added = home
        .command(&["project", "add", "--folder", cwd.to_str().expect("UTF-8")])
        .output()
        .expect("project add");
    assert!(added.status.success(), "{}", String::from_utf8_lossy(&added.stdout));
    for _ in 0..5 {
        let made = cli.call("terminal.new", json!({"argv":["cat"],"cwd":cwd}));
        assert_eq!(made["running"], true, "{made}");
    }
    for _ in 0..10 {
        cli.call("test.clock", json!({"advance_ms":60_000}));
    }
    assert_eq!(cli.call("core.status", json!({}))["running"], true);
    assert_eq!(home.probes(), 1);

    let stopped = home.command(&["core", "stop"]).output().expect("core stop");
    assert!(stopped.status.success(), "{stopped:?}");
    wait_until("core serve exit", || daemon.try_wait().expect("try_wait").is_some());
    assert_eq!(home.probes(), 1);
}
