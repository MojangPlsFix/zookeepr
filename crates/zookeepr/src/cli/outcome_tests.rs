use std::sync::mpsc;

use serde_json::json;
use zookeepr_proto::msg::{Event, EventBody, Response};

use super::*;

/// PLAN §Error codes, the daemon-side list plus the two client-side codes.
const CANONICAL: [&str; 43] = [
    "bad_request",
    "project_not_found",
    "worktree_not_found",
    "group_not_found",
    "terminal_not_found",
    "not_in_worktree",
    "not_in_project",
    "ambiguous",
    "conflict",
    "busy",
    "target_blocked",
    "not_running",
    "not_taken",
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
    "update_failed",
    "not_available",
    "env_not_found",
    "not_connected",
    "needs_user",
    "timeout",
    "proto_mismatch",
    "breakaway_denied",
    "internal",
    "unavailable",
    "sandbox_denied",
];

#[test]
fn every_error_code_is_canonical_and_maps_to_1_or_3() {
    // AC-CLI-02 (the enumeration half).
    assert_eq!(ErrorCode::ALL.len(), CANONICAL.len());
    for code in ErrorCode::ALL {
        let name = serde_json::to_value(code).unwrap();
        assert!(CANONICAL.contains(&name.as_str().unwrap()), "{name}");
        let expected = if ["unavailable", "sandbox_denied", "proto_mismatch", "breakaway_denied"]
            .contains(&name.as_str().unwrap())
        {
            EXIT_TRANSPORT
        } else {
            EXIT_COMMAND
        };
        assert_eq!(exit_code(&Err(ErrorBody::new(code, "x"))), expected, "{name}");
    }
    assert_eq!(exit_code(&Ok(json!(null))), EXIT_OK);
    assert_eq!((EXIT_OK, EXIT_COMMAND, EXIT_USAGE, EXIT_TRANSPORT), (0, 1, 2, 3));
}

#[test]
fn envelopes_have_the_d43_shapes() {
    assert_eq!(envelope(&Ok(json!([1]))), json!({"ok":true,"result":[1]}));
    assert_eq!(
        envelope(&Err(ErrorBody::new(ErrorCode::ProjectNotFound, "no p_x"))),
        json!({"ok":false,"error":{"code":"project_not_found","message":"no p_x"}})
    );
    let mut busy = ErrorBody::new(ErrorCode::Busy, "live").with_hint("use --force");
    busy.busy = Some(zookeepr_proto::error::Busy {
        live_terminals: 1,
        pending: 0,
    });
    assert_eq!(
        envelope(&Err(busy)),
        json!({"ok":false,"error":{"code":"busy","message":"live","hint":"use --force"}})
    );
}

#[test]
fn render_is_compact_for_pipes_and_pretty_for_terminals() {
    let value = json!({"ok":true,"result":{"a":[1,2]}});
    assert_eq!(render(&value, false), "{\"ok\":true,\"result\":{\"a\":[1,2]}}\n");
    let pretty = render(&value, true);
    assert!(pretty.ends_with("}\n") && pretty.lines().count() > 1, "{pretty}");
    assert_eq!(serde_json::from_str::<Value>(&pretty).unwrap(), value);
}

#[test]
fn caller_carries_a_valid_terminal_id_and_the_cwd() {
    let cwd = Path::new("/home/u/app");
    let managed = caller(Some("t_9f2c1a00"), Some(cwd));
    assert_eq!(managed.terminal.unwrap().as_str(), "t_9f2c1a00");
    assert_eq!(managed.cwd.as_deref(), Some("/home/u/app"));
    for bad in [None, Some(""), Some("p_1"), Some("t_")] {
        assert_eq!(caller(bad, Some(cwd)).terminal, None, "{bad:?}");
    }
    assert_eq!(caller(None, None).cwd, None);
}

#[test]
fn timeout_names_the_op_for_long_operations() {
    let op: OpId = "op_3f1a".parse().unwrap();
    let err = timeout("worktree.create", Duration::from_secs(900), Some(&op));
    assert_eq!(err.code, ErrorCode::Timeout);
    assert_eq!(err.message, "worktree.create did not finish within 900 s");
    assert_eq!(
        err.hint.as_deref(),
        Some("op op_3f1a: zookeepr status shows the result")
    );
    assert_eq!(timeout("status", Duration::from_secs(10), None).hint, None);
}

fn response(id: u64, reply: Reply) -> Inbound {
    Ok(DaemonMsg::Response(Response { id, reply }))
}

fn wait(msgs: Vec<Inbound>, deadline: Duration) -> Result<Value, ErrorBody> {
    let (tx, rx) = mpsc::channel();
    for msg in msgs {
        tx.send(msg).unwrap();
    }
    await_reply(&rx, "worktree.create", Instant::now(), deadline)
}

#[test]
fn await_reply_skips_to_its_final_reply() {
    let event = Ok(DaemonMsg::Event(Event {
        seq: 1,
        body: EventBody::Activity {
            terminal: "t_1".parse().unwrap(),
        },
    }));
    let op: OpId = "op_1".parse().unwrap();
    let msgs = vec![
        event,
        response(7, Reply::Ok(json!("other"))),
        response(REQUEST_ID, Reply::Op(op)),
        response(REQUEST_ID, Reply::Ok(json!({"created":true}))),
    ];
    assert_eq!(wait(msgs, Duration::from_secs(5)), Ok(json!({"created":true})));
    let err = ErrorBody::new(ErrorCode::NotARepo, "x");
    assert_eq!(
        wait(
            vec![response(REQUEST_ID, Reply::Err(err.clone()))],
            Duration::from_secs(5)
        ),
        Err(err)
    );
}

