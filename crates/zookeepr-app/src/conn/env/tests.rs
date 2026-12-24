use std::sync::mpsc::{self, Receiver};

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::frame::{Decoder, Frame, Kind, Origin, Payload};
use zookeepr_proto::handshake::{EnvInfo, EnvKind, PROTO, Persistence};
use zookeepr_proto::msg::{
    CORE_SETTINGS, ClientMsg, DISPLAY_SET, DaemonMsg, Event, EventBody, RecordKind, Reply, Response, decode_client_msg,
};

use super::*;
use crate::vm::conn_state::{CONNECT_TIMEOUT_MS, Phase};
use crate::vm::remove::{HideWorktree, NoticeKind};

pub(super) fn conn() -> (EnvConn, Receiver<Vec<u8>>, u64) {
    let spec = EnvSpec {
        id: "native".into(),
        name: "Linux".into(),
        launch: Some(Launch::native("/nowhere/zookeepr".into())),
    };
    let mut conn = EnvConn::new(0, spec, Settings::default(), display((8, 17), (80, 24)));
    let (tx, rx) = mpsc::channel();
    let link = conn.adopt(Wire::new(tx), 0);
    (conn, rx, link)
}

/// Every client frame sent so far.
pub(super) fn sent(rx: &Receiver<Vec<u8>>) -> Vec<Frame> {
    let mut dec = Decoder::new(Origin::Client);
    for bytes in rx.try_iter() {
        dec.feed(&bytes);
    }
    let mut frames = Vec::new();
    while let Ok(Some(frame)) = dec.next_frame() {
        frames.push(frame);
    }
    frames
}

/// The methods of the requests among `frames` (`hello` for the handshake), with their ids.
fn methods(frames: &[Frame]) -> Vec<(u64, String)> {
    frames
        .iter()
        .filter(|f| f.kind() == Kind::Msg)
        .map(|f| match decode_client_msg(f.payload()).expect("client msg") {
            ClientMsg::Hello(h) => {
                assert_eq!((h.proto, h.client), (PROTO, Role::App));
                (0, "hello".to_owned())
            }
            ClientMsg::Request(r) => (r.id, r.m),
        })
        .collect()
}

pub(super) fn welcome(persistence: Persistence) -> Item {
    Item::Msg(DaemonMsg::Welcome(Box::new(Welcome {
        proto: PROTO,
        build: crate::conn::BUILD.into(),
        pid: 42,
        started_ms: 1,
        env: EnvInfo {
            id: "native".into(),
            kind: EnvKind::Native,
            home: "/home/u".into(),
            shell: "/bin/sh".into(),
            uid: Some(1000),
            automount_root: None,
        },
        ghostty: "1.1.0".into(),
        features: Vec::new(),
        harnesses: Vec::new(),
        harness_descriptors: Vec::new(),
        safe_mode: false,
        live_terminals: 0,
        persistence,
        warnings: Vec::new(),
    })))
}

pub(super) fn ok(id: u64, value: Value) -> Item {
    Item::Msg(DaemonMsg::Response(Response {
        id,
        reply: Reply::Ok(value),
    }))
}

fn event(body: EventBody) -> Item {
    Item::Msg(DaemonMsg::Event(Event { seq: 1, body }))
}

fn op(id: u64, bits: u32) -> Item {
    Item::Msg(DaemonMsg::Response(Response {
        id,
        reply: Reply::Op(zookeepr_proto::ids::OpId::from_u32(bits)),
    }))
}

fn op_done(bits: u32, outcome: zookeepr_proto::msg::OpOutcome) -> Item {
    event(EventBody::OpDone(zookeepr_proto::msg::OpDone {
        op: zookeepr_proto::ids::OpId::from_u32(bits),
        outcome,
    }))
}

/// A welcomed and subscribed connection; the frames so far are drained.
pub(super) fn live() -> (EnvConn, Receiver<Vec<u8>>, u64) {
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 1);
    sent(&rx);
    (c, rx, link)
}

pub(super) fn last_request(rx: &Receiver<Vec<u8>>) -> zookeepr_proto::msg::Request {
    let frames = sent(rx);
    match frames.last().map(|f| decode_client_msg(f.payload())) {
        Some(Ok(ClientMsg::Request(r))) => r,
        other => panic!("{other:?}"),
    }
}

fn created_value() -> Value {
    json!({"created": true, "branch_created": true, "base": "origin/main", "fetched": true,
           "worktree": {"id": "w_00000009", "project": "p_00000001", "env": "native", "name": "login-fix",
                        "path": "/src/z.worktrees/login-fix", "main": false, "order": 1, "branch": "login-fix"},
           "persistence": "durable", "focused": true})
}

