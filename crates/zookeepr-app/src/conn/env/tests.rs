use std::sync::mpsc::{self, Receiver};

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::frame::{Decoder, Frame, Kind, Origin, Payload};
use zookeepr_proto::handshake::{EnvInfo, EnvKind, PROTO, Persistence};
use zookeepr_proto::msg::{
    ClientMsg, DISPLAY_SET, DaemonMsg, Event, EventBody, RecordKind, Reply, Response, decode_client_msg,
};

use super::*;
use crate::vm::conn_state::{CONNECT_TIMEOUT_MS, Phase};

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

fn welcome(persistence: Persistence) -> Item {
    Item::Msg(DaemonMsg::Welcome(Box::new(Welcome {
        proto: PROTO,
        build: "t".into(),
        pid: 42,
        started_ms: 1,
        env: EnvInfo {
            id: "native".into(),
            kind: EnvKind::Native,
            home: "/home/u".into(),
            shell: "/bin/sh".into(),
            uid: Some(1000),
        },
        ghostty: "1.1.0".into(),
        features: Vec::new(),
        harnesses: Vec::new(),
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

#[test]
fn events_update_tabs_projects_and_banners() {
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(Persistence::Durable), 1);
    c.on_item(link, ok(3, json!({"seq": 0})), 2);
    c.on_item(link, ok(4, json!([info("t_1"), info("t_2")])), 2);
    assert_eq!(c.terminals.len(), 2);
    c.on_item(
        link,
        event(EventBody::Upsert {
            kind: RecordKind::Terminal,
            value: info("t_3"),
        }),
        3,
    );
    c.on_item(
        link,
        event(EventBody::Remove {
            kind: RecordKind::Terminal,
            id: "t_1".into(),
        }),
        3,
    );
    let ids: Vec<&str> = c.terminals.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["t_2", "t_3"]);

    let project = |id: &str, order: u64| json!({"env": "native", "id": id, "name": id, "root": format!("/{id}"), "kind": "git", "order": order});
    let worktree = |id: &str, project: &str, order: u64| {
        json!({"id": id, "project": project, "env": "native", "name": id, "path": format!("/{id}"),
               "main": order == 0, "order": order})
    };
    c.on_item(link, ok(5, json!([project("p_b", 1), project("p_a", 0)])), 4);
    let ids = |c: &EnvConn| {
        c.projects()
            .iter()
            .map(|p| p.project.id.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&c), ["p_a", "p_b"]);
    // The worktrees of every project follow the project list, in project order then worktree order.
    let list = methods(&sent(&rx)).last().cloned().unwrap();
    assert_eq!(list.1, WORKTREE_LIST);
    let listed = json!([
        worktree("w_b0", "p_b", 0),
        worktree("w_a1", "p_a", 1),
        worktree("w_a0", "p_a", 0)
    ]);
    assert_eq!(c.on_item(link, ok(list.0, listed), 4), [Update::Projects]);
    let wts = |c: &EnvConn| {
        c.worktrees()
            .iter()
            .map(|w| w.id.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(wts(&c), ["w_a0", "w_a1", "w_b0"]);
    let upsert = |value| {
        event(EventBody::Upsert {
            kind: RecordKind::Worktree,
            value,
        })
    };
    assert_eq!(
        c.on_item(link, upsert(worktree("w_b1", "p_b", 1)), 4),
        [Update::Projects]
    );
    assert_eq!(
        c.on_item(link, upsert(worktree("w_a1", "p_a", 2)), 4),
        [Update::Projects]
    );
    assert_eq!(c.on_item(link, upsert(json!({"id": "bad"})), 4), []);
    assert_eq!(wts(&c), ["w_a0", "w_a1", "w_b0", "w_b1"]);
    assert_eq!(c.worktrees()[1].order, 2);
    let remove = |kind, id: &str| event(EventBody::Remove { kind, id: id.into() });
    assert_eq!(
        c.on_item(link, remove(RecordKind::Worktree, "w_a1"), 4),
        [Update::Projects]
    );
    assert_eq!(wts(&c), ["w_a0", "w_b0", "w_b1"]);
    // A project's order change re-sorts its worktrees with it.
    c.on_item(
        link,
        event(EventBody::Upsert {
            kind: RecordKind::Project,
            value: project("p_a", 2),
        }),
        4,
    );
    assert_eq!(ids(&c), ["p_b", "p_a"]);
    assert_eq!(wts(&c), ["w_b0", "w_b1", "w_a0"]);
    c.on_item(link, remove(RecordKind::Project, "p_a"), 4);
    assert_eq!(ids(&c), ["p_b"]);
    assert_eq!(wts(&c), ["w_b0", "w_b1"]);

    // `project.add` lists the new project's worktrees, replacing only that project's.
    assert!(c.add_project("/p_c"));
    let add = methods(&sent(&rx)).last().map(|(id, _)| *id).unwrap();
    assert_eq!(
        c.on_item(link, ok(add, project("p_c", 3)), 4),
        [Update::Projects, Update::ProjectAdded("p_c".into())]
    );
    let (list, method) = methods(&sent(&rx)).last().cloned().unwrap();
    assert_eq!(method, WORKTREE_LIST);
    c.on_item(link, ok(list, json!([worktree("w_c0", "p_c", 0)])), 4);
    assert_eq!(wts(&c), ["w_b0", "w_b1", "w_c0"]);

    assert!(c.add_project("/srv/x"));
    let id = methods(&sent(&rx)).last().map(|(id, _)| *id).unwrap();
    let err = Item::Msg(DaemonMsg::Response(Response {
        id,
        reply: Reply::Err(zookeepr_proto::error::ErrorBody::bad_request("nope")),
    }));
    assert_eq!(
        c.on_item(link, err, 5),
        [Update::ProjectAddFailed {
            path: "/srv/x".into(),
            message: "nope".into()
        }]
    );

    // No repository: added again as a plain folder; a second refusal is shown.
    let last_add = |rx: &Receiver<Vec<u8>>| {
        let frames = sent(rx);
        let Ok(ClientMsg::Request(req)) = decode_client_msg(frames.last().unwrap().payload()) else {
            panic!("a request")
        };
        assert_eq!(req.m, "project.add");
        (req.id, req.p)
    };
    let refuse = |id, code| {
        Item::Msg(DaemonMsg::Response(Response {
            id,
            reply: Reply::Err(zookeepr_proto::error::ErrorBody::new(code, "no")),
        }))
    };
    // A bare repository or `.git` directory is refused, never added as a folder.
    assert!(c.add_project("/srv/app.git"));
    let (id, _) = last_add(&rx);
    let bare = Item::Msg(DaemonMsg::Response(Response {
        id,
        reply: Reply::Err(
            zookeepr_proto::error::ErrorBody::new(ErrorCode::NotARepo, "bare")
                .with_detail(zookeepr_proto::error::NO_WORK_TREE),
        ),
    }));
    assert_eq!(
        c.on_item(link, bare, 5),
        [Update::ProjectAddFailed {
            path: "/srv/app.git".into(),
            message: "bare".into()
        }]
    );
    assert!(sent(&rx).is_empty(), "no folder retry");

    assert!(c.add_project("/srv/notes"));
    let (id, p) = last_add(&rx);
    assert_eq!(p, json!({"path": "/srv/notes", "folder": false}));
    assert!(c.on_item(link, refuse(id, ErrorCode::NotARepo), 5).is_empty());
    let (id, p) = last_add(&rx);
    assert_eq!(p, json!({"path": "/srv/notes", "folder": true}));
    assert_eq!(
        c.on_item(link, refuse(id, ErrorCode::NotARepo), 5),
        [Update::ProjectAddFailed {
            path: "/srv/notes".into(),
            message: "no".into()
        }]
    );

    let core = zookeepr_proto::msg::CoreEvent {
        safe_mode: false,
        resuming: Vec::new(),
        persistence: Persistence::Degraded,
        warnings: Vec::new(),
    };
    c.on_item(link, event(EventBody::Core(core)), 6);
    assert_eq!(c.state.banner(6, "Linux").map(|b| b.key()), Some("degraded"));
    let activate = event(EventBody::AppActivate(Activate::default()));
    assert_eq!(c.on_item(link, activate, 7), [Update::Activate(Activate::default())]);
}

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

/// The app asked the user already (or the tab was idle): its close is forced past the daemon's busy-agent guard.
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
        checked: false,
    };
    assert!(c.check_hide(&request));
    let req = last_request(&rx);
    assert_eq!(req.m, TERMINAL_LIST);
    assert_eq!(
        c.on_item(link, ok(req.id, json!([info("t_1")])), 2),
        [Update::Terminals, Update::HideChecked(request.clone())]
    );
    assert_eq!(c.terminals.len(), 1, "the foreground programs are current");
    let worktree = |hidden: bool| {
        json!({"id": "w_00000009", "project": "p_00000001", "env": "native", "name": "login-fix",
               "path": "/src/z.worktrees/login-fix", "main": false, "order": 1, "hidden": hidden})
    };
    assert!(c.hide_worktree("w_00000009", "login-fix", true));
    let req = last_request(&rx);
    assert_eq!(
        (req.m.as_str(), req.p.clone()),
        (WORKTREE_HIDE, json!({"id": "w_00000009", "hidden": true}))
    );
    assert_eq!(c.on_item(link, ok(req.id, worktree(true)), 3), [Update::Projects]);
    assert_eq!(c.worktrees().len(), 1, "kept for the new-worktree step");
    assert!(c.listed_worktrees().is_empty(), "left out of the tree and the palette");
    assert!(c.hide_worktree("w_00000009", "login-fix", false));
    let req = last_request(&rx);
    assert_eq!(
        c.on_item(link, ok(req.id, worktree(false)), 4),
        [Update::Projects, Update::WorktreeShown("w_00000009".into())]
    );
    assert_eq!(c.listed_worktrees().len(), 1);
    // A refusal is reported; a bad answer is logged.
    assert!(c.hide_worktree("w_00000001", "main", true));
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
    assert!(c.hide_worktree("w_00000009", "login-fix", true));
    let req = last_request(&rx);
    assert!(matches!(
        &c.on_item(link, ok(req.id, json!(null)), 6)[..],
        [Update::Failed(_)]
    ));
}
