//! The Windows core over its real `AF_UNIX` socket (D45, M1.T6): `zookeepr core serve` binds with user-only
//! DACLs on the run dir and the socket, `zookeepr core status` reaches it, `terminal.new` + `terminal.attach` run
//! a program on the bundled ConPTY and stream its output, a killed daemon's stale socket is replaced by the next
//! `core serve`, and `core stop` ends it. Each test has its own temp `ZOOKEEPR_HOME`.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use uds_windows::UnixStream;
use zookeepr::layout::{RealFacts, current_platform};
use zookeepr_proto::frame::{Frame, Kind, Origin, read_frame, write_frame};
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::layout::{Env, Inputs, Layout, resolve};
use zookeepr_proto::msg::{DaemonMsg, Reply, decode_daemon_msg};

const DEADLINE: Duration = Duration::from_secs(30);

struct Home {
    root: PathBuf,
    layout: Layout,
}

impl Home {
    fn new() -> Home {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zkw-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("work")).unwrap();
        let mut env = Env::new();
        env.insert("ZOOKEEPR_HOME", root.to_str().unwrap());
        let layout = resolve(&Inputs {
            platform: current_platform(),
            env: &env,
            cwd: "C:\\",
            facts: &RealFacts::new(),
        })
        .unwrap();
        Home { root, layout }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_zookeepr"));
        cmd.args(args).env("ZOOKEEPR_HOME", &self.root).stdin(Stdio::null());
        cmd
    }

    fn serve(&self) -> Child {
        let mut child = self.command(&["core", "serve"]).stdout(Stdio::null()).spawn().unwrap();
        let start = Instant::now();
        while Client::try_connect(self).is_none() {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("core serve exited early: {status}");
            }
            assert!(start.elapsed() < DEADLINE, "core serve never accepted");
            thread::sleep(Duration::from_millis(10));
        }
        child
    }

    fn cli(&self, args: &[&str]) -> (Value, i32) {
        let out = self.command(args).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let value = serde_json::from_str(text.trim())
            .unwrap_or_else(|_| panic!("cli printed {text:?}; stderr {}", String::from_utf8_lossy(&out.stderr)));
        (value, out.status.code().unwrap())
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn wait_exit(child: &mut Child) {
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < DEADLINE, "the daemon did not exit");
        thread::sleep(Duration::from_millis(10));
    }
}

struct Client {
    sock: UnixStream,
    next: u64,
    /// Data bytes per stream, paint and live.
    data: Vec<(u32, Vec<u8>)>,
}

impl Client {
    fn try_connect(home: &Home) -> Option<Client> {
        let sock = UnixStream::connect(&home.layout.socket).ok()?;
        sock.set_read_timeout(Some(DEADLINE)).unwrap();
        let mut client = Client {
            sock,
            next: 1,
            data: Vec::new(),
        };
        client.send(&json!({"hello":{"proto":PROTO,"client":"app","build":"t"}}));
        matches!(client.recv(), Some(DaemonMsg::Welcome(_))).then_some(client)
    }

    fn send(&mut self, msg: &Value) {
        write_frame(&mut self.sock, 0, Kind::Msg, &serde_json::to_vec(msg).unwrap()).unwrap();
    }

    /// The next stream-0 message; stream frames meanwhile are kept (and live data credited).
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
        if frame.kind() == Kind::Data {
            self.data.push((frame.stream(), frame.payload().to_vec()));
            let credit = Frame::credit(frame.stream(), u32::try_from(frame.payload().len()).unwrap());
            std::io::Write::write_all(&mut self.sock, &credit.to_bytes()).unwrap();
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

    fn text(&self, stream: u32) -> String {
        let bytes: Vec<u8> = self
            .data
            .iter()
            .filter(|(s, _)| *s == stream)
            .flat_map(|(_, b)| b.clone())
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// Reads stream frames until `stream` carried `what`.
    fn until_data(&mut self, stream: u32, what: &str) {
        let start = Instant::now();
        while !self.text(stream).contains(what) {
            assert!(
                start.elapsed() < DEADLINE,
                "{what:?} not on stream {stream}: {:?}",
                self.text(stream)
            );
            let frame = read_frame(&mut self.sock, Origin::Daemon).unwrap().expect("frame");
            self.stream_frame(&frame);
        }
    }
}

/// `icacls` of `path`: its ACE lines.
fn aces(path: &Path) -> Vec<String> {
    let out = Command::new("icacls").arg(path).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.lines()
        .map(|line| line.replace(&path.display().to_string(), ""))
        .map(|line| line.trim().to_owned())
        .filter(|line| line.contains(":("))
        .collect()
}

#[test]
fn core_serve_status_and_a_terminal_over_the_socket() {
    let home = Home::new();
    let mut daemon = home.serve();

    // User-only DACLs: one ACE each, this user's (S6).
    let user = std::env::var("USERNAME").unwrap();
    let run = home.layout.socket.parent().unwrap();
    let dir = aces(run);
    assert_eq!(dir.len(), 1, "{dir:?}");
    assert!(dir[0].contains(&user) && dir[0].contains("(OI)(CI)(F)"), "{dir:?}");
    let sock = aces(&home.layout.socket);
    assert_eq!(sock.len(), 1, "{sock:?}");
    assert!(sock[0].contains(&user) && sock[0].ends_with("(F)"), "{sock:?}");

    let (status, code) = home.cli(&["core", "status"]);
    assert_eq!((code, &status["ok"]), (0, &json!(true)), "{status}");
    assert_eq!(status["result"]["pid"], json!(daemon.id()), "{status}");

    let mut app = Client::try_connect(&home).expect("welcomed");
    let work = home.root.join("work");
    let made = app.call(
        "terminal.new",
        json!({"argv":["cmd","/c","echo zk-sock& ping -n 30 127.0.0.1 >NUL"],"cwd":work}),
    );
    let id = made["id"].clone();
    let attached = app.call("terminal.attach", json!({"id":id,"cols":80,"rows":24,"owner":true}));
    let stream = u32::try_from(attached["stream"].as_u64().unwrap()).unwrap();
    app.until_data(stream, "zk-sock");
    let read = app.call("terminal.read", json!({"id":id}));
    assert!(read["text"].as_str().unwrap().contains("zk-sock"), "{read}");
    app.call("terminal.close", json!({"id":id}));

    let (stopped, code) = home.cli(&["core", "stop"]);
    assert_eq!(code, 0, "{stopped}");
    wait_exit(&mut daemon);
}

#[test]
fn a_killed_daemons_stale_socket_is_replaced() {
    let home = Home::new();
    let mut first = home.serve();
    first.kill().unwrap();
    first.wait().unwrap();
    assert!(home.layout.socket.exists(), "the stale socket file stays behind");
    // Refused, not "not found" (S6): nobody listens on the stale file.
    let refused = UnixStream::connect(&home.layout.socket).unwrap_err();
    assert_eq!(refused.raw_os_error(), Some(10061), "{refused}");
    let mut second = home.serve();
    let (status, code) = home.cli(&["core", "status"]);
    assert_eq!((code, &status["result"]["pid"]), (0, &json!(second.id())), "{status}");
    second.kill().unwrap();
    second.wait().unwrap();
}
