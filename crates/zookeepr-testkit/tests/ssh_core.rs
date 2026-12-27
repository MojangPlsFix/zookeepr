//! The core on a server, reached through a real `sshd` (docs/acceptance/servers.md, section A). What needs a login manager is
//! in `ssh_lifetime.rs`.
#![cfg(all(target_os = "linux", feature = "test-hooks"))]

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

use serde_json::{Value, json};
use zookeepr_proto::frame::{Frame, Kind, Origin, read_frame};
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::msg::{DaemonMsg, Reply, decode_daemon_msg};
use zookeepr_testkit::sshd::HOST;
use zookeepr_testkit::{Must as _, PATIENCE, Relay, Sshd, bin, eventually, sh_quote, skip_without};

/// A server, or this test ends here.
macro_rules! sshd {
    () => {
        match Sshd::start() {
            Ok(sshd) => sshd,
            Err(why) => return skip_without("sshd", &why),
        }
    };
}

/// The `result` of `zookeepr <args>` typed in a login.
#[track_caller]
fn cli(sshd: &Sshd, args: &str) -> Value {
    let out = sshd.run(&format!("{} {args}", sh_quote(bin("zookeepr").to_str().must("UTF-8"))));
    let text = String::from_utf8_lossy(&out.stdout);
    let answer: Value = serde_json::from_str(text.trim()).must(format!("{args}: {text}"));
    assert_eq!(answer["ok"], true, "{args}: {answer}");
    answer["result"].clone()
}