#[path = "ops_tests.rs"]
mod ops;

fn info(id: &str) -> Value {
    json!({"id": id, "title": "sh", "env": "native", "cwd": "/", "kind": "shell", "running": true,
           "persistence": "durable"})
}

/// AC-PROTO-41 (app part): `core.settings` and `display.set` precede `events.subscribe` on every connect.
#[test]
fn connect_sequence() {
    let (mut c, rx, link) = conn();
    assert_eq!(methods(&sent(&rx)), [(0, "hello".to_owned())]);
    assert_eq!(c.on_item(link, welcome(Persistence::Durable), 1), [Update::Phase]);
    assert_eq!(c.state.phase(), Phase::Connected);
    assert_eq!(c.core_pid(), Some(42));
    let frames = sent(&rx);
    assert_eq!(
        methods(&frames),
        [
            (1, CORE_SETTINGS.to_owned()),
            (2, DISPLAY_SET.to_owned()),
            (3, EVENTS_SUBSCRIBE.to_owned())
        ]
    );
    let Ok(ClientMsg::Request(display)) = decode_client_msg(frames[1].payload()) else {
        panic!()
    };
    assert_eq!(display.p["grid"], json!([80, 24]));
    assert_eq!(display.p["bg"], json!("#000000"));

    let updates = c.on_item(
        link,
        ok(
            3,
            json!({"seq": 0, "core": {"safe_mode": false, "persistence": "degraded"}}),
        ),
        2,
    );
    assert_eq!(updates, [Update::Subscribed, Update::Phase]);
    assert!(
        c.state.banner(2, "Linux").is_some(),
        "degraded marker from the snapshot"
    );
    assert_eq!(
        methods(&sent(&rx)),
        [(4, TERMINAL_LIST.to_owned()), (5, PROJECT_LIST.to_owned())]
    );

    // A new connection repeats the sequence.
    assert_eq!(
        c.on_item(link, Item::Ended("eof".into()), 3),
        [Update::Lost { freed: vec![] }, Update::Phase]
    );
    assert!(c.state.frozen());
    let (tx, rx) = mpsc::channel();
    let link = c.adopt(Wire::new(tx), 4);
    c.on_item(link, welcome(Persistence::Durable), 5);
    let names: Vec<String> = methods(&sent(&rx)).into_iter().map(|(_, m)| m).collect();
    assert_eq!(names, ["hello", CORE_SETTINGS, DISPLAY_SET, EVENTS_SUBSCRIBE]);
}

/// AC-CONFIG-03: without the user's settings (an unusable `config.toml` since the app's start) no connect sends any;
/// they go out once they are there, and with every connect from then on.
#[test]
fn a_core_keeps_its_settings_while_the_app_has_none() {
    let (mut c, rx, link) = conn();
    c.settings = None;
    c.on_item(link, welcome(Persistence::Durable), 1);
    let names = || -> Vec<String> { methods(&sent(&rx)).into_iter().map(|(_, m)| m).collect() };
    assert_eq!(names(), ["hello", DISPLAY_SET, EVENTS_SUBSCRIBE]);
    c.push_settings(Settings::default());
    assert_eq!(names(), [CORE_SETTINGS]);
}

/// AC-AGENT-34 (app part): the grid the app attaches at is what `display.set` reports: a changed grid is sent
/// before the attach that uses it, an unchanged one is not sent again, and a new connection reports it.
#[test]
fn display_follows_the_attach_grid() {
    let (mut c, rx, link) = live();
    c.show(Some("t_1"), (132, 41));
    let frames = sent(&rx);
    let names: Vec<String> = methods(&frames).into_iter().map(|(_, m)| m).collect();
    assert_eq!(names, [DISPLAY_SET, TERMINAL_ATTACH]);
    let Ok(ClientMsg::Request(display)) = decode_client_msg(frames[0].payload()) else {
        panic!()
    };
    assert_eq!(
        (&display.p["grid"], &display.p["cell"]),
        (&json!([132, 41]), &json!([8, 17]))
    );
    c.show(Some("t_2"), (132, 41));
    let names: Vec<String> = methods(&sent(&rx)).into_iter().map(|(_, m)| m).collect();
    assert_eq!(names, [TERMINAL_ATTACH], "the same grid is not sent again");
    c.on_item(link, Item::Ended("eof".into()), 3);
    let (tx, rx) = mpsc::channel();
    let link = c.adopt(Wire::new(tx), 4);
    c.on_item(link, welcome(Persistence::Durable), 5);
    let frames = sent(&rx);
    let Ok(ClientMsg::Request(display)) = decode_client_msg(frames[2].payload()) else {
        panic!()
    };
    assert_eq!(
        (display.m.as_str(), &display.p["grid"]),
        (DISPLAY_SET, &json!([132, 41]))
    );
}

