//! The core socket server in-process over real sockets under a temp `ZOOKEEPR_HOME` (M1.D6): handshake accept
//! and refusal, request id correlation, the management envelope after `refused`, protocol errors closing only
//! the offender, monotonic event `seq` after the subscription snapshot, and the 8 MiB slow-consumer shutdown
//! with resubscription. AC-PROTO-03, -04, -06, -07, -09, -11, -34 (in-process forms). Part of the mutation suite.
#![cfg(unix)]

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::{Map, Value, json};
use zookeepr::core::dispatch::MAX_JSON_DEPTH;
use zookeepr::core::dispatch::StopKind;
use zookeepr::core::info::{DaemonInfo, env_info};
use zookeepr::core::queue::CLIENT_QUEUE_CAP;
use zookeepr::ipc::server::{Config, CoreLock, Server};
use zookeepr::layout::{RealFacts, current_platform, prepare_run_dir};
use zookeepr_proto::error::{ErrorCode, PROTO_MISMATCH_HINT};
use zookeepr_proto::frame::{FrameError, HEADER_LEN, Kind, MAX_PAYLOAD, Origin, ReadError, read_frame, write_frame};
use zookeepr_proto::handshake::{PROTO, Persistence, RefusedCode};
use zookeepr_proto::layout::{Env, Inputs, Layout, resolve};
use zookeepr_proto::mgmt::StartClass;
use zookeepr_proto::msg::{DaemonMsg, EventBody, RecordKind, Reply, Response, decode_daemon_msg};

const PID: u32 = 4242;

struct Home {
    root: PathBuf,
    layout: Layout,
}

impl Home {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zkfs-{}-{}",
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

    fn serve(&self, queue_cap: usize) -> Server {
        let lock = CoreLock::try_acquire(&self.layout.core_lock())
            .expect("lock")
            .expect("free");
        let info = DaemonInfo {
            proto: PROTO,
            build: "0.0.0-test".to_owned(),
            pid: PID,
            started_ms: 1_765_612_345_123,
            env: env_info(self.layout.platform, None, "/home/u", Some("/bin/zsh"), 1000),
            start_class: StartClass::Clean,
            rebooted: false,
            safe_mode: false,
            logout_ends: false,
            persistence: Persistence::Durable,
            features: Vec::new(),
            warnings: Vec::new(),
            paths: Map::new(),
        };
        Server::start(
            lock,
            Config {
                socket: self.layout.socket.clone(),
                queue_cap,
                info,
            },
        )
        .expect("serve")
    }