#[test]
fn await_reply_times_out_with_the_op_id() {
    // A method deadline is exit 1 `timeout`, with the op id when the request became a long operation.
    let op: OpId = "op_9z".parse().unwrap();
    let (tx, rx) = mpsc::channel();
    tx.send(response(REQUEST_ID, Reply::Op(op))).unwrap();
    let start = Instant::now();
    let err = await_reply(&rx, "worktree.create", start, Duration::from_millis(30)).unwrap_err();
    assert!(start.elapsed() >= Duration::from_millis(30));
    assert_eq!(err.code, ErrorCode::Timeout);
    assert_eq!(err.hint.as_deref(), Some("op op_9z: zookeepr status shows the result"));
    assert_eq!(exit_code(&Err(err)), EXIT_COMMAND);
    drop(tx);
}

#[test]
fn await_reply_reports_a_closed_connection_as_unavailable() {
    let err = wait(vec![Err("gone".to_owned())], Duration::from_secs(5)).unwrap_err();
    assert_eq!((err.code, err.message.as_str()), (ErrorCode::Unavailable, "gone"));
    let (tx, rx) = mpsc::channel::<Inbound>();
    drop(tx);
    let err = await_reply(&rx, "status", Instant::now(), Duration::from_secs(5)).unwrap_err();
    assert_eq!(err.code, ErrorCode::Unavailable);
    assert_eq!(exit_code(&Err(err)), EXIT_TRANSPORT);
}

#[test]
fn deadline_hook_replaces_the_method_deadline() {
    let base = Duration::from_secs(900);
    assert_eq!(deadline_override(Some(" 250\n"), base), Duration::from_millis(250));
    assert_eq!(deadline_override(Some("0"), base), Duration::ZERO);
    for bad in [None, Some(""), Some("-1"), Some("1.5"), Some("soon")] {
        assert_eq!(deadline_override(bad, base), base, "{bad:?}");
    }
}

/// A core that goes away over a message may have typed it: that is told, and of nothing else.
#[test]
fn a_send_without_an_answer_may_have_gone_in() {
    let cut = |method, code| unanswered(method, ErrorBody::new(code, "gone"));
    for method in ["terminal.send", "terminal.send_key", "agent.send"] {
        for code in [ErrorCode::Unavailable, ErrorCode::Timeout] {
            let told = cut(method, code);
            assert_eq!(told.code, code);
            assert!(
                told.message.contains("may have gone in") && told.hint.is_some(),
                "{told:?}"
            );
        }
        assert_eq!(cut(method, ErrorCode::Busy), ErrorBody::new(ErrorCode::Busy, "gone"));
    }
    let list = cut("agent.list", ErrorCode::Unavailable);
    assert_eq!(list, ErrorBody::new(ErrorCode::Unavailable, "gone"));
}

/// The request goes out only once a core answered `hello`, so a core that dies before answering never had it:
/// only `hello` is sent again to its successor, and a core that answered is never replaced.
#[test]
fn the_request_waits_for_the_handshake_answer() {
    let event = || {
        Ok(Ok(DaemonMsg::Event(Event {
            seq: 1,
            body: EventBody::Unknown,
        })))
    };
    let early = Duration::from_millis(5);
    assert_eq!(opening(event(), true, early), Opening::Send);
    let closed = || Ok(Err("the core closed the connection".to_owned()));
    assert_eq!(opening(closed(), false, early), Opening::Relaunch);
    assert_eq!(
        opening(closed(), true, early),
        Opening::Unavailable("the core closed the connection".to_owned()),
        "a core that sent a byte served the connection"
    );
    assert_eq!(
        opening(closed(), false, crate::ipc::launch::policy::START_WAIT),
        Opening::Unavailable("the core closed the connection".to_owned()),
        "only within the start wait"
    );
    assert_eq!(opening(Err(RecvTimeoutError::Timeout), false, early), Opening::TimedOut);
    assert!(matches!(
        opening(Err(RecvTimeoutError::Disconnected), false, early),
        Opening::Unavailable(_)
    ));
}

/// `agent update` exits 1 when one update failed or was refused, whatever the others did.
#[test]
fn a_failed_update_is_a_command_error() {
    let row = |outcome: &str, error: Option<&str>| {
        let error = error.map(|message| json!({"code": "busy", "message": message}));
        json!({"harness": "x", "name": "X", "outcome": outcome, "error": error})
    };
    let failed = |rows: &[Value]| failed_updates("agent.update", &json!({"results": rows}));
    let fine = [row("updated", None), row("current", None), row("manual", None)];
    assert_eq!(failed(&fine), None);
    let one = failed(&[fine[0].clone(), row("refused", Some("a"))]).unwrap();
    assert_eq!((one.code, one.message.as_str()), (ErrorCode::Busy, "a"));
    assert_eq!(exit_code(&Err(one)), EXIT_COMMAND);
    let two = failed(&[row("refused", Some("a")), fine[0].clone(), row("failed", Some("b"))]).unwrap();
    assert_eq!(two.code, ErrorCode::UpdateFailed);
    assert_eq!(two.message, "2 of 3 updates failed: a; b");
    // No other method's result is read as one.
    assert_eq!(
        failed_updates("status", &json!({"results": [row("failed", Some("a"))]})),
        None
    );
}