/// A project on the server and a terminal in it that runs the shell code `run`; returns the terminal's id.
fn terminal(sshd: &Sshd, run: &str) -> String {
    fs::create_dir(sshd.home().join("project")).must("mkdir");
    cli(sshd, "project add --folder project");
    let worktrees = cli(sshd, "worktree list");
    let worktree = worktrees[0]["id"].as_str().must("a worktree");
    let made = cli(
        sshd,
        &format!("terminal new --worktree {worktree} -- sh -c {}", sh_quote(run)),
    );
    made["id"].as_str().must("a terminal").to_owned()
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn runs(pid: &str) -> bool {
    !pid.is_empty() && Path::new("/proc").join(pid).exists()
}

/// The app's connection: `core connect` over `ssh`.
struct Link {
    ssh: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    id: u64,
    /// The bridge's pid on the server.
    bridge: String,
}

impl Link {
    fn open(sshd: &Sshd, app: &str) -> Link {
        let zookeepr = bin("zookeepr");
        let command = format!(
            "echo $$ >bridge; exec {} core connect",
            sh_quote(zookeepr.to_str().must("UTF-8"))
        );
        let mut ssh = sshd.ssh();
        ssh.args(["-T", "--", HOST, &command]);
        let mut ssh = ssh
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .must("start ssh");
        let mut link = Link {
            stdin: ssh.stdin.take().must("stdin"),
            stdout: ssh.stdout.take().must("stdout"),
            ssh,
            id: 0,
            bridge: String::new(),
        };
        link.msg(&json!({"hello": {"proto": PROTO, "client": "app", "build": "t", "app": app}}));
        let answer = link.recv();
        assert!(matches!(answer, DaemonMsg::Welcome(_)), "{answer:?}");
        link.bridge = read(&sshd.home().join("bridge")).trim().to_owned();
        assert!(runs(&link.bridge));
        link
    }

    fn frame(&mut self, stream: u32, kind: Kind, bytes: Vec<u8>) {
        let frame = Frame::new(stream, kind, bytes).must("a frame");
        self.stdin.write_all(&frame.to_bytes()).must("send");
    }

    fn msg(&mut self, msg: &Value) {
        self.frame(0, Kind::Msg, serde_json::to_vec(msg).must("encode"));
    }

    fn request(&mut self, m: &str, p: &Value) {
        self.id += 1;
        self.msg(&json!({"id": self.id, "m": m, "p": p}));
    }

    /// The next message, past the terminals' output.
    fn recv(&mut self) -> DaemonMsg {
        loop {
            let frame = read_frame(&mut self.stdout, Origin::Daemon)
                .must("read")
                .must("a message");
            if frame.kind() == Kind::Msg {
                return decode_daemon_msg(frame.payload()).must("decode");
            }
        }
    }

    fn ok(&mut self, m: &str, p: &Value) -> Value {
        self.request(m, p);
        loop {
            if let DaemonMsg::Response(answer) = self.recv()
                && answer.id == self.id
            {
                let Reply::Ok(value) = answer.reply else {
                    panic!("{m}: {:?}", answer.reply)
                };
                return value;
            }
        }
    }

    /// The app gave up on it.
    fn kill(mut self) {
        self.ssh.kill().must("kill ssh");
        self.ssh.wait().must("wait");
    }
}

/// AC-SSH-08 to AC-SSH-10: a key and a request sent into a cut connection arrive on the server when the network is back.
/// They do nothing once the same app has another connection, whose `hello` ends the old bridge at once. Another app's
/// connection leaves the old one alone, so there both are carried out: that is what the rule prevents.
#[test]
fn what_an_app_sent_before_a_cut_does_nothing_after_it_is_back() {
    for (next, replaced) in [("one app", true), ("another computer's app", false)] {
        let mut sshd = sshd!();
        let relay = Relay::to(sshd.addr());
        let got = sshd.home().join("got");
        let id = terminal(&sshd, "cat >../got");
        let late = sshd.home().join("late");
        fs::create_dir(&late).must("mkdir");
        sshd.via(relay.addr());

        let mut old = Link::open(&sshd, "one app");
        let attached = old.ok(
            "terminal.attach",
            &json!({"id": id, "cols": 80, "rows": 24, "owner": true}),
        );
        let stream = u32::try_from(attached["stream"].as_u64().must("a stream")).must("a stream");
        old.frame(stream, Kind::Data, b"before\r".to_vec());
        eventually("the first line", PATIENCE, || read(&got) == "before\n");

        relay.cut_open();
        old.frame(stream, Kind::Data, b"late\r".to_vec());
        old.request("project.add", &json!({"path": late, "folder": true}));
        let bridge = old.bridge.clone();
        let mut new = Link::open(&sshd, next);
        // Not before the whole other sign-in: `ssh` has to have sent what it was given.
        old.kill();
        if replaced {
            eventually("the old bridge to end while still cut off", PATIENCE, || !runs(&bridge));
        } else {
            assert!(runs(&bridge));
        }
        relay.heal();
        eventually("the old connection to end", PATIENCE, || relay.open() == 1);
        eventually("the old bridge to end", PATIENCE, || !runs(&bridge));

        // Typed now, it comes after everything the old connection still brought.
        let send = json!({"id": id, "text": "after"});
        new.ok("terminal.send", &send);
        let want = if replaced {
            "before\nafter\n"
        } else {
            "before\nlate\nafter\n"
        };
        eventually("the last line", PATIENCE, || read(&got).ends_with("after\n"));
        assert_eq!(read(&got), want, "{next}");
        let projects = new.ok("project.list", &json!({}));
        assert_eq!(
            projects.as_array().map(Vec::len),
            Some(if replaced { 1 } else { 2 }),
            "{projects}"
        );
        cli(&sshd, "core stop");
    }
}

/// AC-SSH-05 to AC-SSH-07: without a systemd manager the core, its holder and the program outlive the connection that started
/// them; a login that has `$XDG_RUNTIME_DIR` reaches them, and so does the core it starts once theirs died.
#[test]
fn a_core_outlives_its_login_and_every_other_login_finds_it() {
    let mut sshd = sshd!();
    terminal(&sshd, "echo $$ >../program; exec sleep 1000");
    let program = sshd.home().join("program");
    eventually("the program", PATIENCE, || read(&program).ends_with('\n'));
    let program = read(&program).trim().to_owned();
    let first = cli(&sshd, "core status");
    let run = sshd.home().join(".local/state/zookeepr/run");
    assert_eq!(first["paths"]["run"], json!(run));
    assert_eq!(
        (&first["persistence"], &first["warnings"]),
        (&json!("durable"), &json!([]))
    );
    sshd.kill_connections();
    assert!(runs(&program));

    let runtime = sshd.home().join("runtime");
    fs::DirBuilder::new().mode(0o700).create(&runtime).must("mkdir");
    sshd.env("XDG_RUNTIME_DIR", runtime.to_str().must("UTF-8"));
    assert_eq!(cli(&sshd, "core status")["pid"], first["pid"]);
    Link::open(&sshd, "app").kill();
    assert!(!runtime.join("zookeepr").exists(), "a second run dir");

    sshd.run(&format!("kill -9 {}", first["pid"]));
    cli(&sshd, "worktree list");
    let next = cli(&sshd, "core status");
    assert_ne!(next["pid"], first["pid"]);
    assert_eq!(
        (&next["paths"]["run"], &next["live_terminals"]),
        (&json!(run), &json!(1))
    );
    assert!(runs(&program));
    cli(&sshd, "core stop");
}
