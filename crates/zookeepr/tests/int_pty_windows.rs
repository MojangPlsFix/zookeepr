//! The Windows half of M1.X1: real terminals on the bundled ConPTY through `zookeepr core serve` and its socket in
//! a temp `ZOOKEEPR_HOME`: spawn, resize, kill and exit codes; `zk-probe` gets exactly one valid DA1, DSR, CPR and
//! `OSC 7501;?` reply each with no client attached and with one attached (AC-VT-12, AC-VT-13, AC-PTY-02, RA-F23),
//! and OSC 52 is ignored (AC-VT-18, AC-SEC-10). The Linux half is
//! `crates/zookeepr-testkit/tests/int_pty_probe.rs`.
//!
//! `zk-probe.exe` is the testkit's binary next to `zookeepr.exe` (`cargo test --workspace` builds both).
#![cfg(windows)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use uds_windows::UnixStream;
use zookeepr::layout::{RealFacts, current_platform};
use zookeepr_proto::frame::{CloseReason, Frame, Kind, Origin, Payload, SizeMsg, read_frame, write_frame};
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::layout::{Env, Inputs, Layout, resolve};
use zookeepr_proto::msg::{DaemonMsg, Reply, decode_daemon_msg};

const DEADLINE: Duration = Duration::from_secs(30);
const DA1_REPLY: &[u8] = b"\x1b[?62;22c";

struct Home {
    root: PathBuf,
    /// `<root>/work`, a folder project: the cwd of every terminal (a terminal belongs to a project).
    work: PathBuf,
    layout: Layout,
    daemon: Option<Child>,
}

