//! The daemon lifecycle as real processes under a temp `ZOOKEEPR_HOME` (M1.D7, M1.D8): start classes after
//! `kill -9`, `core stop` and SIGTERM (AC-PERSIST-13, AC-CORE-19), safe mode on the third immediate crash,
//! reconcile of the previous run's records, `core stop` → `stopped{user}` and `core restart` → a new pid of the
//! CLI's own build (AC-CORE-17, AC-CORE-18 record forms), and, in `test-hooks` builds, idle exit on the virtual
//! clock (AC-CORE-12, AC-CORE-14 to AC-CORE-16).
//!
//! No terminal is created over the wire before M1.T9, so the "live terminal" rows are covered by seeding
//! `workspace.json` with the records a previous run left behind.
#![cfg(unix)]

use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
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
    extra_env: Vec<(&'static str, String)>,
}

impl Home {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zklc-{}-{}",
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
        Self {
            root,
            layout,
            extra_env: Vec::new(),
        }
    }

    fn command(&self, args: &[&str]) -> Command {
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

    /// Starts `core serve` and waits until it welcomes a `reporter` handshake. The probe is uncounted from its
    /// welcome on, so its (asynchronous) departure never moves the idle deadline.
    fn serve(&self) -> Child {
        let mut child = self.command(&["core", "serve"]).spawn().expect("spawn core serve");
        let start = Instant::now();
        while self.core()["pid"] != child.id() || Client::try_connect(self, "reporter").is_none() {
            if let Some(status) = child.try_wait().expect("try_wait") {
                panic!("core serve exited early: {status}");
            }
            assert!(start.elapsed() < DEADLINE, "core serve did not come up");
            thread::sleep(POLL);
        }
        child
    }

    fn cli(&self, args: &[&str]) -> (Value, i32) {
        let Output { status, stdout, .. } = self.command(args).output().expect("run cli");
        let text = String::from_utf8(stdout).expect("utf-8");
        let value = serde_json::from_str(text.trim()).unwrap_or_else(|_| panic!("cli printed {text:?}"));
        (value, status.code().expect("exit code"))
    }

    fn status(&self) -> Value {
        let (v, code) = self.cli(&["core", "status"]);
        assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");
        v["result"].clone()
    }

    fn json(&self, name: &str) -> Value {
        let path = self.layout.state.join(name);
        serde_json::from_slice(&std::fs::read(&path).unwrap_or_default()).unwrap_or(Value::Null)
    }

    fn core(&self) -> Value {
        self.json("core.json")
    }

    fn seed_workspace(&self, states: &[Value]) {
        std::fs::create_dir_all(&self.layout.state).expect("state dir");
        let terminals: Vec<Value> = states
            .iter()
            .enumerate()
            .map(|(n, state)| {
                json!({"id":format!("t_0000000{}", n + 1),"worktree":"/w","kind":{"type":"shell"},
                       "start_cwd":"/w","size":[80,24],"state":state,"created_by":{"type":"app"}})
            })
            .collect();
        let doc = json!({"version":1,"env":"native","projects":[],"terminals":terminals});
        std::fs::write(self.layout.state.join("workspace.json"), doc.to_string()).expect("seed");
    }

    fn states(&self) -> Vec<Value> {
        self.json("workspace.json")["terminals"]
            .as_array()
            .expect("terminals")
            .iter()
            .map(|t| t["state"].clone())
            .collect()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn wait_exit(child: &mut Child) -> ExitStatus {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            return status;
        }
        assert!(start.elapsed() < DEADLINE, "daemon did not exit");
        thread::sleep(POLL);
    }
}

fn kill9(child: &mut Child) {
    child.kill().expect("SIGKILL");
    child.wait().expect("reap");
}

fn sigterm(child: &Child) {
    let status = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .expect("kill -TERM");
    assert!(status.success());
}

