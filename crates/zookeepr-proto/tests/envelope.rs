//! Stream-0 messages (AC-PROTO-06, AC-PROTO-10 to AC-PROTO-13, the unit side of AC-PROTO-37): request/response
//! shapes, exact-match handshake, management envelope admission, frozen fixtures and additive tolerance.

use std::collections::BTreeSet;
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use zookeepr_proto::error::{Busy, ErrorBody, ErrorCode, PROTO_MISMATCH_HINT};
use zookeepr_proto::frame::{CloseReason, PaintBegin, PaintEnd};
use zookeepr_proto::handshake::{
    Caller, ConnState, EnvInfo, EnvKind, Handshake, Hello, HelloDecision, PROTO, Persistence, Refused, RefusedCode,
    Role, Welcome, decide_hello,
};
use zookeepr_proto::ids::{IdError, OpId, ProjectId, TerminalId, WorktreeId};
use zookeepr_proto::mgmt::{
    CORE_RESTART, CORE_STATUS, CORE_STOP, CoreRestartParams, CoreRestartResult, CoreStatus, CoreStatusParams,
    CoreStopParams, CoreStopResult, MANAGEMENT_METHODS, StartClass, is_management,
};
use zookeepr_proto::msg::{
    Activate, AppStatus, BadMessage, ClientMsg, CoreEvent, DaemonMsg, Event, EventBody, FocusRequested, InputRejected,
    Notify, OP_RESULT, OpDone, OpOutcome, OpPoll, OpResult, OpResultParams, OpSummary, RecordKind, RejectReason, Reply,
    Request, Response, STATUS, StatusCaller, StatusResult, decode_client_msg, decode_daemon_msg,
};

fn to_json<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("serialize")
}

fn hello(proto: u32, client: Role) -> Hello {
    Hello {
        proto,
        client,
        build: "0.4.0+1a2b3c4d".into(),
        features: vec![],
        caller: None,
    }
}

fn tid(s: &str) -> TerminalId {
    s.parse().expect("terminal id")
}