#[test]
fn stale_links_are_ignored() {
    let (mut c, _rx, link) = conn();
    assert!(c.on_item(link + 1, welcome(Persistence::Durable), 1).is_empty());
    assert_eq!(c.state.phase(), Phase::Starting);
}

/// M1.W3: the deadline item ends a link that got no `welcome` within 45 s; the next attempt backs off.
#[test]
fn no_welcome_within_45s_ends_attempt() {
    let (mut c, rx, link) = conn();
    let at = c.state.welcome_deadline().expect("the attempt waits for its welcome");
    assert_eq!(at, CONNECT_TIMEOUT_MS);
    assert!(
        c.on_item(link, Item::NoWelcome, at - 1).is_empty(),
        "early timers do nothing"
    );
    assert_eq!(c.state.phase(), Phase::Starting);
    assert_eq!(
        c.on_item(link, Item::NoWelcome, at),
        [Update::Lost { freed: vec![] }, Update::Phase]
    );
    assert!(c.wire().is_none(), "the link is dropped, closing the bridge's stdin");
    assert_eq!(c.state.phase(), Phase::Disconnected { since: at });
    assert_eq!(c.state.retry_at(at), Some(at + 1_000));
    assert!(
        c.on_item(link, Item::Ended("eof".into()), at + 1).is_empty(),
        "the bridge's own end is stale"
    );
    drop(rx);

    // A welcomed attempt ignores its deadline.
    let (tx, _rx) = mpsc::channel();
    let link = c.adopt(Wire::new(tx), 2 * CONNECT_TIMEOUT_MS);
    c.on_item(link, welcome(Persistence::Durable), 2 * CONNECT_TIMEOUT_MS + 1);
    assert!(c.on_item(link, Item::NoWelcome, 4 * CONNECT_TIMEOUT_MS).is_empty());
    assert_eq!(c.state.phase(), Phase::Connected);
}

/// The deadline thread of a spawned attempt queues `NoWelcome` for its link once the deadline passes; a
/// `welcome` stops it, so a connected app keeps no deadline running.
#[test]
fn the_deadline_thread_queues_no_welcome_or_stops() {
    let spec = EnvSpec {
        id: "native".into(),
        name: "Linux".into(),
        launch: None,
    };
    let mut c = EnvConn::new(3, spec, Settings::default(), display((8, 17), (80, 24)));
    let inbox = Inbox::default();
    c.state.attempt(0);
    c.link_no = 7;
    c.watch(&inbox, CONNECT_TIMEOUT_MS);
    let got = loop {
        let mut batch = inbox.drain();
        if let Some(got) = batch.pop() {
            break got;
        }
        thread::sleep(Duration::from_millis(1));
    };
    assert_eq!((got.env, got.link, got.item), (3, 7, Item::NoWelcome));

    let (mut c, _rx, link) = conn();
    c.watch(&inbox, 0);
    assert!(c.watchdog.is_some());
    c.on_item(link, welcome(Persistence::Durable), 1);
    assert!(c.watchdog.is_none(), "the welcome stops the deadline thread");
}

/// AC-SSH-24: the 45 s deadline is for a bridge on this computer; a server's link times itself.
#[cfg(unix)]
#[test]
fn only_a_server_has_no_connect_deadline() {
    let server = crate::vm::server::Server {
        key: zookeepr_proto::model::ServerKey::new("build").expect("a key"),
        destination: crate::vm::server::Destination::new("build").expect("a destination"),
        name: None,
    };
    let mut to_server = Launch::server(&server, false);
    // Nothing to connect with: only the start of the attempt counts here.
    to_server.program = "/nowhere/ssh".into();
    let mut local = Launch::native("/bin/sh".into());
    local.args = vec!["-c".into(), "exec cat >/dev/null".into()];
    for (id, launch, deadline) in [("ssh:build", to_server, false), ("native", local, true)] {
        let spec = EnvSpec {
            id: id.into(),
            name: id.into(),
            launch: Some(launch),
        };
        let mut c = EnvConn::new(0, spec, Settings::default(), display((8, 17), (80, 24)));
        c.connect(&Inbox::default(), 0).expect("an attempt");
        assert_eq!(c.watchdog.is_some(), deadline, "{id}");
    }
}