#[test]
fn start_class_after_kill_and_stop() {
    // AC-PERSIST-13 (the CLI starts no daemon before M1.D5, so the test restarts it).
    let home = Home::new();
    let mut daemon = home.serve();
    assert_eq!(home.status()["start_class"], "clean");
    assert_eq!(
        home.core()["clean_exit"],
        false,
        "the unclean marker is on disk while serving"
    );
    kill9(&mut daemon);

    let mut daemon = home.serve();
    let status = home.status();
    assert_eq!(
        (status["start_class"].clone(), status["safe_mode"].clone()),
        (json!("crash"), json!(false))
    );
    let (v, code) = home.cli(&["core", "stop"]);
    assert_eq!(
        (code, v),
        (0, json!({"ok":true,"result":{"stopped":true,"terminals":0}}))
    );
    assert!(wait_exit(&mut daemon).success());
    assert_eq!(home.core()["clean_exit"], true);
    assert!(
        home.layout.socket.exists(),
        "the socket file is left for the next lock holder"
    );

    let mut daemon = home.serve();
    assert_eq!(home.status()["start_class"], "clean");
    let (_, code) = home.cli(&["core", "stop"]);
    assert_eq!(code, 0);
    wait_exit(&mut daemon);
    // No daemon: status says so, stop is a transport error, and nothing is started.
    assert_eq!(
        home.cli(&["core", "status"]),
        (json!({"ok":true,"result":{"running":false}}), 0)
    );
    let (v, code) = home.cli(&["core", "stop"]);
    assert_eq!((code, v["error"]["code"].clone()), (3, json!("unavailable")));
    assert_eq!(home.cli(&["core", "status"]).0["result"]["running"], false);
}

#[test]
fn repeated_startup_crashes_reach_safe_mode_on_the_third() {
    let home = Home::new();
    let mut daemon = home.serve();
    kill9(&mut daemon);
    let mut classes = Vec::new();
    for _ in 0..3 {
        let mut daemon = home.serve();
        let status = home.status();
        classes.push((status["start_class"].clone(), status["safe_mode"].clone()));
        kill9(&mut daemon);
    }
    assert_eq!(
        classes,
        vec![
            (json!("crash"), json!(false)),
            (json!("crash"), json!(false)),
            (json!("crash_loop"), json!(true)),
        ]
    );
    assert_eq!(home.core()["unclean_starts_ms"].as_array().map(Vec::len), Some(3));
}

#[test]
fn reconcile_then_core_stop_for_good_marks_stopped_user() {
    // AC-PERSIST-11 at daemon level, AC-CORE-17 record form.
    let home = Home::new();
    home.seed_workspace(&[
        json!({"type":"running"}),
        json!({"type":"pending"}),
        json!({"type":"exited","code":0}),
        json!({"type":"stopped","reason":"user"}),
    ]);
    let mut daemon = home.serve();
    let states = home.states();
    let log = std::fs::read_to_string(home.layout.core_log()).expect("core.log");
    assert!(log.contains("reconciled the previous run's terminals"), "{log}");
    // Reconciled and published before the socket answered; auto-resume (M3.A8) may already have moved the lost
    // shells on.
    for state in &states[..2] {
        assert!(
            ["lost", "pending", "running"].contains(&state["type"].as_str().unwrap_or_default()),
            "{states:?}"
        );
    }
    assert_eq!(
        states[2..],
        [
            json!({"type":"exited","code":0}),
            json!({"type":"stopped","reason":"user"})
        ]
    );
    let (v, code) = home.cli(&["core", "stop", "--no-resume"]);
    assert_eq!((code, v["result"]["stopped"].clone()), (0, json!(true)));
    assert!(wait_exit(&mut daemon).success());
    assert_eq!(
        home.states(),
        vec![
            json!({"type":"stopped","reason":"user"}),
            json!({"type":"stopped","reason":"user"}),
            json!({"type":"exited","code":0}),
            json!({"type":"stopped","reason":"user"}),
        ]
    );
    assert_eq!(home.core()["clean_exit"], true);
}

