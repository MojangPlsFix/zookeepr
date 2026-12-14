//! Unit tests of stream-0 dispatch: handshake, management envelope across a refusal, the handler table,
//! admission while draining and error shapes (AC-PROTO-06, AC-PROTO-11, AC-CORE-11 role admission).

use serde_json::{Map, Value, json};
use zookeepr_proto::error::{ErrorBody, ErrorCode, PROTO_MISMATCH_HINT};
use zookeepr_proto::handshake::{ConnState, Handshake, Persistence, RefusedCode, Role};
use zookeepr_proto::layout::Platform;
use zookeepr_proto::mgmt::StartClass;
use zookeepr_proto::msg::{Reply, Response, decode_client_msg};

use super::*;
use crate::core::info::{DaemonInfo, Live, env_info};

const PROTO: u32 = 9;

fn info() -> DaemonInfo {
    DaemonInfo {
        proto: PROTO,
        build: "0.1.0".to_owned(),
        pid: 77,
        started_ms: 5,
        env: env_info(Platform::Linux, None, "/home/u", Some("/bin/sh"), 1000),
        start_class: StartClass::Clean,
        safe_mode: false,
        persistence: Persistence::Durable,
        features: Vec::new(),
        warnings: Vec::new(),
        paths: Map::new(),
    }
}

struct Harness {
    info: DaemonInfo,
    conn: Conn,
    live: Live,
    draining: bool,
    test_clock: bool,
}

impl Harness {
    fn new() -> Self {
        Self {
            info: info(),
            conn: Conn::default(),
            live: Live::default(),
            draining: false,
            test_clock: false,
        }
    }

    fn feed(&mut self, msg: Value) -> Action {
        let bytes = serde_json::to_vec(&msg).expect("json");
        let ctx = Ctx {
            info: &self.info,
            live: self.live,
            draining: self.draining,
            test_clock: self.test_clock,
        };
        on_msg(&mut self.conn, decode_client_msg(&bytes), &ctx)
    }

    fn hello(&mut self, proto: u32, client: &str) -> Action {
        self.feed(json!({"hello":{"proto":proto,"client":client,"build":"t",
            "caller":{"terminal":"t_9f2c1a00","cwd":"/w"}}}))
    }

    fn request(&mut self, id: u64, m: &str, p: Value) -> Action {
        self.feed(json!({"id":id,"m":m,"p":p}))
    }
}

fn ok(action: &Action, want_id: u64) -> Value {
    match action {
        Action::Send(Outbound::Response(Response {
            id,
            reply: Reply::Ok(v),
        })) if *id == want_id => v.clone(),
        other => panic!("expected ok on {want_id}, got {other:?}"),
    }
}

fn err(action: &Action, want_id: u64) -> ErrorBody {
    match action {
        Action::Send(Outbound::Response(Response {
            id,
            reply: Reply::Err(e),
        })) if *id == want_id => e.clone(),
        other => panic!("expected err on {want_id}, got {other:?}"),
    }
}

fn stop(action: &Action, want_id: u64) -> (Value, StopKind) {
    match action {
        Action::Stop {
            reply: Response {
                id,
                reply: Reply::Ok(v),
            },
            kind,
        } if *id == want_id => (v.clone(), *kind),
        other => panic!("expected stop on {want_id}, got {other:?}"),
    }
}

fn nested(depth: usize) -> String {
    format!("{}{}", "[".repeat(depth), "]".repeat(depth))
}