/// Attach with LRU: the plan's steps go out as `terminal.attach` and `CLOSE`; frames are routed by stream.
#[test]
fn attach_routes_frames_and_detaches_overflow() {
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    sent(&rx);
    assert!(c.show(Some("t_a"), (100, 30)).is_empty());
    let frames = sent(&rx);
    let Ok(ClientMsg::Request(req)) = decode_client_msg(frames.last().expect("the attach").payload()) else {
        panic!()
    };
    assert_eq!(req.m, TERMINAL_ATTACH);
    assert_eq!(req.p, json!({"id": "t_a", "cols": 100, "rows": 30, "owner": true}));
    let updates = c.on_item(link, ok(req.id, json!({"stream": 7})), 2);
    assert!(matches!(&updates[..], [Update::Attached { terminal, stream: 7, .. }] if terminal == "t_a"));
    let data = Item::Stream {
        stream: 7,
        frame: StreamFrame::Data(b"x".to_vec()),
    };
    assert_eq!(
        c.on_item(link, data, 3),
        [Update::Stream {
            terminal: "t_a".into(),
            frame: StreamFrame::Data(b"x".to_vec())
        }]
    );
    let unknown = Item::Stream {
        stream: 9,
        frame: StreamFrame::PaintEnd,
    };
    assert!(c.on_item(link, unknown, 3).is_empty());

    for id in ["t_b", "t_c"] {
        c.show(Some(id), (100, 30));
    }
    sent(&rx);
    assert_eq!(c.show(Some("t_d"), (100, 30)), ["t_a"]);
    let frames = sent(&rx);
    let close = frames.iter().find(|f| f.kind() == Kind::Close).expect("CLOSE for t_a");
    assert_eq!(
        (close.stream(), close.parse_payload().unwrap()),
        (7, Payload::Close(None))
    );
    assert_eq!(c.stream_of("t_a"), None);

    let closed = Item::Stream {
        stream: 7,
        frame: StreamFrame::Close(Some(CloseReason::Killed)),
    };
    assert!(c.on_item(link, closed, 4).is_empty(), "already detached");
}

/// Leaving the environment (D8): every attached tab is closed and forgotten, its late frames dropped, and showing
/// it again sends a fresh `terminal.attach`, whose paint fills the new mirror.
#[test]
fn detach_all_closes_every_stream_and_the_next_show_attaches_again() {
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    for (n, id) in ["t_a", "t_b"].into_iter().enumerate() {
        c.show(Some(id), (80, 24));
        let req = methods(&sent(&rx)).last().map(|(req, _)| *req).unwrap();
        c.on_item(link, ok(req, json!({"stream": 5 + n})), 2);
    }
    assert_eq!(c.detach_all(), ["t_b", "t_a"]);
    let closed: Vec<u32> = sent(&rx)
        .iter()
        .filter(|f| f.kind() == Kind::Close)
        .map(Frame::stream)
        .collect();
    assert_eq!(closed, [6, 5]);
    assert_eq!((c.stream_of("t_a"), c.plan.attached().count()), (None, 0));
    let late = Item::Stream {
        stream: 6,
        frame: StreamFrame::Data(b"x".to_vec()),
    };
    assert!(
        c.on_item(link, late, 3).is_empty(),
        "a closed stream's frames are dropped"
    );
    c.show(Some("t_b"), (80, 24));
    assert_eq!(
        methods(&sent(&rx)).last().map(|(_, m)| m.clone()),
        Some(TERMINAL_ATTACH.to_owned())
    );
}

#[test]
fn attach_result_after_detach_closes_the_stream() {
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.show(Some("t_a"), (80, 24));
    let id = methods(&sent(&rx)).last().map(|(id, _)| *id).unwrap();
    c.plan.forget("t_a");
    assert!(c.on_item(link, ok(id, json!({"stream": 3})), 2).is_empty());
    let frames = sent(&rx);
    assert_eq!(frames.iter().map(Frame::kind).collect::<Vec<_>>(), [Kind::Close]);
}

