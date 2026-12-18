//! Shared by the `core connect` bridge suites: a temp `ZOOKEEPR_HOME`, a real `core serve` child, the real
//! bridge as a child process, and a wire client speaking through its stdio the way the app does.
#![allow(dead_code)] // each suite uses a subset

use std::io::{BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr::layout::{RealFacts, current_platform};
use zookeepr_proto::frame::{Frame, Kind, Origin, read_frame, write_frame};
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::layout::{Env, Inputs, Layout, resolve};
use zookeepr_proto::msg::{DaemonMsg, Reply, decode_daemon_msg};

pub const DEADLINE: Duration = Duration::from_secs(20);
pub const POLL: Duration = Duration::from_millis(10);

/// A temp `ZOOKEEPR_HOME` with its layout and a fake `HOME`.
pub struct Home {
    pub root: PathBuf,
    pub layout: Layout,
    pub extra_env: Vec<(&'static str, String)>,
}

impl Home {
    pub fn new() -> Home {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zkbr-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("fakehome")).expect("home");
        std::fs::create_dir_all(root.join("work")).expect("work");
        let mut env = Env::new();
        env.insert("ZOOKEEPR_HOME", root.to_str().expect("utf-8 temp dir"));
        let layout = resolve(&Inputs {
            platform: current_platform(),
            env: &env,
            cwd: "/",
            facts: &RealFacts::new(),
        })
        .expect("layout");
        Home {
            root,
            layout,
            extra_env: Vec::new(),
        }
    }

    pub fn work(&self) -> PathBuf {
        self.root.join("work")
    }

    /// The binary under test with a clean environment pointing at this home.
    pub fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_zookeepr"));
        cmd.args(args)
            .env_clear()
            .env("ZOOKEEPR_HOME", &self.root)
            .env("HOME", self.root.join("fakehome"))
            .env("PATH", "/usr/bin:/bin")
            .envs(self.extra_env.iter().map(|(k, v)| (*k, v.as_str())))
            .stdin(Stdio::null());
        cmd
    }

    /// Starts `core serve` and waits until a `reporter` handshake is welcomed.
    pub fn serve(&self) -> Child {
        let mut child = self.command(&["core", "serve"]).spawn().expect("spawn core serve");
        let start = Instant::now();
        while !self.welcomes("reporter") {
            if let Some(status) = child.try_wait().expect("try_wait") {
                panic!("core serve exited early: {status}");
            }
            assert!(start.elapsed() < DEADLINE, "core serve did not come up");
            thread::sleep(POLL);
        }
        child
    }

    /// Whether a `role` handshake over the socket is welcomed right now.
    pub fn welcomes(&self, role: &str) -> bool {
        let Ok(mut sock) = std::os::unix::net::UnixStream::connect(&self.layout.socket) else {
            return false;
        };
        sock.set_read_timeout(Some(DEADLINE)).expect("timeout");
        let hello = json!({"hello":{"proto":PROTO,"client":role,"build":"t"}});
        let _ = write_frame(&mut sock, 0, Kind::Msg, &serde_json::to_vec(&hello).expect("json"));
        matches!(
            read_frame(&mut sock, Origin::Daemon),
            Ok(Some(frame)) if matches!(decode_daemon_msg(frame.payload()), Ok(DaemonMsg::Welcome(_)))
        )
    }

    /// `zookeepr core status`'s `result`.
    pub fn status(&self) -> Value {
        let out = self.command(&["core", "status"]).output().expect("run core status");
        let text = String::from_utf8(out.stdout).expect("utf-8");
        let v: Value = serde_json::from_str(text.trim()).unwrap_or_else(|_| panic!("core status printed {text:?}"));
        assert_eq!(v["ok"], json!(true), "{v}");
        v["result"].clone()
    }

    /// The bridge, `core connect`, as a child with piped stdout and stderr and the given stdin.
    pub fn bridge(&self, stdin: Stdio) -> Child {
        self.command(&["core", "connect"])
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn core connect")
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub fn wait_exit(child: &mut Child, within: Duration) -> ExitStatus {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            return status;
        }
        assert!(
            start.elapsed() < within,
            "process {} still running after {within:?}",
            child.id()
        );
        thread::sleep(Duration::from_millis(2));
    }
}

/// Waits until `check` holds; panics after [`DEADLINE`].
pub fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < DEADLINE, "timed out waiting for {what}");
        thread::sleep(POLL);
    }
}