#[test]
fn sigterm_is_resumable_shutdown() {
    // AC-CORE-19: the seeded shell is resumed into a PTY holder first, so the TERM hands it over and its record
    // stays `running` (a TERM before the resume launched it leaves it `lost`:
    // sigterm_while_the_daemon_comes_up_is_resumable_shutdown).
    let home = Home::new();
    home.seed_workspace(&[json!({"type":"running"}), json!({"type":"exited","code":3})]);
    let mut daemon = home.serve();
    let start = Instant::now();
    while home.status()["live_terminals"] != 1 {
        assert!(start.elapsed() < DEADLINE, "not resumed: {:?}", home.states());
        thread::sleep(POLL);
    }
    sigterm(&daemon);
    let status = wait_exit(&mut daemon);
    assert_eq!(status.code(), Some(0));
    assert_eq!(home.core()["clean_exit"], true);
    let states = home.states();
    assert_eq!(
        states,
        vec![json!({"type":"running"}), json!({"type":"exited","code":3})]
    );
    assert!(
        !states.iter().any(|s| s["type"] == "stopped"),
        "SIGTERM is not core stop"
    );
    let log = std::fs::read_to_string(home.layout.core_log()).expect("core.log");
    assert!(log.contains("Signal"), "{log}");

    let mut daemon = home.serve();
    assert_eq!(home.status()["start_class"], "clean");
    home.cli(&["core", "stop"]);
    wait_exit(&mut daemon);
}

/// AC-CORE-19 in the window between the socket answering and the server's stop taking SIGTERM (the hold point
/// `serve.signals` keeps it open): the TERM is kept and drains the daemon once it can, the same planned, resumable
/// shutdown, never the default action that kills it. The seeded shell's resume launch is held too: no holder runs
/// it when the TERM lands, so its record ends `lost`.
#[cfg(feature = "test-hooks")]
#[test]
fn sigterm_while_the_daemon_comes_up_is_resumable_shutdown() {
    let mut home = Home::new();
    home.extra_env
        .push(("ZOOKEEPR_TEST_HOLD", "serve.signals,resume.spawn".to_owned()));
    home.seed_workspace(&[json!({"type":"running"}), json!({"type":"exited","code":3})]);
    let mut daemon = home.serve();
    let start = Instant::now();
    while !std::fs::read_to_string(home.layout.core_log())
        .unwrap_or_default()
        .contains("test hold: serve.signals waits")
    {
        assert!(start.elapsed() < DEADLINE, "core serve never reached serve.signals");
        thread::sleep(POLL);
    }
    // Without a watch yet, the default action ends the daemon here: no release, exit by signal.
    sigterm(&daemon);
    let mut client = Client::connect(&home, "cli");
    assert_eq!(
        client
            .call("test.release", json!({"point": "serve.signals"}))
            .expect("released")["released"],
        true
    );
    assert_eq!(wait_exit(&mut daemon).code(), Some(0));
    assert_eq!(home.core()["clean_exit"], true);
    assert_eq!(
        home.states(),
        vec![json!({"type":"lost"}), json!({"type":"exited","code":3})]
    );
    let log = std::fs::read_to_string(home.layout.core_log()).expect("core.log");
    assert!(log.contains("Signal"), "{log}");
}