/// Leaving the environment and coming back before the first attach is answered sends a second attach: whichever
/// reply comes first, only the latest attach's stream feeds the mirror, and the superseded one is closed.
#[test]
fn a_superseded_attach_reply_closes_its_stream() {
    for latest_first in [false, true] {
        let (mut c, rx, link) = live();
        c.show(Some("t_a"), (80, 24));
        let first = last_request(&rx).id;
        c.detach_all();
        c.show(Some("t_a"), (80, 24));
        let second = last_request(&rx).id;
        let (old, new) = (ok(first, json!({"stream": 3})), ok(second, json!({"stream": 4})));
        let (old, new) = if latest_first {
            let attached = c.on_item(link, new, 2);
            (c.on_item(link, old, 2), attached)
        } else {
            let stale = c.on_item(link, old, 2);
            (stale, c.on_item(link, new, 2))
        };
        assert!(old.is_empty(), "latest first: {latest_first}");
        assert_eq!(
            new,
            [Update::Attached {
                terminal: "t_a".into(),
                stream: 4
            }]
        );
        let closed: Vec<u32> = sent(&rx)
            .iter()
            .filter(|f| f.kind() == Kind::Close)
            .map(Frame::stream)
            .collect();
        assert_eq!(closed, [3], "latest first: {latest_first}");
        assert_eq!(c.stream_of("t_a"), Some(4));
    }
}

/// A superseded attach that failed leaves the tab to the later attach.
#[test]
fn a_superseded_attach_failure_keeps_the_later_attach() {
    let (mut c, rx, link) = live();
    c.show(Some("t_a"), (80, 24));
    let first = last_request(&rx).id;
    c.detach_all();
    c.show(Some("t_a"), (80, 24));
    let second = last_request(&rx).id;
    let refused = Item::Msg(DaemonMsg::Response(Response {
        id: first,
        reply: Reply::Err(ErrorBody::new(ErrorCode::TerminalNotFound, "gone")),
    }));
    assert!(c.on_item(link, refused, 2).is_empty());
    assert!(c.plan.is_attached("t_a"));
    assert_eq!(
        c.on_item(link, ok(second, json!({"stream": 4})), 2),
        [Update::Attached {
            terminal: "t_a".into(),
            stream: 4
        }]
    );
}

/// Nothing but `hello` goes out before the core answers it: the bridge sends what it got before the core's first
/// byte again to a replacement core, so an early `core.stop` could stop both.
#[test]
fn only_hello_goes_out_before_the_core_answers() {
    let (mut c, rx, link) = conn();
    assert!(!c.stop_core() && !c.restart_core());
    assert_eq!(methods(&sent(&rx)), [(0, "hello".to_owned())]);
    let refused = Item::Msg(DaemonMsg::Refused(zookeepr_proto::handshake::Refused {
        code: zookeepr_proto::handshake::RefusedCode::ProtoMismatch,
        have: PROTO + 1,
        build: "t".into(),
        live_terminals: 1,
        features: Vec::new(),
    }));
    c.on_item(link, refused, 1);
    assert!(c.restart_core(), "a refused connection still takes management requests");
    assert_eq!(
        methods(&sent(&rx)).last().map(|(_, m)| m.as_str()),
        Some("core.restart")
    );
    c.on_item(link, Item::Ended(String::new()), 2);
    let (tx, rx) = mpsc::channel();
    c.adopt(Wire::new(tx), 3);
    assert!(!c.stop_core(), "a new link waits for its own answer");
    assert_eq!(methods(&sent(&rx)), [(0, "hello".to_owned())]);
}

#[test]
fn requests_need_a_live_connection() {
    let (mut c, rx, link) = conn();
    sent(&rx);
    assert_eq!(c.new_terminal(None, None), None, "not welcomed yet");
    c.show(Some("t_a"), (80, 24));
    assert!(sent(&rx).is_empty(), "attach waits for the connection");
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 1);
    sent(&rx);
    assert_eq!(c.resync((80, 24)), Vec::<String>::new());
    assert_eq!(
        methods(&sent(&rx)).last().map(|(_, m)| m.clone()),
        Some(TERMINAL_ATTACH.to_owned())
    );
    let request = c.new_terminal(Some("/srv"), Some((122, 41))).expect("sent");
    let frames = sent(&rx);
    let Ok(ClientMsg::Request(req)) = decode_client_msg(frames[0].payload()) else {
        panic!()
    };
    // The terminal starts at the grid it will show in.
    assert_eq!(
        (req.m.as_str(), req.p.clone()),
        (TERMINAL_NEW, json!({"cwd": "/srv", "cols": 122, "rows": 41}))
    );
    assert_eq!(req.id, request, "the answer names the returned request");
    let updates = c.on_item(link, ok(req.id, info("t_new")), 2);
    assert_eq!(
        updates,
        [
            Update::Terminals,
            Update::TerminalCreated {
                request,
                terminal: "t_new".into()
            }
        ]
    );
    assert_eq!(c.terminals.len(), 1);
    // A refused `terminal.new` names its request too.
    let request = c.new_terminal(None, None).expect("sent");
    let frames = sent(&rx);
    let Ok(ClientMsg::Request(req)) = decode_client_msg(frames[0].payload()) else {
        panic!()
    };
    assert_eq!(req.p, json!({}), "no size before the terminal area was measured");
    let refused = DaemonMsg::Response(Response {
        id: request,
        reply: Reply::Err(zookeepr_proto::error::ErrorBody::bad_request("no shell")),
    });
    assert_eq!(
        c.on_item(link, Item::Msg(refused), 3),
        [Update::TerminalNewFailed {
            request,
            message: "no shell".into()
        }]
    );
}