/// `len` deterministic pseudo-random bytes (a word-wise xorshift, fast in a debug build).
pub fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.extend_from_slice(&state.to_le_bytes());
    }
    out.truncate(len);
    out
}

/// The first offset at which `a` and `b` differ, or their length difference.
pub fn first_diff(a: &[u8], b: &[u8]) -> Option<usize> {
    if a == b {
        return None;
    }
    Some(
        a.iter()
            .zip(b)
            .position(|(x, y)| x != y)
            .unwrap_or(a.len().min(b.len())),
    )
}

/// A wire client of the daemon through a bridge's stdio: what `TestApp`/the app does.
pub struct App {
    pub child: Child,
    pub stdin: Option<ChildStdin>,
    pub stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl App {
    /// Takes the pipes of `child` (spawned with piped stdin and stdout).
    pub fn new(mut child: Child) -> App {
        let stdin = child.stdin.take();
        let stdout = BufReader::with_capacity(256 << 10, child.stdout.take().expect("piped stdout"));
        App {
            child,
            stdin,
            stdout,
            next_id: 0,
        }
    }

    /// The bridge of `home` with a piped stdin, handshaken as `app`.
    pub fn connect(home: &Home) -> App {
        let mut app = App::new(home.bridge(Stdio::piped()));
        app.hello("app");
        app
    }

    /// `hello` as `role`, then the `welcome` through the pipe.
    pub fn hello(&mut self, role: &str) -> Value {
        self.send_msg(&json!({"hello":{"proto":PROTO,"client":role,"build":"t"}}));
        let frame = self.recv().expect("welcome frame");
        assert_eq!(frame.kind(), Kind::Msg);
        let value: Value = serde_json::from_slice(frame.payload()).expect("json");
        assert!(value.get("welcome").is_some(), "{value}");
        value
    }

    pub fn send_frame(&mut self, frame: &Frame) {
        self.stdin
            .as_mut()
            .expect("stdin open")
            .write_all(&frame.to_bytes())
            .expect("write to the bridge");
    }

    pub fn send_msg(&mut self, msg: &Value) {
        let bytes = serde_json::to_vec(msg).expect("json");
        self.send_frame(&Frame::new(0, Kind::Msg, bytes).expect("frame"));
    }

    /// The next frame from the bridge's stdout; `None` at EOF.
    pub fn recv(&mut self) -> Option<Frame> {
        read_frame(&mut self.stdout, Origin::Daemon).expect("a well-formed frame")
    }

    /// Request `m` → its reply; other stream-0 messages and stream frames are skipped.
    pub fn call(&mut self, m: &str, p: Value) -> Reply {
        self.next_id += 1;
        let id = self.next_id;
        self.send_msg(&json!({"id":id,"m":m,"p":p}));
        loop {
            let frame = self
                .recv()
                .unwrap_or_else(|| panic!("EOF waiting for the reply to {m}"));
            if frame.kind() != Kind::Msg || frame.stream() != 0 {
                continue;
            }
            if let Ok(DaemonMsg::Response(r)) = decode_daemon_msg(frame.payload())
                && r.id == id
            {
                return r.reply;
            }
        }
    }

    pub fn ok(&mut self, m: &str, p: Value) -> Value {
        match self.call(m, p) {
            Reply::Ok(v) => v,
            other => panic!("{m}: {other:?}"),
        }
    }

    /// A terminal running `sh -c script` in the home's work dir.
    pub fn terminal(&mut self, home: &Home, script: &str) -> Value {
        // A terminal belongs to a project (2026-12-14); adding the work dir again changes nothing.
        let work = home.work();
        let added = home
            .command(&["project", "add", "--folder", work.to_str().expect("UTF-8")])
            .output()
            .expect("project add");
        assert!(added.status.success(), "{}", String::from_utf8_lossy(&added.stdout));
        self.ok("terminal.new", json!({"argv":["sh","-c",script],"cwd":home.work()}))["id"].clone()
    }

    /// Attaches (as the owner) and returns the stream.
    pub fn attach(&mut self, id: &Value, cols: u16, rows: u16) -> u32 {
        let v = self.ok("terminal.attach", json!({"id":id,"cols":cols,"rows":rows,"owner":true}));
        u32::try_from(v["stream"].as_u64().expect("stream")).expect("u32")
    }

    /// Closes the bridge's stdin, as an app that ends its connection does.
    pub fn close_stdin(&mut self) {
        self.stdin = None;
    }
}
