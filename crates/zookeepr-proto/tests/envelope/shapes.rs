//! Event and `core.status` shapes: the stream-0 events and the status result serialize to their documented JSON.

use serde_json::{Value, json};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::handshake::Persistence;
use zookeepr_proto::ids::{ProjectId, WorktreeId};
use zookeepr_proto::mgmt::{CoreStatus, is_management};
use zookeepr_proto::msg::{
    Activate, AppStatus, CoreEvent, DaemonMsg, Event, EventBody, FocusRequested, InputRejected, OpDone, OpOutcome,
    OpPoll, OpResult, OpSummary, RecordKind, RejectReason, STATUS, StatusCaller, StatusResult, decode_daemon_msg,
};
use zookeepr_proto::notify::{Attention, AttentionReason, Notify, NotifyResult};

use super::{fixture, tid, to_json};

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
            updates: Vec::new(),
            clones: Vec::new(),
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
    assert_eq!(
        to_json(&Event {
            seq: 4,
            body: EventBody::CoreStopped { removed: false }
        }),
        json!({"ev":"core.stopped","seq":4})
    );
    assert_eq!(
        to_json(&Event {
            seq: 5,
            body: EventBody::CoreStopped { removed: true }
        }),
        json!({"ev":"core.stopped","seq":5,"removed":true})
    );
    let taken = json!({"id":"p_1","what":"project","name":"shop","tabs":7,"by":"t_1"});
    assert_eq!(
        to_json(&Event {
            seq: 6,
            body: EventBody::TakenOff(serde_json::from_value(taken).expect("the event"))
        }),
        json!({"ev":"taken_off","seq":6,"id":"p_1","what":"project","name":"shop","tabs":7,"by":"t_1"})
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
    let tagged: Notify = serde_json::from_value(json!({"title":"CI","body":"build done"})).expect("notify params");
    assert_eq!((tagged.terminal, tagged.title.as_deref()), (None, Some("CI")));
    assert_eq!(to_json(&NotifyResult { shown: false }), json!({"shown": false}));
    for (reason, wire) in [
        (AttentionReason::Blocked, "blocked"),
        (AttentionReason::Error, "error"),
        (AttentionReason::Done, "done"),
    ] {
        let attention = EventBody::Attention(Attention {
            terminal: tid("t_4"),
            reason,
        });
        assert_eq!(
            to_json(&Event {
                seq: 5,
                body: attention
            }),
            json!({"ev":"attention","seq":5,"terminal":"t_4","reason":wire})
        );
    }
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