#[test]
fn core_restart_keeps_terminals_running() {
    // AC-CORE-18 record form: the seeded shell is resumed (M3.A8) into a PTY holder; `core restart` hands it over,
    // the CLI starts its own build once the old daemon is gone, and the new daemon adopts the same shell process.
    let home = Home::new();
    home.seed_workspace(&[json!({"type":"running"})]);
    let mut old = home.serve();
    let start = Instant::now();
    while home.status()["live_terminals"] != 1 {
        assert!(start.elapsed() < DEADLINE, "not resumed: {:?}", home.states());
        thread::sleep(POLL);
    }
    // Its process identity is recorded right after it went live.
    let start = Instant::now();
    let shell = loop {
        let pid_start = home.json("workspace.json")["terminals"][0]["pid_start"].clone();
        if !pid_start.is_null() {
            break pid_start;
        }
        assert!(
            start.elapsed() < DEADLINE,
            "no process identity: {:?}",
            home.json("workspace.json")
        );
        thread::sleep(POLL);
    };
    let shell_pid = shell[0].as_u64().expect("the shell's pid") as u32;
    let (v, code) = home.cli(&["core", "restart"]);
    assert_eq!(
        (code, v),
        (0, json!({"ok":true,"result":{"restarted":true,"terminals":1}}))
    );
    assert!(wait_exit(&mut old).success());
    let status = home.status();
    assert_eq!(status["running"], true);
    assert_ne!(status["pid"], old.id());
    let version = String::from_utf8(home.command(&["--version"]).output().expect("version").stdout).unwrap();
    assert_eq!(
        format!("zookeepr {}", status["build"].as_str().unwrap()),
        version.trim()
    );
    assert_eq!(status["start_class"], "clean");
    // The record stayed `running` through the old daemon's drain (its holder still ran it), and the new daemon
    // adopted it instead of reconciling it lost.
    let log = std::fs::read_to_string(home.layout.core_log()).expect("core.log");
    let after = log
        .split_once("handed the terminals over to their holders terminals=1")
        .unwrap_or_else(|| panic!("the old daemon's handover: {log}"))
        .1;
    assert!(
        after.contains("committed final terminal states kind=Restart terminals=0"),
        "{log}"
    );
    assert!(!after.contains("reconciled the previous run's terminals"), "{log}");
    assert!(after.contains("adopted a held terminal"), "{log}");
    assert_eq!(home.states(), vec![json!({"type":"running"})]);
    assert_eq!(home.status()["live_terminals"], 1);
    assert_eq!(
        home.json("workspace.json")["terminals"][0]["pid_start"],
        shell,
        "the same shell process"
    );
    let stat = std::fs::read_to_string(format!("/proc/{shell_pid}/stat")).expect("the shell still runs");
    assert!(!stat.contains(") Z "), "{stat}");
    let new_pid = status["pid"].as_u64().unwrap();
    let (v, code) = home.cli(&["core", "stop"]);
    assert_eq!((code, v["result"]["stopped"].clone()), (0, json!(true)));
    // The respawned daemon is not our child: wait for its core.lock to be released.
    let start = Instant::now();
    while zookeepr::ipc::server::CoreLock::try_acquire(&home.layout.core_lock())
        .expect("lock")
        .is_none()
    {
        assert!(start.elapsed() < DEADLINE, "daemon {new_pid} did not exit");
        thread::sleep(POLL);
    }
}

/// A wire client of the daemon under test.
struct Client {
    sock: UnixStream,
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))] // request ids: only the test-hooks cases call methods
    next: u64,
}

impl Client {
    fn try_connect(home: &Home, role: &str) -> Option<Client> {
        let sock = UnixStream::connect(&home.layout.socket).ok()?;
        sock.set_read_timeout(Some(DEADLINE)).expect("timeout");
        let mut c = Client { sock, next: 1 };
        c.send(&json!({"hello":{"proto":PROTO,"client":role,"build":"t"}}));
        matches!(c.recv(), Some(DaemonMsg::Welcome(_))).then_some(c)
    }

    fn connect(home: &Home, role: &str) -> Client {
        Client::try_connect(home, role).expect("welcomed")
    }

    /// Sends `msg`; a daemon that already closed the connection shows up as EOF on the next `recv`.
    fn send(&mut self, msg: &Value) {
        let _ = write_frame(&mut self.sock, 0, Kind::Msg, &serde_json::to_vec(msg).unwrap());
    }

    fn recv(&mut self) -> Option<DaemonMsg> {
        match read_frame(&mut self.sock, Origin::Daemon) {
            Ok(Some(frame)) => Some(decode_daemon_msg(frame.payload()).expect("message")),
            _ => None,
        }
    }

    /// Calls `m`; `None` when the daemon closed the connection or is already draining (`busy`).
    #[cfg(feature = "test-hooks")]
    fn call(&mut self, m: &str, p: Value) -> Option<Value> {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"id":id,"m":m,"p":p}));
        loop {
            match self.recv()? {
                DaemonMsg::Response(r) if r.id == id => match r.reply {
                    Reply::Ok(v) => return Some(v),
                    Reply::Err(e) if e.code == zookeepr_proto::error::ErrorCode::Busy => return None,
                    other => panic!("{m} failed: {other:?}"),
                },
                _ => {}
            }
        }
    }

    #[cfg(feature = "test-hooks")]
    fn eof(&mut self) -> bool {
        while let Some(msg) = self.recv() {
            assert!(!matches!(msg, DaemonMsg::Response(_)), "unexpected {msg:?}");
        }
        true
    }
}

