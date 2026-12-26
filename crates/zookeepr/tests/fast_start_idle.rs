//! Idle exit in-process over real sockets with the virtual clock (M1.D8): `keepalive` and `reporter`
//! connections are not counted, `app`/`cli` ones hold the daemon up, the deadline is 60 s after the last counted
//! client left or the terminal counts dropped to zero, and `Server::advance_clock` (the in-process form of the
//! `test-hooks` wire method `test.clock`) returns after the timer has fired
//! (AC-CORE-10, -11, -12, -13 in-process forms). Part of the mutation suite.
#![cfg(unix)]

use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::{Map, Value, json};
use zookeepr::core::dispatch::StopKind;
use zookeepr::core::info::{DaemonInfo, env_info};
use zookeepr::ipc::clock::DaemonClock;
use zookeepr::ipc::server::{Config, CoreLock, Lifecycle, Server};
use zookeepr::layout::{RealFacts, current_platform, prepare_run_dir};
use zookeepr_proto::frame::{Kind, Origin, read_frame, write_frame};
use zookeepr_proto::handshake::{PROTO, Persistence};
use zookeepr_proto::layout::{Env, Inputs, Layout, resolve};
use zookeepr_proto::mgmt::StartClass;
use zookeepr_proto::msg::{DaemonMsg, Reply, decode_daemon_msg};

const T0: u64 = 1_765_612_300_000;

struct Home {
    root: PathBuf,
    layout: Layout,
}

impl Home {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zkfi-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("home");
        let mut env = Env::new();
        env.insert("ZOOKEEPR_HOME", root.to_str().expect("utf-8 temp dir"));
        let layout = resolve(&Inputs {
            platform: current_platform(),
            env: &env,
            cwd: "/",
            facts: &RealFacts::new(),
        })
        .expect("layout");
        std::fs::create_dir_all(&layout.state).expect("state dir");
        prepare_run_dir(&layout).expect("run dir");
        Self { root, layout }
    }

    fn serve(&self, live_terminals: u32, pending: u32) -> Arc<Server> {
        let lock = CoreLock::try_acquire(&self.layout.core_lock())
            .expect("lock")
            .expect("free");
        let info = DaemonInfo {
            proto: PROTO,
            build: "0.0.0-test".to_owned(),
            pid: 1,
            started_ms: T0,
            env: env_info(self.layout.platform, None, "/home/u", None, 1000),
            start_class: StartClass::Clean,
            rebooted: false,
            safe_mode: false,
            logout_ends: false,
            persistence: Persistence::Durable,
            features: Vec::new(),
            warnings: Vec::new(),
            paths: Map::new(),
        };
        let config = Config {
            socket: self.layout.socket.clone(),
            queue_cap: 1 << 20,
            info,
        };
        let life = Lifecycle {
            clock: Arc::new(DaemonClock::virtual_at(T0)),
            live_terminals,
            pending,
        };
        Arc::new(Server::start_daemon(lock, config, life).expect("serve"))
    }

    fn client(&self, role: &str) -> Client {
        let sock = UnixStream::connect(&self.layout.socket).expect("connect");
        sock.set_read_timeout(Some(Duration::from_secs(10))).expect("timeout");
        let mut c = Client { sock, next: 1 };
        c.send(&json!({"hello":{"proto":PROTO,"client":role,"build":"t"}}));
        assert!(matches!(c.recv(), Some(DaemonMsg::Welcome(_))), "{role} welcomed");
        c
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
    fn send(&mut self, msg: &Value) {
        let _ = write_frame(&mut self.sock, 0, Kind::Msg, &serde_json::to_vec(msg).expect("json"));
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
            match self.recv().expect("answer") {
                DaemonMsg::Response(r) if r.id == id => match r.reply {
                    Reply::Ok(v) => return v,
                    other => panic!("{m}: {other:?}"),
                },
                _ => {}
            }
        }
    }
}

/// Watches for the server's stop reason on a helper thread.
fn stop_watch(server: &Arc<Server>) -> mpsc::Receiver<StopKind> {
    let (tx, rx) = mpsc::channel();
    let server = Arc::clone(server);
    thread::spawn(move || {
        let _ = tx.send(server.wait_stop());
    });
    rx
}

fn stopped(rx: &mpsc::Receiver<StopKind>) -> Option<StopKind> {
    rx.try_recv().ok()
}

#[test]
fn keepalive_and_reporter_do_not_hold_the_daemon() {
    let home = Home::new();
    let server = home.serve(0, 0);
    let rx = stop_watch(&server);
    let _keeper = home.client("keepalive");
    let mut reporter = home.client("reporter");
    assert_eq!(server.advance_clock(59_999), T0 + 59_999);
    assert_eq!(stopped(&rx), None);
    assert_eq!(reporter.call("core.status", json!({}))["running"], true);
    assert_eq!(server.advance_clock(1), T0 + 60_000);
    // `advance_clock` returns after the due timer fired, so the stop request is already recorded.
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(StopKind::Idle));
}

#[test]
fn counted_client_moves_the_deadline() {
    // AC-CORE-10 shape: a cli connection from 30 s to 40 s moves the exit to 100 s.
    let home = Home::new();
    let server = home.serve(0, 0);
    let rx = stop_watch(&server);
    let _reporter = home.client("reporter");
    server.advance_clock(30_000);
    let mut cli = home.client("cli");
    assert_eq!(cli.call("core.status", json!({}))["running"], true);
    server.advance_clock(10_000);
    assert_eq!(server.advance_clock(50_000), T0 + 90_000);
    assert_eq!(stopped(&rx), None, "a counted client holds the daemon up");
    drop(cli);
    // The close is processed on the daemon's reader thread; once it is, the exit is 60 s later.
    for second in 1..60 {
        thread::sleep(Duration::from_millis(1));
        server.advance_clock(1_000);
        assert_eq!(
            stopped(&rx),
            None,
            "exited {second} s after the close; the minute was not over"
        );
    }
    let start = std::time::Instant::now();
    while stopped(&rx).is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "no idle exit after the cli connection closed"
        );
        server.advance_clock(1_000);
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn terminal_counts_hold_the_daemon_and_restart_it_from_zero() {
    // AC-CORE-13 shape: pending work and live terminals block idle exit; 60 s after the last clears it exits.
    let home = Home::new();
    let server = home.serve(0, 1);
    let rx = stop_watch(&server);
    let mut reporter = home.client("reporter");
    server.advance_clock(120_000);
    assert_eq!(stopped(&rx), None);
    server.set_terminals(2, 0);
    server.advance_clock(120_000);
    assert_eq!(stopped(&rx), None);
    assert_eq!(reporter.call("core.status", json!({}))["live_terminals"], 2);
    server.set_terminals(0, 0);
    server.advance_clock(59_999);
    assert_eq!(stopped(&rx), None);
    server.advance_clock(1);
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(StopKind::Idle));
}

#[test]
fn closed_admission_answers_busy() {
    let home = Home::new();
    let server = home.serve(0, 0);
    let mut reporter = home.client("reporter");
    server.close_admission();
    reporter.send(&json!({"id":9,"m":"core.status","p":{}}));
    match reporter.recv() {
        Some(DaemonMsg::Response(r)) => {
            assert!(matches!(r.reply, Reply::Err(e) if e.code == zookeepr_proto::error::ErrorCode::Busy));
        }
        other => panic!("{other:?}"),
    }
    let stop = server.stop_handle();
    stop.request(StopKind::Signal);
    assert_eq!(server.wait_stop(), StopKind::Signal);
}