#[path = "events_tests.rs"]
mod events;

/// The `notify` and `attention` events reach the UI as updates (AC-CLI-32): the daemon reports `shown:true` for an
/// attached app, so the app must not drop them.
#[test]
fn notify_and_attention_events_become_updates() {
    use zookeepr_proto::notify::{Attention, AttentionReason, Notify};
    let (mut c, _rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    let notify = Notify {
        terminal: Some("t_1".parse().unwrap()),
        title: Some("CI".into()),
        body: "build done".into(),
    };
    assert_eq!(
        c.on_item(link, event(EventBody::Notify(notify.clone())), 2),
        [Update::Notify(notify)]
    );
    let attention = Attention {
        terminal: "t_1".parse().unwrap(),
        reason: AttentionReason::Blocked,
    };
    assert_eq!(
        c.on_item(link, event(EventBody::Attention(attention.clone())), 3),
        [Update::Attention(attention)]
    );
}

/// An unconfirmed close goes unforced, and only the core's `busy` answer asks for a confirmation.
#[test]
fn an_unconfirmed_close_is_unforced_and_a_busy_answer_comes_back() {
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 2);
    c.on_item(link, ok(4, json!([info("t_1")])), 2);
    sent(&rx);
    let close = |c: &mut EnvConn, err: ErrorBody| {
        assert!(c.try_close("t_1"));
        let request = sent(&rx)
            .iter()
            .find(|f| f.kind() == Kind::Msg)
            .map(|f| decode_client_msg(f.payload()).expect("client msg"));
        let Some(ClientMsg::Request(request)) = request else {
            panic!("no request sent");
        };
        assert_eq!(request.p, json!({"id": "t_1", "force": false}));
        let reply = Item::Msg(DaemonMsg::Response(Response {
            id: request.id,
            reply: Reply::Err(err),
        }));
        c.on_item(link, reply, 3)
    };
    let guard = ErrorBody::new(ErrorCode::Busy, "no").with_hint("pass --force to close it anyway");
    assert_eq!(close(&mut c, guard), [Update::CloseRefused("t_1".into())]);
    // A core that is stopping is `busy` too: nothing works in the tab because of it.
    for code in [ErrorCode::Busy, ErrorCode::Internal] {
        let notice = Notice::new(NoticeKind::Error, "Could not close the tab: no".into());
        assert_eq!(close(&mut c, ErrorBody::new(code, "no")), [Update::Refused(notice)]);
    }
}

/// The user confirmed (or the program ended): the close is forced past the daemon's busy-agent guard.
#[test]
fn close_terminal_forces_past_the_busy_guard() {
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 2);
    c.on_item(link, ok(4, json!([info("t_1")])), 2);
    sent(&rx);
    assert!(c.close_terminal("t_1"));
    let frames = sent(&rx);
    let Some(ClientMsg::Request(request)) = frames
        .iter()
        .find(|f| f.kind() == Kind::Msg)
        .map(|f| decode_client_msg(f.payload()).expect("client msg"))
    else {
        panic!("no request sent");
    };
    assert_eq!(
        (request.m.as_str(), request.p),
        (TERMINAL_CLOSE, json!({"id": "t_1", "force": true}))
    );
}

/// AC-KEY-13: status, title and cwd upserts of a terminal and a worktree's git upsert only refresh the lists; focus
/// and selection move on `focus_requested` / `app.activate` alone.
#[test]
fn ac_key_13_upserts_only_refresh_the_lists() {
    let (mut c, _rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 2);
    c.on_item(link, ok(4, json!([info("t_1")])), 2);
    let terminal = |patch: Value| {
        let mut value = info("t_1");
        if let (Some(value), Some(patch)) = (value.as_object_mut(), patch.as_object()) {
            value.extend(patch.clone());
        }
        event(EventBody::Upsert {
            kind: RecordKind::Terminal,
            value,
        })
    };
    for patch in [
        json!({"title": "vim notes.md"}),
        json!({"cwd": "/src/app"}),
        json!({"running": false, "exit_code": 1}),
    ] {
        assert_eq!(
            c.on_item(link, terminal(patch.clone()), 3),
            [Update::Terminals],
            "{patch}"
        );
    }
    assert_eq!(
        (c.terminals[0].running, c.terminals[0].exit_code),
        (false, Some(1)),
        "the last upsert landed"
    );
    let git = json!({"id": "w_1", "project": "p_1", "env": "native", "name": "main", "path": "/w", "main": true,
                     "order": 0, "status": {"unstaged": 2, "ahead": 1}});
    let upsert = event(EventBody::Upsert {
        kind: RecordKind::Worktree,
        value: git,
    });
    assert_eq!(c.on_item(link, upsert, 3), [Update::Projects]);
}