#[test]
fn test_clock_is_absent_without_the_hook() {
    let home = Home::new();
    let mut daemon = home.serve();
    let mut c = Client::connect(&home, "reporter");
    c.send(&json!({"id":1,"m":"test.clock","p":{"advance_ms":60000}}));
    match c.recv() {
        Some(DaemonMsg::Response(r)) => {
            assert!(matches!(r.reply, Reply::Err(e) if e.message.contains("unknown method")))
        }
        other => panic!("{other:?}"),
    }
    home.cli(&["core", "stop"]);
    wait_exit(&mut daemon);
}

#[cfg(feature = "test-hooks")]
mod virtual_clock {
    use super::*;

    fn home() -> Home {
        let mut home = Home::new();
        home.extra_env.push(("ZOOKEEPR_TEST_CLOCK", "virtual".to_owned()));
        std::fs::create_dir_all(home.root.join("test")).expect("test dir");
        std::fs::write(home.root.join("test/clock.json"), r#"{"now_ms":1765612300000}"#).expect("clock");
        home
    }

    fn still_running(daemon: &mut Child) -> bool {
        daemon.try_wait().expect("try_wait").is_none()
    }

    #[test]
    fn idle_exit_ignores_keepalive_and_reporter() {
        // AC-CORE-12.
        let home = home();
        let mut daemon = home.serve();
        let mut keeper = Client::connect(&home, "keepalive");
        let mut reporter = Client::connect(&home, "reporter");
        // Nothing counted has connected since the start: the deadline is 60 s after it.
        let now = reporter
            .call("test.clock", json!({"advance_ms":59_999}))
            .expect("answered");
        assert_eq!(now["now_ms"], 1_765_612_359_999u64);
        assert!(still_running(&mut daemon));
        assert_eq!(
            reporter.call("core.status", json!({})).expect("status")["running"],
            true
        );
        // The reply may race the drain: either it arrives or the connection closes.
        let _ = reporter.call("test.clock", json!({"advance_ms":1}));
        assert_eq!(wait_exit(&mut daemon).code(), Some(0));
        assert!(keeper.eof() && reporter.eof());
    }

    #[test]
    fn counted_clients_hold_the_daemon_up() {
        // AC-CORE-11 / AC-CORE-15: a cli connection holds it; once it is gone (killed), 60 s later it exits.
        let home = home();
        let mut daemon = home.serve();
        let mut reporter = Client::connect(&home, "reporter");
        let cli = Client::connect(&home, "cli");
        reporter
            .call("test.clock", json!({"advance_ms":120_000}))
            .expect("answered");
        assert!(still_running(&mut daemon));
        drop(cli);
        // The daemon sees the close on its reader thread; each advance runs out a minute after it.
        let start = Instant::now();
        while still_running(&mut daemon) {
            assert!(
                start.elapsed() < DEADLINE,
                "no idle exit after the cli connection closed"
            );
            let _ = reporter.call("test.clock", json!({"advance_ms":60_000}));
            thread::sleep(POLL);
        }
        assert_eq!(wait_exit(&mut daemon).code(), Some(0));
    }

    #[test]
    fn idle_exit_is_clean() {
        // AC-CORE-14, AC-CORE-16: exited and stopped records do not hold the daemon.
        let home = home();
        home.seed_workspace(&[
            json!({"type":"exited","code":0}),
            json!({"type":"stopped","reason":"user"}),
        ]);
        let mut daemon = home.serve();
        let mut reporter = Client::connect(&home, "reporter");
        reporter
            .call("test.clock", json!({"advance_ms":59_999}))
            .expect("answered");
        assert!(still_running(&mut daemon));
        let _ = reporter.call("test.clock", json!({"advance_ms":1}));
        assert_eq!(wait_exit(&mut daemon).code(), Some(0));
        assert_eq!(home.core()["clean_exit"], true);
        let log = std::fs::read_to_string(home.layout.core_log()).expect("core.log");
        assert!(log.contains("idle for 60 s"), "{log}");
        assert!(home.layout.socket.exists());
        let mut daemon = home.serve();
        assert_eq!(home.status()["start_class"], "clean");
        home.cli(&["core", "stop"]);
        wait_exit(&mut daemon);
    }
}