#[test]
fn request_response_shapes() {
    let Ok(ClientMsg::Request(req)) = decode_client_msg(br#"{"id":7,"m":"terminal.list","p":{}}"#) else {
        panic!("request")
    };
    assert_eq!(
        req,
        Request {
            id: 7,
            m: "terminal.list".into(),
            p: json!({})
        }
    );
    let ok = Response {
        id: 7,
        reply: Reply::Ok(json!([])),
    };
    assert_eq!(serde_json::to_string(&ok).expect("json"), r#"{"id":7,"ok":[]}"#);

    let Ok(ClientMsg::Request(unknown)) = decode_client_msg(br#"{"id":8,"m":"nope.nope","p":{}}"#) else {
        panic!("request")
    };
    let err = Response {
        id: unknown.id,
        reply: Reply::Err(ErrorBody::bad_request("unknown method nope.nope")),
    };
    assert_eq!(
        to_json(&err),
        json!({"id":8,"err":{"code":"bad_request","message":"unknown method nope.nope"}})
    );
    let op = Response {
        id: 9,
        reply: Reply::Op("op_3f1a".parse().expect("op id")),
    };
    assert_eq!(to_json(&op), json!({"id":9,"op":"op_3f1a"}));

    // Twenty interleaved requests: each response carries its own request id through encode and decode.
    for id in 0..20u64 {
        let reply = if id % 2 == 0 {
            Reply::Ok(json!({ "n": id }))
        } else {
            Reply::Err(ErrorBody::new(ErrorCode::Busy, "draining"))
        };
        let bytes = serde_json::to_vec(&Response {
            id,
            reply: reply.clone(),
        })
        .expect("json");
        assert_eq!(
            decode_daemon_msg(&bytes),
            Ok(DaemonMsg::Response(Response { id, reply }))
        );
    }

    // Params default to `{}` and are read as typed structs; a mismatch is a bad_request.
    let Ok(ClientMsg::Request(bare)) = decode_client_msg(br#"{"id":1,"m":"core.restart"}"#) else {
        panic!("request")
    };
    assert_eq!(bare.p, json!({}));
    assert_eq!(
        bare.params::<CoreRestartParams>(),
        Ok(CoreRestartParams { if_idle: false })
    );
    let wrong = Request {
        id: 2,
        m: "op.result".into(),
        p: json!({"op": 5}),
    };
    let err = wrong.params::<OpResultParams>().expect_err("bad params");
    assert_eq!(err.code, ErrorCode::BadRequest);
    assert!(err.message.starts_with("op.result: "), "{}", err.message);

    // The canonical error-code list, in PLAN order; `already` is a handshake code, not an error code.
    let codes: Vec<Value> = ErrorCode::ALL.iter().map(to_json).collect();
    let expected = [
        "bad_request",
        "project_not_found",
        "worktree_not_found",
        "group_not_found",
        "terminal_not_found",
        "not_in_worktree",
        "ambiguous",
        "conflict",
        "busy",
        "target_blocked",
        "not_running",
        "not_an_agent",
        "not_a_repo",
        "path_not_found",
        "path_exists",
        "invalid_name",
        "invalid_branch",
        "dirty_worktree",
        "locked_worktree",
        "is_main_worktree",
        "caller_inside",
        "git_missing",
        "git_too_old",
        "git_failed",
        "harness_not_found",
        "prompt_too_long",
        "prompt_unencodable",
        "spawn_failed",
        "input_overflow",
        "usage_disabled",
        "timeout",
        "proto_mismatch",
        "breakaway_denied",
        "internal",
        "unavailable",
        "sandbox_denied",
    ];
    assert_eq!(codes, expected.map(Value::from));
    for (code, name) in ErrorCode::ALL.iter().zip(expected) {
        assert_eq!(
            serde_json::from_value::<ErrorCode>(json!(name)).ok().as_ref(),
            Some(code)
        );
    }
    assert!(serde_json::from_value::<ErrorCode>(json!("already")).is_err());
    assert_eq!(to_json(&RefusedCode::Already), json!("already"));
    assert_eq!(to_json(&RefusedCode::ProtoMismatch), json!("proto_mismatch"));

    let hinted = ErrorBody::new(ErrorCode::Timeout, "deadline").with_hint("op op_1: zookeepr status shows the result");
    assert_eq!(
        to_json(&hinted),
        json!({"code":"timeout","message":"deadline","hint":"op op_1: zookeepr status shows the result"})
    );
    assert_eq!(hinted.to_string(), "Timeout: deadline");
}

#[test]
fn malformed_messages_are_bad_requests() {
    let bad = |bytes: &[u8]| decode_client_msg(bytes).expect_err("malformed");
    for bytes in [&b"not json"[..], b"[1,2]", b"7", b"\"hello\"", b"{\"hello\":"] {
        let BadMessage { id, error } = bad(bytes);
        assert_eq!(
            (id, error.code),
            (None, ErrorCode::BadRequest),
            "{:?}",
            String::from_utf8_lossy(bytes)
        );
    }
    assert_eq!(bad(br#"{"id":9,"m":5}"#).id, Some(9));
    assert_eq!(bad(br#"{"id":9}"#).id, Some(9));
    assert_eq!(bad(br#"{"id":"9","m":"x"}"#).id, None);
    assert_eq!(bad(br#"{"m":"x"}"#).id, None);
    assert_eq!(
        bad(br#"{"id":3,"hello":{"proto":1}}"#).id,
        None,
        "a bad hello has no request id"
    );
    assert_eq!(
        decode_daemon_msg(br#"{"id":4,"nope":1}"#).expect_err("no reply").id,
        Some(4)
    );
    assert_eq!(
        decode_daemon_msg(br#"{"ev":"op.done","seq":1}"#).expect_err("no op").id,
        None
    );
    assert_eq!(
        decode_daemon_msg(br#"{"welcome":{"proto":1}}"#)
            .expect_err("partial")
            .error
            .code,
        ErrorCode::BadRequest
    );
    assert_eq!(decode_daemon_msg(br#"{"refused":{}}"#).expect_err("partial").id, None);
    assert_eq!(decode_daemon_msg(b"[]").expect_err("array").id, None);
}

#[test]
fn negotiate_exact_match_only() {
    // A daemon speaking proto 4.
    assert_eq!(
        decide_hello(4, &hello(4, Role::App), false),
        HelloDecision::Welcome(Role::App)
    );
    for offered in [0, 1, 2, 3, 5, 6, 40, u32::MAX] {
        assert_eq!(
            decide_hello(4, &hello(offered, Role::App), false),
            HelloDecision::Refuse(RefusedCode::ProtoMismatch),
            "proto {offered}"
        );
    }
    for role in [Role::App, Role::Cli, Role::Keepalive, Role::Reporter] {
        assert_eq!(
            decide_hello(PROTO, &hello(PROTO, role), false),
            HelloDecision::Welcome(role)
        );
    }
    // Roles parse from the wire; an unknown one (another proto's) is refused, never rejected as unparseable.
    let roles = [
        ("app", Role::App),
        ("cli", Role::Cli),
        ("keepalive", Role::Keepalive),
        ("reporter", Role::Reporter),
    ];
    for (name, role) in roles {
        assert_eq!(serde_json::from_value::<Role>(json!(name)).ok(), Some(role));
        assert_eq!(to_json(&role), json!(name));
    }
    let Ok(ClientMsg::Hello(future)) =
        decode_client_msg(br#"{"hello":{"proto":1,"client":"toaster","build":"9.0.0+ffffffff","crumbs":3}}"#)
    else {
        panic!("hello")
    };
    assert_eq!(future.client, Role::Unknown);
    assert_eq!(
        decide_hello(PROTO, &future, false),
        HelloDecision::Refuse(RefusedCode::ProtoMismatch)
    );

    // At most one keeper; a mismatched keeper is a mismatch first.
    assert_eq!(
        decide_hello(4, &hello(4, Role::Keepalive), true),
        HelloDecision::Refuse(RefusedCode::Already)
    );
    assert_eq!(
        decide_hello(4, &hello(4, Role::App), true),
        HelloDecision::Welcome(Role::App)
    );
    assert_eq!(
        decide_hello(4, &hello(5, Role::Keepalive), true),
        HelloDecision::Refuse(RefusedCode::ProtoMismatch)
    );

    let refused = Handshake::Refused(Refused {
        code: RefusedCode::ProtoMismatch,
        have: 4,
        build: "0.4.0+1a2b3c4d".into(),
        live_terminals: 5,
    });
    assert_eq!(
        to_json(&refused),
        json!({"refused":{"code":"proto_mismatch","have":4,"build":"0.4.0+1a2b3c4d","live_terminals":5}})
    );
    assert_eq!(
        to_json(&Handshake::Hello(hello(4, Role::Cli))),
        json!({"hello":{"proto":4,"client":"cli","build":"0.4.0+1a2b3c4d","features":[]}})
    );
}

#[test]
fn management_envelope_after_refused() {
    assert_eq!(MANAGEMENT_METHODS, ["core.status", "core.stop", "core.restart"]);
    assert_eq!([CORE_STATUS, CORE_STOP, CORE_RESTART], MANAGEMENT_METHODS);
    for method in MANAGEMENT_METHODS {
        assert!(is_management(method));
    }
    for method in [
        STATUS,
        OP_RESULT,
        "terminal.list",
        "core.settings",
        "core.resume_all",
        "core",
        "",
    ] {
        assert!(!is_management(method), "{method}");
    }

    // Before hello nothing is admitted.
    let fresh = ConnState::default();
    assert_eq!(fresh, ConnState::AwaitingHello);
    assert_eq!(fresh.admit(CORE_STATUS).map_err(|e| e.code), Err(ErrorCode::BadRequest));
    assert_eq!(fresh.role(), None);

    // Accepted: everything is admitted; a second hello is a bad_request.
    let mut ok = ConnState::default();
    assert_eq!(
        ok.on_hello(4, &hello(4, Role::App), false),
        Ok(HelloDecision::Welcome(Role::App))
    );
    assert_eq!(ok, ConnState::Accepted(Role::App));
    assert_eq!(ok.role(), Some(Role::App));
    assert_eq!(ok.admit("terminal.list"), Ok(()));
    assert_eq!(ok.admit(STATUS), Ok(()));
    assert_eq!(
        ok.on_hello(4, &hello(4, Role::App), false).map_err(|e| e.code),
        Err(ErrorCode::BadRequest)
    );
    assert_eq!(ok, ConnState::Accepted(Role::App));

    // Refused for a mismatch: only the management envelope; everything else is proto_mismatch with the hint.
    let mut mismatched = ConnState::default();
    assert_eq!(
        mismatched.on_hello(4, &hello(5, Role::Cli), false),
        Ok(HelloDecision::Refuse(RefusedCode::ProtoMismatch))
    );
    assert_eq!(mismatched.role(), None);
    for method in MANAGEMENT_METHODS {
        assert_eq!(mismatched.admit(method), Ok(()));
    }
    for method in [STATUS, "terminal.list", OP_RESULT] {
        let err = mismatched.admit(method).expect_err("refused");
        assert_eq!(err.code, ErrorCode::ProtoMismatch);
        assert_eq!(err.hint.as_deref(), Some(PROTO_MISMATCH_HINT));
        assert!(err.hint.as_deref().is_some_and(|h| h.contains("zookeepr core restart")));
        assert!(err.message.contains(method));
    }
    assert_eq!(
        mismatched.on_hello(4, &hello(4, Role::Cli), false).map_err(|e| e.code),
        Err(ErrorCode::BadRequest)
    );

    // A second keeper is refused `already`; it may still use the management envelope.
    let mut keeper = ConnState::default();
    assert_eq!(
        keeper.on_hello(4, &hello(4, Role::Keepalive), true),
        Ok(HelloDecision::Refuse(RefusedCode::Already))
    );
    assert_eq!(keeper, ConnState::Refused(RefusedCode::Already));
    assert_eq!(keeper.admit(CORE_STATUS), Ok(()));
    let err = keeper.admit("terminal.list").expect_err("refused");
    assert_eq!((err.code, err.hint), (ErrorCode::BadRequest, None));
}

fn fixture(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/envelope/proto1")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Every key of `frozen` is in `current` with the same JSON type and the same scalar value; additions are fine.
fn assert_superset(frozen: &Value, current: &Value, at: &str) {
    match (frozen, current) {
        (Value::Object(f), Value::Object(c)) => {
            for (key, value) in f {
                let Some(now) = c.get(key) else {
                    panic!("{at}.{key} was removed or renamed")
                };
                assert_superset(value, now, &format!("{at}.{key}"));
            }
        }
        (Value::Array(f), Value::Array(c)) => {
            assert_eq!(f.len(), c.len(), "{at}: array length");
            for (i, (a, b)) in f.iter().zip(c).enumerate() {
                assert_superset(a, b, &format!("{at}[{i}]"));
            }
        }
        (Value::Object(_) | Value::Array(_), _) => panic!("{at}: type changed from {frozen} to {current}"),
        _ => assert_eq!(frozen, current, "{at}"),
    }
}

fn reencode_request<P: Serialize + DeserializeOwned>(bytes: &[u8]) -> Value {
    let Ok(ClientMsg::Request(req)) = decode_client_msg(bytes) else {
        panic!("request")
    };
    let params: P = req.params().expect("params");
    to_json(&Request {
        id: req.id,
        m: req.m,
        p: to_json(&params),
    })
}

fn reencode_ok<T: Serialize + DeserializeOwned>(bytes: &[u8]) -> Value {
    let Ok(DaemonMsg::Response(Response {
        id,
        reply: Reply::Ok(ok),
    })) = decode_daemon_msg(bytes)
    else {
        panic!("ok response")
    };
    let typed: T = serde_json::from_value(ok).expect("typed result");
    to_json(&Response {
        id,
        reply: Reply::Ok(to_json(&typed)),
    })
}

fn reencode_reply(bytes: &[u8]) -> Value {
    let Ok(DaemonMsg::Response(resp)) = decode_daemon_msg(bytes) else {
        panic!("response")
    };
    to_json(&resp)
}

#[test]
fn management_envelope_frozen() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/envelope/proto1");
    let present: BTreeSet<String> = std::fs::read_dir(&dir)
        .expect("fixture dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    type Reencode = fn(&[u8]) -> Value;
    let cases: [(&str, Reencode); 12] = [
        ("hello.json", |b| match decode_client_msg(b) {
            Ok(ClientMsg::Hello(h)) => to_json(&Handshake::Hello(h)),
            other => panic!("{other:?}"),
        }),
        ("welcome.json", |b| match decode_daemon_msg(b) {
            Ok(DaemonMsg::Welcome(w)) => to_json(&Handshake::Welcome(w)),
            other => panic!("{other:?}"),
        }),
        ("refused.json", |b| match decode_daemon_msg(b) {
            Ok(DaemonMsg::Refused(r)) => to_json(&Handshake::Refused(r)),
            other => panic!("{other:?}"),
        }),
        ("core_status.request.json", reencode_request::<CoreStatusParams>),
        ("core_status.response.json", reencode_ok::<CoreStatus>),
        ("core_stop.request.json", reencode_request::<CoreStopParams>),
        ("core_stop.response.json", reencode_ok::<CoreStopResult>),
        ("core_restart.request.json", reencode_request::<CoreRestartParams>),
        ("core_restart.op.json", reencode_reply),
        ("core_restart.response.json", reencode_ok::<CoreRestartResult>),
        ("core_restart.busy.json", reencode_reply),
        ("refused_method.response.json", reencode_reply),
    ];
    let expected: BTreeSet<String> = cases.iter().map(|(name, _)| (*name).to_owned()).collect();
    assert_eq!(
        present, expected,
        "every frozen fixture is checked, and none was deleted"
    );
    for (name, reencode) in cases {
        let frozen = fixture(name);
        let current = reencode(&serde_json::to_vec(&frozen).expect("bytes"));
        assert_superset(&frozen, &current, name);
    }

    // The typed values behind the fixtures.
    let Ok(DaemonMsg::Response(Response {
        reply: Reply::Err(busy),
        ..
    })) = decode_daemon_msg(&serde_json::to_vec(&fixture("core_restart.busy.json")).expect("bytes"))
    else {
        panic!("busy")
    };
    assert_eq!(
        (busy.code, busy.busy),
        (
            ErrorCode::Busy,
            Some(Busy {
                live_terminals: 1,
                pending: 0
            })
        )
    );
    let status: CoreStatus =
        serde_json::from_value(fixture("core_status.response.json")["ok"].clone()).expect("status");
    assert_eq!(status.start_class, StartClass::CrashLoop);
    assert_eq!(status.env.kind, EnvKind::Wsl);
    assert_eq!(status.persistence, Persistence::Degraded);
    let Ok(DaemonMsg::Welcome(welcome)) =
        decode_daemon_msg(&serde_json::to_vec(&fixture("welcome.json")).expect("bytes"))
    else {
        panic!("welcome")
    };
    assert_eq!((welcome.env.uid, welcome.env.kind), (None, EnvKind::Native));
    let classes = [
        ("clean", StartClass::Clean),
        ("reboot", StartClass::Reboot),
        ("crash", StartClass::Crash),
        ("crash_loop", StartClass::CrashLoop),
    ];
    for (name, class) in classes {
        assert_eq!(to_json(&class), json!(name));
    }
}

/// Adds an unknown field to every object, except inside opaque `Value` payloads named in `opaque`.
fn with_unknowns(value: &Value, opaque: &[&str]) -> Value {
    match value {
        Value::Object(map) => {
            let mut out: serde_json::Map<String, Value> = map
                .iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        if opaque.contains(&k.as_str()) {
                            v.clone()
                        } else {
                            with_unknowns(v, opaque)
                        },
                    )
                })
                .collect();
            out.insert("zz_future".into(), json!({"nested": [1, "two"]}));
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(|v| with_unknowns(v, opaque)).collect()),
        other => other.clone(),
    }
}

/// `full` parses, parses identically with unknown fields everywhere, and `minimal` (every defaulted field absent)
/// parses too.
fn tolerant<T: DeserializeOwned + PartialEq + std::fmt::Debug>(full: Value, minimal: Value, opaque: &[&str]) -> T {
    let parsed: T = serde_json::from_value(full.clone()).unwrap_or_else(|e| panic!("{full}: {e}"));
    let extra = with_unknowns(&full, opaque);
    let bytes = serde_json::to_vec(&extra).expect("bytes");
    let from_bytes: T = serde_json::from_slice(&bytes).unwrap_or_else(|e| panic!("{extra}: {e}"));
    assert_eq!(from_bytes, parsed, "unknown fields are ignored: {extra}");
    serde_json::from_value::<T>(minimal.clone()).unwrap_or_else(|e| panic!("{minimal}: {e}"));
    parsed
}

#[test]
fn unknown_fields_ignored() {
    let env = json!({"id":"native","kind":"native","home":"/h","shell":"/bin/sh","uid":1});
    let core = json!({"running":true,"build":"b","proto":1,"pid":2,"env":env,"started_ms":3,"start_class":"clean",
        "safe_mode":false,"live_terminals":0,"persistence":"durable","app_attached":true,"warnings":["w"],"paths":{"run":"/r"}});
    let core_min = json!({"running":true,"build":"b","proto":1,"pid":2,"env":env,"started_ms":3,"start_class":"clean",
        "safe_mode":false,"live_terminals":0,"persistence":"durable","app_attached":true});

    let h: Hello = tolerant(
        json!({"proto":1,"client":"app","build":"b","features":["x"],"caller":{"terminal":"t_1","cwd":"/c"}}),
        json!({"proto":1,"client":"app","build":"b"}),
        &[],
    );
    assert_eq!(
        h.caller,
        Some(Caller {
            terminal: Some(tid("t_1")),
            cwd: Some("/c".into())
        })
    );
    let w: Welcome = tolerant(
        json!({"proto":1,"build":"b","pid":2,"started_ms":3,"env":env,"ghostty":"1.1.0","features":["f"],"safe_mode":false,
            "live_terminals":0,"persistence":"durable","warnings":["w"]}),
        json!({"proto":1,"build":"b","pid":2,"started_ms":3,"env":env,"ghostty":"1.1.0","safe_mode":false,
            "live_terminals":0,"persistence":"durable"}),
        &[],
    );
    assert_eq!(
        w.env,
        EnvInfo {
            id: "native".into(),
            kind: EnvKind::Native,
            home: "/h".into(),
            shell: "/bin/sh".into(),
            uid: Some(1)
        }
    );
    let r = json!({"code":"already","have":1,"build":"b","live_terminals":0});
    tolerant::<Refused>(r.clone(), r, &[]);
    // Top-level extras next to `hello` / `welcome` / `refused` are ignored by the stream-0 decoders.
    let msg = |v: &Value| serde_json::to_vec(&with_unknowns(v, &[])).expect("bytes");
    let client_hello = decode_client_msg(&msg(&json!({"hello":{"proto":1,"client":"cli","build":"b"}})));
    assert_eq!(
        client_hello,
        Ok(ClientMsg::Hello(Hello {
            proto: 1,
            client: Role::Cli,
            build: "b".into(),
            features: vec![],
            caller: None
        }))
    );
    let welcome = decode_daemon_msg(&msg(&json!({"welcome": to_json(&w)})));
    assert_eq!(welcome, Ok(DaemonMsg::Welcome(Box::new(w))));
    let refused = decode_daemon_msg(&msg(
        &json!({"refused":{"code":"proto_mismatch","have":2,"build":"b","live_terminals":1}}),
    ));
    assert!(
        matches!(
            refused,
            Ok(DaemonMsg::Refused(Refused {
                code: RefusedCode::ProtoMismatch,
                have: 2,
                ..
            }))
        ),
        "{refused:?}"
    );
    let event = decode_daemon_msg(&msg(&json!({"ev":"activity","seq":3,"terminal":"t_1"})));
    assert_eq!(
        event,
        Ok(DaemonMsg::Event(Event {
            seq: 3,
            body: EventBody::Activity { terminal: tid("t_1") }
        }))
    );

    tolerant::<Request>(json!({"id":1,"m":"x","p":{"a":1}}), json!({"id":1,"m":"x"}), &["p"]);
    let restart_params = Request {
        id: 1,
        m: CORE_RESTART.into(),
        p: with_unknowns(&json!({"if_idle":true}), &[]),
    };
    assert_eq!(
        restart_params.params::<CoreRestartParams>(),
        Ok(CoreRestartParams { if_idle: true })
    );
    assert_eq!(
        Request {
            id: 1,
            m: OP_RESULT.into(),
            p: json!({"op":"op_1","x":1})
        }
        .params::<OpResultParams>(),
        Ok(OpResultParams {
            op: "op_1".parse().expect("op")
        })
    );
    assert_eq!(
        Request {
            id: 1,
            m: CORE_STOP.into(),
            p: json!({"force":true})
        }
        .params::<CoreStopParams>(),
        Ok(CoreStopParams {})
    );

    for reply in [
        json!({"id":1,"ok":{"a":1}}),
        json!({"id":1,"err":{"code":"busy","message":"m"}}),
        json!({"id":1,"op":"op_9"}),
    ] {
        tolerant::<Response>(reply.clone(), reply, &["ok"]);
    }
    let err: ErrorBody = tolerant(
        json!({"code":"busy","message":"m","hint":"h","busy":{"live_terminals":1,"pending":2}}),
        json!({"code":"busy","message":"m"}),
        &[],
    );
    assert_eq!(
        err.busy,
        Some(Busy {
            live_terminals: 1,
            pending: 2
        })
    );

    let status_core: CoreStatus = tolerant(core.clone(), core_min.clone(), &["paths"]);
    assert_eq!(status_core.paths.get("run"), Some(&json!("/r")));
    tolerant::<CoreStopResult>(
        json!({"stopped":true,"terminals":2}),
        json!({"stopped":true,"terminals":2}),
        &[],
    );
    tolerant::<CoreRestartResult>(
        json!({"restarted":true,"terminals":0}),
        json!({"restarted":true,"terminals":0}),
        &[],
    );
    tolerant::<CoreRestartParams>(json!({"if_idle":true}), json!({}), &[]);
    tolerant::<StatusResult>(
        json!({"core":core,"caller":{"terminal":"t_1","worktree":"w_1","project":"p_1"},"app":{"visible_terminal":"t_1","focused":true},
            "ops":[{"op":"op_1","method":"worktree.create","state":"done","result":{"ok":{"created":true}}},{"op":"op_2","method":"usage.refresh","state":"pending"}]}),
        json!({"core":core_min}),
        &["paths", "ok"],
    );
    tolerant::<OpPoll>(
        json!({"state":"done","result":{"err":{"code":"timeout","message":"m"}}}),
        json!({"state":"pending"}),
        &[],
    );

    let events = [
        json!({"ev":"upsert","seq":1,"kind":"terminal","value":{"id":"t_1"}}),
        json!({"ev":"remove","seq":2,"kind":"project","id":"p_1"}),
        json!({"ev":"status","seq":3,"terminal":"t_1","status":{"word":"working"}}),
        json!({"ev":"activity","seq":4,"terminal":"t_1"}),
        json!({"ev":"notify","seq":5,"terminal":"t_1","title":"T","body":"B"}),
        json!({"ev":"focus_requested","seq":6,"env":"native","project":"p_1","worktree":"w_1","terminal":"t_1"}),
        json!({"ev":"app.activate","seq":7,"terminal":"t_1"}),
        json!({"ev":"input_rejected","seq":8,"terminal":"t_1","stream":7,"bytes":1_048_577,"reason":"too_large"}),
        json!({"ev":"op.done","seq":9,"op":"op_1","ok":{"created":true}}),
        json!({"ev":"usage.changed","seq":10,"env":"native","readings":[{"pct":12}]}),
        json!({"ev":"core","seq":11,"safe_mode":true,"resuming":["t_1"],"persistence":"degraded","warnings":["w"]}),
    ];
    let minimal = [
        json!({"ev":"notify","seq":5,"body":"B"}),
        json!({"ev":"focus_requested","seq":6,"env":"native"}),
        json!({"ev":"app.activate","seq":7}),
        json!({"ev":"core","seq":11,"safe_mode":false,"persistence":"durable"}),
    ];
    for event in &events {
        let ev: Event = tolerant(event.clone(), event.clone(), &["value", "status", "readings", "ok"]);
        assert_ne!(ev.body, EventBody::Unknown, "{event}");
        assert_eq!(to_json(&ev), *event, "events re-encode exactly, with no id");
    }
    for event in minimal {
        tolerant::<Event>(event.clone(), event, &[]);
    }
    let paint_begin = json!({"paint_seq":1,"cols":80,"rows":24,"history_lines":0,"recovery":true});
    tolerant::<PaintBegin>(paint_begin.clone(), paint_begin, &[]);
    tolerant::<PaintEnd>(json!({"paint_seq":1}), json!({"paint_seq":1}), &[]);
    tolerant::<CloseReason>(
        json!({"reason":"exited","code":3}),
        json!({"reason":"exited","code":3}),
        &[],
    );
}

#[test]
fn events_shapes() {
    let rejected = Event {
        seq: 12,
        body: EventBody::InputRejected(InputRejected {
            terminal: tid("t_7a01c3e2"),
            stream: 7,
            bytes: 1_048_577,
            reason: RejectReason::TooLarge,
        }),
    };
    let bytes = serde_json::to_vec(&rejected).expect("json");
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).expect("json"),
        json!({"ev":"input_rejected","seq":12,"terminal":"t_7a01c3e2","stream":7,"bytes":1_048_577,"reason":"too_large"})
    );
    assert_eq!(decode_daemon_msg(&bytes), Ok(DaemonMsg::Event(rejected)));
    let reasons = [
        (RejectReason::Overflow, "overflow"),
        (RejectReason::TooLarge, "too_large"),
        (RejectReason::NotRunning, "not_running"),
    ];
    for (reason, name) in reasons {
        assert_eq!(to_json(&reason), json!(name));
    }

    let done = Event {
        seq: 13,
        body: EventBody::OpDone(OpDone {
            op: "op_3f1a".parse().expect("op"),
            outcome: OpOutcome::Err(ErrorBody::new(ErrorCode::GitFailed, "fatal")),
        }),
    };
    assert_eq!(
        to_json(&done),
        json!({"ev":"op.done","seq":13,"op":"op_3f1a","err":{"code":"git_failed","message":"fatal"}})
    );
    let core = Event {
        seq: 14,
        body: EventBody::Core(CoreEvent {
            safe_mode: false,
            resuming: vec![],
            persistence: Persistence::Durable,
            warnings: vec![],
        }),
    };
    assert_eq!(
        to_json(&core),
        json!({"ev":"core","seq":14,"safe_mode":false,"resuming":[],"persistence":"durable","warnings":[]})
    );
    let focus = EventBody::FocusRequested(FocusRequested {
        env: "wsl:Ubuntu".into(),
        project: None,
        worktree: None,
        terminal: Some(tid("t_1")),
    });
    assert_eq!(
        to_json(&Event { seq: 1, body: focus }),
        json!({"ev":"focus_requested","seq":1,"env":"wsl:Ubuntu","terminal":"t_1"})
    );
    let activate = EventBody::AppActivate(Activate {
        terminal: Some(tid("t_2")),
        ..Activate::default()
    });
    assert_eq!(
        to_json(&Event { seq: 2, body: activate }),
        json!({"ev":"app.activate","seq":2,"terminal":"t_2"})
    );
    let notify = EventBody::Notify(Notify {
        terminal: None,
        title: None,
        body: "hi".into(),
    });
    assert_eq!(
        to_json(&Event { seq: 3, body: notify }),
        json!({"ev":"notify","seq":3,"body":"hi"})
    );
    let upsert = EventBody::Upsert {
        kind: RecordKind::Worktree,
        value: json!({"id":"w_1"}),
    };
    assert_eq!(
        to_json(&Event { seq: 4, body: upsert }),
        json!({"ev":"upsert","seq":4,"kind":"worktree","value":{"id":"w_1"}})
    );

    // Events this build doesn't know are ignored, never an error, and never sent.
    let future = decode_daemon_msg(br#"{"ev":"sparkle","seq":15,"level":3}"#);
    assert_eq!(
        future,
        Ok(DaemonMsg::Event(Event {
            seq: 15,
            body: EventBody::Unknown
        }))
    );
    assert!(
        serde_json::to_value(Event {
            seq: 16,
            body: EventBody::Unknown
        })
        .is_err()
    );
}

#[test]
fn status_shape() {
    assert!(!is_management(STATUS));
    let core: CoreStatus = serde_json::from_value(fixture("core_status.response.json")["ok"].clone()).expect("core");
    let mut status = StatusResult {
        core: core.clone(),
        caller: StatusCaller::default(),
        app: None,
        ops: vec![],
    };
    let value = to_json(&status);
    // Key order depends on serde_json's `preserve_order`, which workspace feature unification (gpui) can enable.
    let mut keys = value
        .as_object()
        .map(|o| o.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    keys.sort();
    assert_eq!(keys, vec!["caller".to_string(), "core".into(), "ops".into()]);
    assert_eq!(value["core"], to_json(&core));
    assert_eq!(value["caller"], json!({}));

    status.app = Some(AppStatus {
        visible_terminal: Some(tid("t_9")),
        focused: true,
    });
    status.caller = StatusCaller {
        terminal: Some(tid("t_1")),
        worktree: Some("w_5d1c9a07".parse::<WorktreeId>().expect("w")),
        project: Some("p_9f0c11aa".parse::<ProjectId>().expect("p")),
    };
    status.ops = vec![
        OpSummary {
            op: "op_1".parse().expect("op"),
            method: "worktree.create".into(),
            poll: OpPoll::Pending,
        },
        OpSummary {
            op: "op_2".parse().expect("op"),
            method: "core.restart".into(),
            poll: OpPoll::Done {
                result: OpResult {
                    outcome: OpOutcome::Ok(json!({"restarted":true,"terminals":0})),
                },
            },
        },
    ];
    let value = to_json(&status);
    assert_eq!(value["app"], json!({"visible_terminal":"t_9","focused":true}));
    assert_eq!(
        value["caller"],
        json!({"terminal":"t_1","worktree":"w_5d1c9a07","project":"p_9f0c11aa"})
    );
    assert_eq!(
        value["ops"],
        json!([
            {"op":"op_1","method":"worktree.create","state":"pending"},
            {"op":"op_2","method":"core.restart","state":"done","result":{"ok":{"restarted":true,"terminals":0}}}
        ])
    );
    assert_eq!(
        serde_json::from_value::<StatusResult>(value).expect("round trip"),
        status
    );
    assert_eq!(to_json(&OpPoll::Pending), json!({"state":"pending"}));
}

#[test]
fn opaque_ids() {
    assert_eq!(TerminalId::from_u32(0x7a01_c3e2).as_str(), "t_7a01c3e2");
    assert_eq!(ProjectId::from_u32(1).to_string(), "p_00000001");
    assert_eq!(WorktreeId::from_u32(u32::MAX).as_str(), "w_ffffffff");
    assert_eq!(OpId::from_u32(0x3f1a).as_str(), "op_00003f1a");
    assert_eq!(
        [TerminalId::PREFIX, ProjectId::PREFIX, WorktreeId::PREFIX, OpId::PREFIX],
        ["t_", "p_", "w_", "op_"]
    );

    assert_eq!("t_x".parse::<TerminalId>().map(|t| t.to_string()), Ok("t_x".to_owned()));
    assert_eq!(
        "op_3f1a".parse::<OpId>().map(|o| o.as_str().to_owned()),
        Ok("op_3f1a".to_owned())
    );
    for bad in ["", "t_", "t", "p_1", "T_1", "t_1 ", "t_1/2", "t_é", "xt_1"] {
        assert_eq!(
            bad.parse::<TerminalId>(),
            Err(IdError {
                prefix: "t_",
                got: bad.to_owned()
            }),
            "{bad:?}"
        );
    }
    assert!("w_1".parse::<ProjectId>().is_err());
    assert!("op_".parse::<OpId>().is_err());
    assert_eq!(
        IdError {
            prefix: "t_",
            got: "p_1".into()
        }
        .to_string(),
        r#""p_1" is not a t_… id"#
    );

    assert_eq!(to_json(&tid("t_ab")), json!("t_ab"));
    assert_eq!(
        serde_json::from_value::<TerminalId>(json!("t_ab")).expect("id"),
        tid("t_ab")
    );
    assert!(serde_json::from_value::<TerminalId>(json!("p_ab")).is_err());
    assert!(serde_json::from_value::<TerminalId>(json!(5)).is_err());
    assert!(
        serde_json::from_value::<InputRejected>(json!({"terminal":"w_1","stream":1,"bytes":1,"reason":"overflow"}))
            .is_err()
    );
}