    fn client(&self) -> Client {
        let sock = UnixStream::connect(&self.layout.socket).expect("connect");
        sock.set_read_timeout(Some(Duration::from_secs(20))).expect("timeout");
        Client { sock }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct Client {
    sock: UnixStream,
}

impl Client {
    fn send(&mut self, msg: &Value) {
        let bytes = serde_json::to_vec(msg).expect("json");
        write_frame(&mut self.sock, 0, Kind::Msg, &bytes).expect("send");
    }

    /// The next message, `None` once the daemon closed the connection (EOF, reset, or cut inside a frame).
    fn recv(&mut self) -> Option<DaemonMsg> {
        match read_frame(&mut self.sock, Origin::Daemon) {
            Ok(Some(frame)) => Some(decode_daemon_msg(frame.payload()).expect("daemon message")),
            Ok(None) | Err(ReadError::Frame(FrameError::Truncated { .. })) => None,
            Err(ReadError::Io(err)) if err.kind() == std::io::ErrorKind::ConnectionReset => None,
            Err(err) => panic!("read: {err}"),
        }
    }

    fn hello(&mut self, proto: u32, client: &str) -> DaemonMsg {
        self.send(&json!({"hello":{"proto":proto,"client":client,"build":"t"}}));
        self.recv().expect("handshake reply")
    }

    fn welcomed(home: &Home, client: &str) -> Client {
        let mut c = home.client();
        assert!(matches!(c.hello(PROTO, client), DaemonMsg::Welcome(_)));
        c
    }

    /// The next response, skipping events.
    fn response(&mut self) -> Response {
        loop {
            match self.recv() {
                Some(DaemonMsg::Response(r)) => return r,
                Some(DaemonMsg::Event(_)) => {}
                other => panic!("expected a response, got {other:?}"),
            }
        }
    }

    fn call(&mut self, id: u64, m: &str, p: Value) -> Response {
        self.send(&json!({"id":id,"m":m,"p":p}));
        let r = self.response();
        assert_eq!(r.id, id);
        r
    }

    fn subscribe(&mut self, id: u64) -> u64 {
        match self.call(id, "events.subscribe", json!({})).reply {
            Reply::Ok(v) => v["seq"].as_u64().expect("snapshot seq"),
            other => panic!("subscribe failed: {other:?}"),
        }
    }

    fn event_seq(&mut self) -> Option<u64> {
        match self.recv()? {
            DaemonMsg::Event(e) => Some(e.seq),
            other => panic!("expected an event, got {other:?}"),
        }
    }

    /// Reads until EOF; returns the number of events read first.
    fn events_until_eof(&mut self) -> usize {
        let mut n = 0;
        while self.event_seq().is_some() {
            n += 1;
        }
        n
    }
}

fn ok(r: &Response) -> &Value {
    match &r.reply {
        Reply::Ok(v) => v,
        other => panic!("expected ok, got {other:?}"),
    }
}

fn err_code(r: &Response) -> ErrorCode {
    match &r.reply {
        Reply::Err(e) => e.code,
        other => panic!("expected err, got {other:?}"),
    }
}

fn upsert(fill: usize) -> EventBody {
    EventBody::Upsert {
        kind: RecordKind::Terminal,
        value: Value::String("x".repeat(fill)),
    }
}

#[test]
fn welcome_fields() {
    let home = Home::new();
    let _server = home.serve(CLIENT_QUEUE_CAP);
    let mut c = home.client();
    let DaemonMsg::Welcome(w) = c.hello(PROTO, "app") else {
        panic!("expected welcome");
    };
    assert_eq!((w.proto, w.pid, w.started_ms), (PROTO, PID, 1_765_612_345_123));
    assert_eq!((w.ghostty.as_str(), w.safe_mode, w.live_terminals), ("1.1.0", false, 0));
    assert_eq!(
        (w.persistence, w.env.id.as_str(), w.env.uid),
        (Persistence::Durable, "native", Some(1000))
    );
    assert!(w.features.is_empty() && w.warnings.is_empty());
}

#[test]
fn management_envelope_after_refused() {
    let home = Home::new();
    let server = home.serve(CLIENT_QUEUE_CAP);
    let mut c = home.client();
    let DaemonMsg::Refused(r) = c.hello(PROTO + 1, "cli") else {
        panic!("expected refused");
    };
    assert_eq!((r.code, r.have), (RefusedCode::ProtoMismatch, PROTO));

    assert_eq!(ok(&c.call(1, "core.status", json!({})))["running"], true);
    let status = c.call(2, "status", json!({}));
    let Reply::Err(e) = &status.reply else {
        panic!("status must fail across a mismatch");
    };
    assert_eq!(
        (e.code, e.hint.as_deref()),
        (ErrorCode::ProtoMismatch, Some(PROTO_MISMATCH_HINT))
    );
    assert_eq!(
        err_code(&c.call(3, "events.subscribe", json!({}))),
        ErrorCode::ProtoMismatch
    );

    assert_eq!(
        ok(&c.call(4, "core.stop", json!({}))),
        &json!({"stopped":true,"terminals":0})
    );
    assert_eq!(
        server.wait_stop(),
        StopKind::Stop {
            resume: false,
            for_good: false,
            removed: false
        }
    );
    server.shutdown();
    assert!(c.recv().is_none(), "drained client gets EOF");
    assert!(
        home.layout.socket.exists(),
        "the socket file stays for the next lock holder"
    );
}

#[test]
fn ids_correlate() {
    let home = Home::new();
    let _server = home.serve(CLIENT_QUEUE_CAP);
    let mut c = Client::welcomed(&home, "cli");
    for id in 100..120 {
        c.send(&json!({"id":id,"m":"core.status","p":{}}));
    }
    c.send(&json!({"id":8,"m":"nope.nope","p":{}}));
    let mut ids: Vec<u64> = (0..20)
        .map(|_| {
            let r = c.response();
            assert_eq!(ok(&r)["pid"], PID);
            r.id
        })
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, (100..120).collect::<Vec<_>>());
    let unknown = c.response();
    assert_eq!((unknown.id, err_code(&unknown)), (8, ErrorCode::BadRequest));
}

fn nested_request(depth: usize) -> String {
    format!(
        r#"{{"id":1,"m":"status","p":{{"x":{}0{}}}}}"#,
        "[".repeat(depth),
        "]".repeat(depth)
    )
}

#[test]
fn deep_json_closes_only_the_offender() {
    // serde_json accepts 128 levels, deeper than a 128 KiB client stack survives in a debug build.
    let home = Home::new();
    let _server = home.serve(CLIENT_QUEUE_CAP);
    let mut fits = Client::welcomed(&home, "cli");
    write_frame(
        &mut fits.sock,
        0,
        Kind::Msg,
        nested_request(MAX_JSON_DEPTH - 2).as_bytes(),
    )
    .expect("send");
    assert_eq!(ok(&fits.response())["core"]["pid"], PID);

    let mut deep = Client::welcomed(&home, "cli");
    write_frame(&mut deep.sock, 0, Kind::Msg, nested_request(127).as_bytes()).expect("send");
    assert!(deep.recv().is_none(), "deep message closes the connection");
    assert_eq!(ok(&fits.call(2, "core.status", json!({})))["running"], true);
}

#[test]
fn invalid_frames_close_offender() {
    let home = Home::new();
    let _server = home.serve(CLIENT_QUEUE_CAP);
    let mut bystander = Client::welcomed(&home, "app");

    // MSG (kind 0, empty) on stream 7; a DATA frame before it addresses no attachment and is dropped.
    let mut wrong_stream = Client::welcomed(&home, "cli");
    write_frame(&mut wrong_stream.sock, 5, Kind::Data, b"").expect("data");
    let mut raw = [0u8; HEADER_LEN];
    raw[..4].copy_from_slice(&7u32.to_le_bytes());
    wrong_stream.sock.write_all(&raw).expect("send");
    assert!(wrong_stream.recv().is_none(), "MSG on stream 7 closes the connection");

    // An unknown kind.
    let mut unknown = Client::welcomed(&home, "cli");
    unknown.sock.write_all(&[0, 0, 0, 0, 9, 0, 0, 0, 0]).expect("send");
    assert!(unknown.recv().is_none(), "kind 9 closes the connection");

    // One byte over the payload cap: rejected after the header alone.
    let mut oversize = Client::welcomed(&home, "cli");
    let len = u32::try_from(MAX_PAYLOAD + 1).expect("u32");
    let mut header = vec![0, 0, 0, 0, 0];
    header.extend_from_slice(&len.to_le_bytes());
    oversize.sock.write_all(&header).expect("send");
    assert!(oversize.recv().is_none(), "oversize frame closes the connection");

    // A non-JSON MSG without an id.
    let mut garbage = Client::welcomed(&home, "cli");
    write_frame(&mut garbage.sock, 0, Kind::Msg, b"not json").expect("send");
    assert!(
        garbage.recv().is_none(),
        "an undecodable message without id closes the connection"
    );

    assert_eq!(ok(&bystander.call(1, "core.status", json!({})))["running"], true);
}

#[test]
fn event_seq_monotonic_after_snapshot() {
    let home = Home::new();
    let server = home.serve(CLIENT_QUEUE_CAP);
    let mut early = Client::welcomed(&home, "app");
    let early_snapshot = early.subscribe(1);

    for _ in 0..10 {
        server.publish(&upsert(8));
    }
    let mut late = Client::welcomed(&home, "app");
    let late_snapshot = late.subscribe(1);
    assert_eq!(
        late_snapshot,
        early_snapshot + 10,
        "snapshot seq is the last published seq"
    );
    let last = (0..10).fold(0, |_, _| server.publish(&upsert(8)));

    let mut prev = early_snapshot;
    for _ in 0..20 {
        let seq = early.event_seq().expect("event");
        assert_eq!(seq, prev + 1, "strictly increasing without gaps");
        prev = seq;
    }
    let mut prev = late_snapshot;
    for _ in 0..10 {
        let seq = late.event_seq().expect("event");
        assert!(seq > prev, "{seq} after {prev}");
        prev = seq;
    }
    assert_eq!(prev, last);

    // Events published concurrently with a subscription: each is either in the snapshot or delivered after it.
    let publisher = thread::scope(|s| {
        let handle = s.spawn(|| (0..200).fold(0, |_, _| server.publish(&upsert(8))));
        let mut racer = Client::welcomed(&home, "app");
        let snapshot = racer.subscribe(1);
        let end = handle.join().expect("publisher");
        let mut prev = snapshot;
        while prev < end {
            let seq = racer.event_seq().expect("event");
            assert_eq!(seq, prev + 1, "no event lost or repeated around the snapshot");
            prev = seq;
        }
        end
    });

    // Resubscribing gives a fresh snapshot covering everything published so far.
    assert_eq!(late.subscribe(2), publisher);
}

#[test]
fn stuck_client_shut_down_at_8_mib_others_unaffected() {
    const FILL: usize = 64 << 10;
    let home = Home::new();
    let server = home.serve(CLIENT_QUEUE_CAP);

    let mut stuck = Client::welcomed(&home, "app");
    let start = stuck.subscribe(1);

    // A healthy subscriber reading on its own thread, reporting each seq so the publisher stays ≤ 16 events ahead.
    let mut healthy = Client::welcomed(&home, "app");
    assert_eq!(healthy.subscribe(1), start);
    let (seen_tx, seen_rx) = mpsc::channel();
    let reader = thread::spawn(move || {
        while let Some(seq) = healthy.event_seq() {
            if seen_tx.send(seq).is_err() {
                break;
            }
        }
        healthy
    });
    let publish = |n: u64, seen: &mut u64| {
        for _ in 0..n {
            let seq = server.publish(&upsert(FILL));
            while seq > *seen + 16 {
                let got = seen_rx.recv_timeout(Duration::from_secs(20)).expect("healthy reader");
                assert_eq!(got, *seen + 1, "healthy client misses nothing");
                *seen = got;
            }
        }
    };
    let mut seen = start;

    // 100 events of 64 KiB stay under the 8 MiB cap: the stuck client is not shut down and gets every one.
    publish(100, &mut seen);
    for i in 1..=100 {
        assert_eq!(stuck.event_seq(), Some(start + i), "below the cap nothing is dropped");
    }

    // 200 more without reading pass the cap: the daemon shuts the client down.
    publish(200, &mut seen);
    let got = stuck.events_until_eof();
    assert!(got < 200, "the stuck client was shut down, not served ({got} events)");

    while seen < start + 300 {
        let got = seen_rx.recv_timeout(Duration::from_secs(20)).expect("healthy reader");
        assert_eq!(got, seen + 1);
        seen = got;
    }

    // The daemon keeps serving, and a reconnect resubscribes with a snapshot covering all 300 changes.
    let mut back = Client::welcomed(&home, "app");
    assert_eq!(back.subscribe(1), start + 300);
    assert_eq!(ok(&back.call(2, "core.status", json!({})))["running"], true);

    drop(server);
    let healthy = reader.join().expect("reader");
    drop(healthy);
}

#[test]
fn small_queue_cap_applies_per_client() {
    let home = Home::new();
    let server = home.serve(4096);
    let mut stuck = Client::welcomed(&home, "app");
    stuck.subscribe(1);
    // Far more than the socket buffer plus the 4 KiB cap.
    for _ in 0..64 {
        server.publish(&upsert(64 << 10));
    }
    assert!(stuck.events_until_eof() < 64);
    let mut other = Client::welcomed(&home, "cli");
    assert_eq!(ok(&other.call(1, "core.status", json!({})))["running"], true);
}

/// "One app, one connection": a new `hello` of the same running app closes its older connection before the answer, whether
/// it is accepted or refused; another app's, one without an id and a CLI's stay.
#[test]
fn a_new_hello_of_an_app_closes_its_older_connection() {
    let home = Home::new();
    let _server = home.serve(CLIENT_QUEUE_CAP);
    let connect = |proto: u32, client: &str, app: Option<&str>| {
        let mut c = home.client();
        let mut hello = json!({"proto":proto,"client":client,"build":"t"});
        if let Some(app) = app {
            hello["app"] = json!(app);
        }
        c.send(&json!({ "hello": hello }));
        let answer = c.recv().expect("handshake reply");
        assert_eq!(matches!(answer, DaemonMsg::Welcome(_)), proto == PROTO);
        c
    };
    let mut stay = [
        connect(PROTO, "app", Some("another computer")),
        connect(PROTO, "app", None),
        connect(PROTO, "cli", Some("this one")),
    ];
    let mut first = connect(PROTO, "app", Some("this one"));
    let mut second = connect(PROTO, "app", Some("this one"));
    assert!(first.recv().is_none(), "closed");
    let mut refused = connect(PROTO + 1, "app", Some("this one"));
    assert!(second.recv().is_none(), "closed by a hello of another protocol");
    let mut third = connect(PROTO, "app", Some("this one"));
    assert!(refused.recv().is_none(), "a refused one still takes core.stop");
    for c in stay.iter_mut().chain([&mut third]) {
        assert_eq!(ok(&c.call(1, "core.status", json!({})))["running"], true);
    }
}

/// `core.linger` where no logout ends anything: nothing is turned on or moved, and the answer says that all is well.
#[test]
fn linger_is_left_alone_where_nothing_ends_at_logout() {
    let home = Home::new();
    let _server = home.serve(CLIENT_QUEUE_CAP);
    let mut c = Client::welcomed(&home, "app");
    assert_eq!(ok(&c.call(1, "core.linger", json!({}))), &json!({"state": "kept"}));
}

#[test]
fn restart_request_stops_the_server() {
    let home = Home::new();
    let server = home.serve(CLIENT_QUEUE_CAP);
    let mut c = Client::welcomed(&home, "app");
    assert_eq!(
        ok(&c.call(1, "core.restart", json!({"if_idle":true}))),
        &json!({"restarted":true,"terminals":0})
    );
    assert_eq!(server.wait_stop(), StopKind::Restart);
    drop(server);
    assert!(c.recv().is_none());
    // The lock is released with the server: a new daemon can take over the same home.
    let again = home.serve(CLIENT_QUEUE_CAP);
    let mut c = Client::welcomed(&home, "cli");
    assert_eq!(ok(&c.call(1, "core.status", json!({})))["pid"], PID);
    drop(again);
}

fn next_event(c: &mut Client) -> EventBody {
    match c.recv() {
        Some(DaemonMsg::Event(event)) => event.body,
        other => panic!("an event, got {other:?}"),
    }
}

/// AC-SSH-76: two apps on one core are both told what there is to tell; what asks for a window reaches the one the user
/// looked at last, although the other connected later.
#[test]
fn every_app_is_told_and_one_is_asked_for_its_window() {
    let home = Home::new();
    let server = home.serve(CLIENT_QUEUE_CAP);
    let [mut desk, mut laptop] = ["desk", "laptop"].map(|_| Client::welcomed(&home, "app"));
    desk.subscribe(1);
    laptop.subscribe(1);
    let mut cli = Client::welcomed(&home, "cli");
    assert_eq!(ok(&cli.call(1, "notify", json!({"body": "hi"})))["shown"], true);
    for app in [&mut desk, &mut laptop] {
        assert!(matches!(next_event(app), EventBody::Notify(told) if told.body == "hi"));
    }
    let look = |app: &mut Client, focused: bool| {
        ok(&app.call(2, "app.view", json!({"visible": true, "focused": focused})));
    };
    look(&mut desk, true);
    look(&mut laptop, false);
    assert_eq!(ok(&cli.call(2, "app.activate", json!({})))["shown"], true);
    assert!(matches!(next_event(&mut desk), EventBody::AppActivate(_)));
    look(&mut laptop, true);
    look(&mut desk, false);
    assert_eq!(ok(&cli.call(3, "app.activate", json!({})))["shown"], true);
    assert!(matches!(next_event(&mut laptop), EventBody::AppActivate(_)));
    drop(server);
}

/// AC-SSH-77: a stop for good tells the other apps before the core goes, and not the one that asked; any other stop, a
/// restart too, tells nobody, so that they connect again.
#[test]
fn the_other_apps_are_told_of_a_stop_for_good() {
    for (m, params, told) in [
        ("core.stop", json!({"resume": true, "for_good": true}), Some(false)),
        ("core.stop", json!({"removed": true}), Some(true)),
        ("core.stop", json!({"resume": true}), None),
        ("core.restart", json!({}), None),
    ] {
        let home = Home::new();
        let server = home.serve(CLIENT_QUEUE_CAP);
        let [mut asks, mut other] = ["asks", "other"].map(|_| Client::welcomed(&home, "app"));
        asks.subscribe(1);
        other.subscribe(1);
        ok(&asks.call(2, m, params.clone()));
        server.wait_stop();
        server.shutdown();
        assert!(asks.recv().is_none(), "{m} {params}: nothing but its answer");
        if let Some(removed) = told {
            assert_eq!(next_event(&mut other), EventBody::CoreStopped { removed });
        }
        assert!(other.recv().is_none(), "{m} {params}");
    }
}