#[test]
fn depth_guard_counts_brackets_outside_strings() {
    assert!(within_depth(b"", 0));
    assert!(within_depth(b"1", 0));
    assert!(!within_depth(b"{}", 0));
    assert!(within_depth(nested(3).as_bytes(), 3));
    assert!(!within_depth(nested(4).as_bytes(), 3));
    // Siblings do not add up: closing brackets lower the depth.
    assert!(within_depth(b"[[],[],{\"a\":1}]", 2));
    assert!(!within_depth(b"[[],{\"a\":[]}]", 2));
    assert!(!within_depth(b"[[],[[]]]", 2));
    // Brackets inside strings, escaped quotes and escaped backslashes are not structure.
    assert!(within_depth(br#"["[[[[{{{{"]"#, 1));
    assert!(within_depth(br#"["\"[[[[", "\\"]"#, 1));
    assert!(!within_depth(br#"["\\", [[]]]"#, 2));
    assert!(within_depth(br#"{"a\\":"b"}"#, 1));
    // Stray closers never go below zero.
    assert!(!within_depth(b"]][[", 1));
}

#[test]
fn decode_refuses_deep_messages_before_parsing() {
    let ok_msg = format!(r#"{{"id":1,"m":"status","p":{{"x":{}}}}}"#, nested(MAX_JSON_DEPTH - 2));
    assert!(decode(ok_msg.as_bytes()).is_ok());
    let deep = format!(r#"{{"id":1,"m":"status","p":{{"x":{}}}}}"#, nested(MAX_JSON_DEPTH - 1));
    let refused = decode(deep.as_bytes()).expect_err("too deep");
    assert_eq!((refused.id, refused.error.code), (None, ErrorCode::BadRequest));
    assert!(decode(b"[]").is_err());
}

#[test]
fn table_routes_exactly_the_skeleton_methods() {
    assert_eq!(Method::route("core.status"), Some(Method::CoreStatus));
    assert_eq!(Method::route("core.stop"), Some(Method::CoreStop));
    assert_eq!(Method::route("core.restart"), Some(Method::CoreRestart));
    assert_eq!(Method::route("status"), Some(Method::Status));
    assert_eq!(Method::route("events.subscribe"), Some(Method::EventsSubscribe));
    assert_eq!(Method::route("nope.nope"), None);
    assert_eq!(Method::route(""), None);
    assert_eq!(Method::route("test.clock"), Some(Method::TestClock));
    assert_eq!(METHODS.len(), 6);
}

#[test]
fn matching_hello_is_welcomed_with_the_role() {
    let mut h = Harness::new();
    h.live.live_terminals = 3;
    let action = h.hello(PROTO, "app");
    let Action::Send(Outbound::Handshake(Handshake::Welcome(w))) = action else {
        panic!("expected welcome, got {action:?}");
    };
    assert_eq!((w.proto, w.pid, w.live_terminals), (PROTO, 77, 3));
    assert_eq!(h.conn.role(), Some(Role::App));
    assert_eq!(h.conn.state(), ConnState::Accepted(Role::App));
}

#[test]
fn second_hello_closes_the_connection() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    assert!(matches!(h.hello(PROTO, "cli"), Action::Close(_)));
}

#[test]
fn mismatched_proto_is_refused_but_management_still_answers() {
    let mut h = Harness::new();
    h.live.live_terminals = 2;
    let action = h.hello(PROTO + 1, "cli");
    let Action::Send(Outbound::Handshake(Handshake::Refused(r))) = action else {
        panic!("expected refused, got {action:?}");
    };
    assert_eq!(
        (r.code, r.have, r.live_terminals),
        (RefusedCode::ProtoMismatch, PROTO, 2)
    );
    assert_eq!(h.conn.role(), None);

    assert_eq!(ok(&h.request(1, "core.status", json!({})), 1)["running"], true);
    for (id, m) in [(2, "status"), (3, "events.subscribe"), (4, "nope.nope")] {
        let e = err(&h.request(id, m, json!({})), id);
        assert_eq!(e.code, ErrorCode::ProtoMismatch);
        assert_eq!(e.hint.as_deref(), Some(PROTO_MISMATCH_HINT));
    }
    assert_eq!(stop(&h.request(5, "core.stop", json!({})), 5).1, StopKind::Stop);
    assert_eq!(
        stop(&h.request(6, "core.restart", json!({"if_idle":false})), 6).1,
        StopKind::Restart
    );
}

#[test]
fn second_keeper_is_refused_already() {
    let mut h = Harness::new();
    h.live.keeper_connected = true;
    let action = h.hello(PROTO, "keepalive");
    assert!(matches!(
        &action,
        Action::Send(Outbound::Handshake(Handshake::Refused(r))) if r.code == RefusedCode::Already
    ));
    assert_eq!(err(&h.request(1, "status", json!({})), 1).code, ErrorCode::BadRequest);
    assert_eq!(ok(&h.request(2, "core.status", json!({})), 2)["pid"], 77);

    let mut first = Harness::new();
    assert!(matches!(
        first.hello(PROTO, "keepalive"),
        Action::Send(Outbound::Handshake(Handshake::Welcome(_)))
    ));
    assert_eq!(first.conn.role(), Some(Role::Keepalive));
}

#[test]
fn reporter_requests_are_answered_like_any_other() {
    let mut h = Harness::new();
    h.hello(PROTO, "reporter");
    assert_eq!(ok(&h.request(1, "core.status", json!({})), 1)["running"], true);
}

#[test]
fn request_before_hello_is_a_bad_request_on_its_id() {
    let mut h = Harness::new();
    let e = err(&h.request(4, "core.status", json!({})), 4);
    assert_eq!(e.code, ErrorCode::BadRequest);
}

#[test]
fn unknown_method_is_a_bad_request_naming_it() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    let e = err(&h.request(8, "nope.nope", json!({})), 8);
    assert_eq!(e.code, ErrorCode::BadRequest);
    assert!(e.message.contains("nope.nope"), "{}", e.message);
}

#[test]
fn bad_messages_answer_on_their_id_or_close() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    assert_eq!(err(&h.feed(json!({"id":3,"p":{}})), 3).code, ErrorCode::BadRequest);
    assert!(matches!(h.feed(json!({"m":"core.status"})), Action::Close(_)));
    assert!(matches!(h.feed(json!([1, 2])), Action::Close(_)));
}

#[test]
fn draining_daemon_answers_busy() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    h.draining = true;
    for (id, m) in [(1, "core.status"), (2, "nope.nope"), (3, "core.stop")] {
        assert_eq!(err(&h.request(id, m, json!({})), id).code, ErrorCode::Busy);
    }
}

#[test]
fn core_status_reports_live_state() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    h.live = Live {
        live_terminals: 4,
        pending: 0,
        app_attached: true,
        keeper_connected: false,
    };
    let v = ok(&h.request(1, "core.status", json!({"extra":1})), 1);
    assert_eq!(
        (v["live_terminals"].clone(), v["app_attached"].clone()),
        (json!(4), json!(true))
    );
    assert_eq!(v["proto"], PROTO);
    assert_eq!(
        err(&h.request(2, "core.status", json!("x")), 2).code,
        ErrorCode::BadRequest
    );
}

#[test]
fn status_wraps_core_status_and_the_handshake_caller() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    let v = ok(&h.request(1, "status", json!({"unknown":true})), 1);
    assert_eq!(v["core"]["pid"], 77);
    assert_eq!(v["caller"], json!({"terminal":"t_9f2c1a00"}));
    assert_eq!(v["ops"], json!([]));
    assert!(v.get("app").is_none());

    let mut anonymous = Harness::new();
    anonymous.feed(json!({"hello":{"proto":PROTO,"client":"cli","build":"t"}}));
    assert_eq!(ok(&anonymous.request(1, "status", json!({})), 1)["caller"], json!({}));
}

#[test]
fn subscribe_is_handed_to_the_registry() {
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    assert_eq!(
        h.request(11, "events.subscribe", json!({})),
        Action::Subscribe { id: 11 }
    );
}

#[test]
fn snapshot_carries_seq_and_empty_collections() {
    let r = snapshot(11, 41, &info());
    assert_eq!(r.id, 11);
    let Reply::Ok(v) = r.reply else {
        panic!("expected ok");
    };
    assert_eq!(v["seq"], 41);
    for key in ["projects", "worktrees", "terminals", "agents", "usage"] {
        assert_eq!(v[key], json!([]), "{key}");
    }
    assert_eq!(v["core"]["safe_mode"], false);
    assert_eq!(v["core"]["persistence"], "durable");
}

#[test]
fn core_stop_reports_stopped_terminals() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    h.live.live_terminals = 2;
    let (v, kind) = stop(&h.request(1, "core.stop", json!({})), 1);
    assert_eq!((v, kind), (json!({"stopped":true,"terminals":2}), StopKind::Stop));
    assert_eq!(err(&h.request(2, "core.stop", json!(5)), 2).code, ErrorCode::BadRequest);
}

#[test]
fn restart_if_idle_refuses_while_busy() {
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    for live in [(1, 0), (0, 1)] {
        h.live.live_terminals = live.0;
        h.live.pending = live.1;
        let e = err(&h.request(1, "core.restart", json!({"if_idle":true})), 1);
        assert_eq!(e.code, ErrorCode::Busy);
        let busy = e.busy.expect("busy details");
        assert_eq!((busy.live_terminals, busy.pending), live);
    }
    h.live.live_terminals = 3;
    h.live.pending = 0;
    let (v, kind) = stop(&h.request(2, "core.restart", json!({"if_idle":false})), 2);
    assert_eq!((v, kind), (json!({"restarted":true,"terminals":3}), StopKind::Restart));
    h.live.live_terminals = 0;
    let (v, _) = stop(&h.request(3, "core.restart", json!({"if_idle":true})), 3);
    assert_eq!(v, json!({"restarted":true,"terminals":0}));
    assert_eq!(
        err(&h.request(4, "core.restart", json!({"if_idle":"y"})), 4).code,
        ErrorCode::BadRequest
    );
}

#[test]
fn test_clock_only_with_the_virtual_clock() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    let e = err(&h.request(1, "test.clock", json!({"advance_ms":60000})), 1);
    assert_eq!(e.code, ErrorCode::BadRequest);
    assert!(e.message.contains("unknown method test.clock"), "{}", e.message);
    h.test_clock = true;
    assert_eq!(
        h.request(2, "test.clock", json!({"advance_ms":60000})),
        Action::AdvanceClock { id: 2, ms: 60_000 }
    );
    assert_eq!(
        err(&h.request(3, "test.clock", json!({})), 3).code,
        ErrorCode::BadRequest
    );
    // Other methods are unaffected by the hook.
    assert_eq!(ok(&h.request(4, "core.status", json!({})), 4)["pid"], 77);
    let r = clock_reply(5, 60_000);
    assert_eq!(
        serde_json::to_value(&r).expect("json"),
        json!({"id":5,"ok":{"now_ms":60000}})
    );
}

#[test]
fn outbound_serializes_as_the_wire_shapes() {
    let welcome = Outbound::Handshake(Handshake::Refused(
        info().refused(RefusedCode::ProtoMismatch, Live::default()),
    ));
    let v = serde_json::to_value(&welcome).expect("json");
    assert_eq!(v["refused"]["code"], "proto_mismatch");
    let resp = Outbound::Response(Response {
        id: 7,
        reply: Reply::Ok(json!([])),
    });
    assert_eq!(serde_json::to_value(&resp).expect("json"), json!({"id":7,"ok":[]}));
}