impl Home {
    fn new() -> Home {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zkx1-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut env = Env::new();
        env.insert("ZOOKEEPR_HOME", root.to_str().unwrap());
        let layout = resolve(&Inputs {
            platform: current_platform(),
            env: &env,
            cwd: "C:\\",
            facts: &RealFacts::new(),
        })
        .unwrap();
        let work = root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let mut home = Home {
            root,
            work,
            layout,
            daemon: None,
        };
        let mut child = zookeepr_testkit::outside_terminal(&mut Command::new(env!("CARGO_BIN_EXE_zookeepr")))
            .args(["core", "serve"])
            .env("ZOOKEEPR_HOME", &home.root)
            // Test daemons may run elevated (CI runners are; E2E.md §2.12 rule 10).
            .env("ZOOKEEPR_ALLOW_ELEVATED", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while Client::try_connect(&home).is_none() {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("core serve exited early: {status}");
            }
            assert!(start.elapsed() < DEADLINE, "core serve never accepted");
            thread::sleep(Duration::from_millis(10));
        }
        home.daemon = Some(child);
        let added = zookeepr_testkit::outside_terminal(&mut Command::new(env!("CARGO_BIN_EXE_zookeepr")))
            .args(["project", "add", "--folder", home.work.to_str().unwrap()])
            .env("ZOOKEEPR_HOME", &home.root)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            added.status.success(),
            "project add: {}",
            String::from_utf8_lossy(&added.stdout)
        );
        home
    }

    fn file(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if let Some(mut child) = self.daemon.take() {
            let _ = zookeepr_testkit::outside_terminal(&mut Command::new(env!("CARGO_BIN_EXE_zookeepr")))
                .args(["core", "stop"])
                .env("ZOOKEEPR_HOME", &self.root)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .status();
            let start = Instant::now();
            while matches!(child.try_wait(), Ok(None)) && start.elapsed() < DEADLINE {
                thread::sleep(Duration::from_millis(10));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// One attach stream as the test sees it.
#[derive(Default)]
struct Stream {
    data: Vec<u8>,
    painted: bool,
    sizes: Vec<SizeMsg>,
    closed: Option<Option<CloseReason>>,
}

struct Client {
    sock: UnixStream,
    next: u64,
    streams: BTreeMap<u32, Stream>,
}

impl Client {
    fn try_connect(home: &Home) -> Option<Client> {
        let sock = UnixStream::connect(&home.layout.socket).ok()?;
        sock.set_read_timeout(Some(DEADLINE)).unwrap();
        let mut client = Client {
            sock,
            next: 1,
            streams: BTreeMap::new(),
        };
        client.send(&json!({"hello":{"proto":PROTO,"client":"app","build":"int_pty_windows"}}));
        matches!(client.recv(), Some(DaemonMsg::Welcome(_))).then_some(client)
    }

    fn connect(home: &Home) -> Client {
        Client::try_connect(home).expect("connect")
    }

    fn send(&mut self, msg: &Value) {
        write_frame(&mut self.sock, 0, Kind::Msg, &serde_json::to_vec(msg).unwrap()).unwrap();
    }

    fn frame(&mut self, frame: &Frame) {
        std::io::Write::write_all(&mut self.sock, &frame.to_bytes()).unwrap();
    }

    fn recv(&mut self) -> Option<DaemonMsg> {
        loop {
            let frame = read_frame(&mut self.sock, Origin::Daemon).ok()??;
            if frame.kind() == Kind::Msg {
                return Some(decode_daemon_msg(frame.payload()).unwrap());
            }
            self.stream_frame(&frame);
        }
    }

    fn stream_frame(&mut self, frame: &Frame) {
        let stream = self.streams.entry(frame.stream()).or_default();
        match frame.parse_payload().unwrap() {
            Payload::Data(bytes) => {
                stream.data.extend_from_slice(bytes);
                if stream.painted {
                    let credit = Frame::credit(frame.stream(), u32::try_from(bytes.len()).unwrap());
                    self.frame(&credit);
                }
            }
            Payload::PaintEnd(_) => stream.painted = true,
            Payload::SizeApplied(size) => stream.sizes.push(size),
            Payload::Close(reason) => stream.closed = Some(reason),
            _ => {}
        }
    }

    fn call(&mut self, m: &str, p: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"id":id,"m":m,"p":p}));
        loop {
            match self.recv().unwrap_or_else(|| panic!("{m}: connection closed")) {
                DaemonMsg::Response(r) if r.id == id => match r.reply {
                    Reply::Ok(v) => return v,
                    other => panic!("{m}: {other:?}"),
                },
                _ => {}
            }
        }
    }

    fn terminal(&mut self, argv: &[&str], cwd: &Path) -> String {
        let made = self.call("terminal.new", json!({"argv": argv, "cwd": cwd}));
        made["id"].as_str().unwrap().to_owned()
    }

    /// Attaches and waits for the first paint.
    fn attach(&mut self, id: &str, owner: bool) -> u32 {
        let v = self.call(
            "terminal.attach",
            json!({"id": id, "cols": 80, "rows": 24, "owner": owner}),
        );
        let s = u32::try_from(v["stream"].as_u64().unwrap()).unwrap();
        self.streams.entry(s).or_default();
        self.until(&format!("the paint of stream {s}"), |c| c.streams[&s].painted);
        s
    }

    fn input(&mut self, stream: u32, bytes: &[u8]) {
        self.frame(&Frame::new(stream, Kind::Data, bytes.to_vec()).unwrap());
    }

    /// Starts a `zk-probe --wait-input` attached on `stream` once it is waiting.
    fn release_probe(&mut self, stream: u32) {
        self.until("zk-probe-ready", |c| {
            String::from_utf8_lossy(&c.streams[&stream].data).contains("zk-probe-ready")
        });
        self.input(stream, b"x");
    }

    /// Reads stream frames until `done` holds.
    fn until(&mut self, what: &str, done: impl Fn(&Client) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < DEADLINE, "timed out waiting for {what}");
            let frame = read_frame(&mut self.sock, Origin::Daemon).unwrap().expect("frame");
            if frame.kind() != Kind::Msg {
                self.stream_frame(&frame);
            }
        }
    }

    fn record(&mut self, id: &str) -> Value {
        let list = self.call("terminal.list", json!({}));
        list.as_array()
            .and_then(|all| all.iter().find(|t| t["id"] == id))
            .cloned()
            .unwrap_or_else(|| panic!("{id} is not listed: {list}"))
    }

    fn exit_code(&mut self, id: &str) -> Option<i64> {
        let start = Instant::now();
        loop {
            let rec = self.record(id);
            if rec["running"] == false {
                return rec["exit_code"].as_i64();
            }
            assert!(start.elapsed() < DEADLINE, "{id} still runs: {rec}");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn probe() -> PathBuf {
    let path = Path::new(env!("CARGO_BIN_EXE_zookeepr")).with_file_name("zk-probe.exe");
    assert!(
        path.is_file(),
        "{} is missing: build the testkit binaries (`cargo test --workspace`)",
        path.display()
    );
    path
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.split_whitespace()
        .filter_map(|w| w.split_once('='))
        .find_map(|(k, v)| (k == key).then_some(v))
}

/// The report of a passed probe run, its lines by query name.
fn report(client: &mut Client, id: &str, out: &Path) -> BTreeMap<String, String> {
    let code = client.exit_code(id);
    let text = std::fs::read_to_string(out).unwrap_or_else(|err| panic!("{}: {err}", out.display()));
    assert_eq!(code, Some(0), "zk-probe exit code; report:\n{text}");
    assert_eq!(text.lines().last(), Some("result=PASS"), "{text}");
    text.lines()
        .filter_map(|l| Some((field(l, "query")?.to_owned(), l.to_owned())))
        .collect()
}

fn program_status_reply() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../zookeepr-vt/tests/fixtures/osc7501_probe_reply.bin");
    std::fs::read(path).unwrap()
}

fn assert_exactly_one_reply_each(lines: &BTreeMap<String, String>) {
    let status = program_status_reply();
    let mut bel = status[..status.len() - 2].to_vec();
    bel.push(0x07);
    for (name, reply) in [
        ("da1", DA1_REPLY.to_vec()),
        ("dsr", b"\x1b[0n".to_vec()),
        ("cpr", b"\x1b[1;4R".to_vec()),
        ("osc7501", status),
        ("osc7501-bel", bel),
    ] {
        let l = &lines[name];
        assert_eq!(
            (field(l, "replies"), field(l, "ok"), field(l, "reply")),
            (Some("1"), Some("1"), Some(hex(&reply).as_str())),
            "{l}"
        );
    }
}

fn probe_argv(out: &Path, queries: &str, wait_input: bool) -> Vec<String> {
    let mut argv = vec![
        probe().to_str().unwrap().to_owned(),
        "--out".to_owned(),
        out.to_str().unwrap().to_owned(),
        "--queries".to_owned(),
        queries.to_owned(),
        "--print".to_owned(),
        "\\e[2J\\e[Habc".to_owned(),
    ];
    if wait_input {
        argv.push("--wait-input".to_owned());
    }
    argv
}

const ALL: &str = "da1,dsr,cpr,osc7501,osc7501-bel";

#[test]
fn spawn_resize_kill_and_exit_codes() {
    let home = Home::new();
    let mut client = Client::connect(&home);

    let quick = client.terminal(&["cmd", "/c", "echo spawned& exit 3"], &home.work);
    assert_eq!(client.exit_code(&quick), Some(3));
    let read = client.call("terminal.read", json!({"id": quick, "lines": 10}));
    assert!(read["text"].as_str().unwrap().contains("spawned"), "{read}");

    // Resize from the owner reaches the program after SIZE_APPLIED; the exit code ends the stream.
    let shell = client.terminal(&["cmd", "/q"], &home.work);
    let s = client.attach(&shell, true);
    client.frame(&Frame::resize(
        s,
        SizeMsg {
            seq: 1,
            cols: 101,
            rows: 33,
        },
    ));
    client.until("SIZE_APPLIED", |c| !c.streams[&s].sizes.is_empty());
    client.input(s, b"mode con\r");
    client.until("101 columns", |c| {
        String::from_utf8_lossy(&c.streams[&s].data).contains("101")
    });
    let read = client.call("terminal.read", json!({"id": shell, "lines": 1}));
    assert_eq!((read["cols"].as_u64(), read["rows"].as_u64()), (Some(101), Some(33)));
    client.input(s, b"exit 7\r");
    client.until("CLOSE", |c| c.streams[&s].closed.is_some());
    assert_eq!(client.streams[&s].closed, Some(Some(CloseReason::Exited { code: 7 })));
    assert_eq!(client.exit_code(&shell), Some(7));

    // Kill: the console closes, the stream gets `CLOSE killed`.
    let victim = client.terminal(&["cmd", "/q"], &home.work);
    let s = client.attach(&victim, true);
    client.call("terminal.kill", json!({"id": victim}));
    client.until("CLOSE killed", |c| c.streams[&s].closed.is_some());
    assert_eq!(client.streams[&s].closed, Some(Some(CloseReason::Killed)));
    assert_eq!(client.record(&victim)["running"], false);
}

#[test]
fn probe_detached_exactly_one_reply_each() {
    // AC-VT-12 through the bundled ConPTY: the client never attaches.
    let home = Home::new();
    let mut client = Client::connect(&home);
    let out = home.file("probe.txt");
    let argv = probe_argv(&out, ALL, false);
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let id = client.terminal(&argv, &home.work);
    let lines = report(&mut client, &id, &out);
    assert_exactly_one_reply_each(&lines);
}

#[test]
fn probe_attached_still_exactly_one_reply_each() {
    // AC-VT-13: an owner and a second viewer are attached before the queries go out.
    let home = Home::new();
    let mut client = Client::connect(&home);
    let mut other = Client::connect(&home);
    let out = home.file("probe.txt");
    let argv = probe_argv(&out, ALL, true);
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let id = client.terminal(&argv, &home.work);
    let s = client.attach(&id, true);
    other.attach(&id, false);
    client.release_probe(s);
    let lines = report(&mut client, &id, &out);
    assert_exactly_one_reply_each(&lines);
}

#[test]
fn osc52_write_and_read_get_no_reply() {
    // AC-VT-18, AC-SEC-10: only the DA1 fence's reply comes back, detached and attached.
    let home = Home::new();
    let mut client = Client::connect(&home);
    for attached in [false, true] {
        let out = home.file(&format!("osc52-{attached}.txt"));
        let argv = probe_argv(&out, "osc52,da1", attached);
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        let id = client.terminal(&argv, &home.work);
        if attached {
            let s = client.attach(&id, true);
            client.release_probe(s);
        }
        let lines = report(&mut client, &id, &out);
        let l = &lines["osc52"];
        assert_eq!(
            (field(l, "replies"), field(l, "raw")),
            (Some("0"), Some(hex(DA1_REPLY).as_str())),
            "attached {attached}: {l}"
        );
    }
}