/// A terminal that was not running and runs again under its id (an early-exit retry, a resume) is announced as
/// relaunched, once: its old stream ended with the old program, so the visible tab attaches it afresh. A fresh
/// terminal, a title change of a running one and an exit are not relaunches.
#[test]
fn a_terminal_running_again_is_relaunched() {
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 2);
    c.on_item(link, ok(4, json!([info("t_1")])), 2);
    sent(&rx);
    assert_eq!(c.show(Some("t_1"), (80, 24)), Vec::<String>::new());
    let id = methods(&sent(&rx)).last().map(|(id, _)| *id).unwrap();
    c.on_item(link, ok(id, json!({"stream": 5})), 2);
    let upsert = |patch: Value| {
        let mut value = info("t_1");
        if let (Some(value), Some(patch)) = (value.as_object_mut(), patch.as_object()) {
            value.extend(patch.clone());
        }
        event(EventBody::Upsert {
            kind: RecordKind::Terminal,
            value,
        })
    };
    let exit = Item::Stream {
        stream: 5,
        frame: StreamFrame::Close(Some(CloseReason::Exited { code: 1 })),
    };
    c.on_item(link, exit, 3);
    assert_eq!(
        c.on_item(link, upsert(json!({"running": false, "exit_code": 1})), 3),
        [Update::Terminals]
    );
    assert!(!c.plan.is_attached("t_1"), "the ended stream is forgotten");
    assert_eq!(
        c.on_item(link, upsert(json!({"running": true})), 4),
        [Update::Terminals, Update::Relaunched("t_1".into())]
    );
    assert_eq!(
        c.on_item(link, upsert(json!({"title": "vim"})), 5),
        [Update::Terminals],
        "already running"
    );
    let other = event(EventBody::Upsert {
        kind: RecordKind::Terminal,
        value: info("t_2"),
    });
    assert_eq!(
        c.on_item(link, other, 5),
        [Update::Terminals],
        "a new terminal is not a relaunch"
    );
    // Showing the tab again sends the attach the relaunch needs.
    assert!(c.show(Some("t_1"), (80, 24)).is_empty());
    assert_eq!(
        methods(&sent(&rx)).last().map(|(_, m)| m.clone()),
        Some(TERMINAL_ATTACH.to_owned())
    );
}

/// A `status` event lands on its terminal's record; one for an unknown terminal or with a malformed payload changes
/// nothing.
#[test]
fn status_events_update_the_terminal_record() {
    let (mut c, _rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 2);
    c.on_item(link, ok(4, json!([info("t_1")])), 2);
    let status = |terminal: &str, status: Value| {
        event(EventBody::Status {
            terminal: terminal.parse().unwrap(),
            status,
        })
    };
    let blocked = json!({"word": "blocked", "msg": "Allow?", "seq": 1, "since_ms": 7, "state": "blocked"});
    assert_eq!(c.on_item(link, status("t_1", blocked), 3), [Update::Terminals]);
    let view = c.terminals[0].status.as_ref().expect("the status landed");
    assert_eq!(
        (view.state, view.status.msg.as_deref(), view.status.since_ms),
        (Some(zookeepr_proto::model::Shown::Blocked), Some("Allow?"), 7)
    );
    assert!(c.on_item(link, status("t_2", json!({"state": "done"})), 3).is_empty());
    assert!(c.on_item(link, status("t_1", json!({"state": 3})), 3).is_empty());
    assert_eq!(
        c.terminals[0].status.as_ref().map(|v| v.state),
        Some(Some(zookeepr_proto::model::Shown::Blocked))
    );
}

/// M1.U14: closing a running tab reads the terminals again; the answer carries the program in front.
#[test]
fn close_check_refreshes_the_foreground_program() {
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 2);
    c.on_item(link, ok(4, json!([info("t_1")])), 2);
    assert_eq!(c.terminals[0].foreground, None);
    sent(&rx);
    assert!(c.check_close("t_1"));
    let requests = methods(&sent(&rx));
    assert_eq!(
        requests.iter().map(|(_, m)| m.as_str()).collect::<Vec<_>>(),
        [TERMINAL_LIST]
    );
    let mut busy = info("t_1");
    busy["foreground"] = json!("sleep");
    let updates = c.on_item(link, ok(requests[0].0, json!([busy])), 3);
    assert_eq!(updates, [Update::Terminals, Update::CloseChecked("t_1".into())]);
    assert_eq!(c.terminals[0].foreground.as_deref(), Some("sleep"));
}

#[test]
fn app_view_is_pushed_once_per_change() {
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    sent(&rx);
    let view = EnvView {
        visible: true,
        focused: true,
        selected_project: None,
        visible_terminal: Some("t_1".into()),
    };
    c.push_view(view.clone());
    c.push_view(view);
    let frames = sent(&rx);
    assert_eq!(
        methods(&frames).iter().map(|(_, m)| m.as_str()).collect::<Vec<_>>(),
        [APP_VIEW]
    );
    let Ok(ClientMsg::Request(req)) = decode_client_msg(frames[0].payload()) else {
        panic!()
    };
    assert_eq!(
        req.p,
        json!({"visible": true, "focused": true, "visible_terminal": "t_1"})
    );
}

#[test]
fn data_frames_carry_one_logical_input() {
    let (tx, rx) = mpsc::channel();
    let wire = Wire::new(tx);
    wire.data(5, b"\x1b[200~a\nb\x1b[201~");
    wire.credit(5, 10);
    let frames = sent(&rx);
    assert_eq!(frames.len(), 2);
    assert_eq!(
        frames[0].parse_payload().unwrap(),
        Payload::Data(b"\x1b[200~a\nb\x1b[201~")
    );
    assert_eq!(frames[1].parse_payload().unwrap(), Payload::Credit(10));
}

#[test]
fn hide_checks_programs_then_hides_and_shows_again() {
    let (mut c, rx, link) = live();
    let request = HideWorktree {
        id: "w_00000009".into(),
        name: "login-fix".into(),
        ..HideWorktree::default()
    };
    assert!(c.check_removal(&Action::HideWorktree(request.clone())));
    let req = last_request(&rx);
    assert_eq!(req.m, TERMINAL_LIST);
    assert_eq!(
        c.on_item(link, ok(req.id, json!([info("t_1")])), 2),
        [Update::Terminals, Update::RemovalChecked(Action::HideWorktree(request))]
    );
    assert_eq!(c.terminals.len(), 1, "the foreground programs are current");
    let worktree = |hidden: bool| {
        json!({"id": "w_00000009", "project": "p_00000001", "env": "native", "name": "login-fix",
               "path": "/src/z.worktrees/login-fix", "main": false, "order": 1, "hidden": hidden})
    };
    assert!(c.hide_worktree("w_00000009", "login-fix", true, true));
    let req = last_request(&rx);
    assert_eq!(
        (req.m.as_str(), req.p.clone()),
        (
            WORKTREE_HIDE,
            json!({"id": "w_00000009", "hidden": true, "force": true})
        )
    );
    assert_eq!(c.on_item(link, ok(req.id, worktree(true)), 3), [Update::Projects]);
    assert_eq!(c.worktrees().len(), 1, "kept for the new-worktree step");
    assert!(c.listed_worktrees().is_empty(), "left out of the tree and the palette");
    assert!(c.hide_worktree("w_00000009", "login-fix", false, false));
    let req = last_request(&rx);
    assert_eq!(
        c.on_item(link, ok(req.id, worktree(false)), 4),
        [Update::Projects, Update::WorktreeShown("w_00000009".into())]
    );
    assert_eq!(c.listed_worktrees().len(), 1);
    // A refusal is reported; a bad answer is logged.
    assert!(c.hide_worktree("w_00000001", "main", true, false));
    let req = last_request(&rx);
    let err = ErrorBody::new(ErrorCode::IsMainWorktree, "main");
    assert_eq!(
        c.on_item(
            link,
            Item::Msg(DaemonMsg::Response(Response {
                id: req.id,
                reply: Reply::Err(err)
            })),
            5
        ),
        [Update::WorktreeHideFailed {
            name: "main".into(),
            code: ErrorCode::IsMainWorktree,
            message: "main".into()
        }]
    );
    assert!(c.hide_worktree("w_00000009", "login-fix", true, true));
    let req = last_request(&rx);
    assert_eq!(c.on_item(link, ok(req.id, json!(null)), 6), []);
}
