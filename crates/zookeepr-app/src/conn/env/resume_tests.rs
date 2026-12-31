//! The resume UI's side of one environment's connection (M3.U5, M3.U7): safe mode, the terminals waiting to
//! resume, `core.status`'s harnesses and the requests the resume and launch actions send.

use std::sync::mpsc::{self, Receiver};

use serde_json::json;
use zookeepr_proto::frame::{Decoder, Frame, Origin};
use zookeepr_proto::handshake::{EnvInfo, EnvKind, PROTO, Persistence};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::{
    ClientMsg, CoreEvent, DaemonMsg, Event, EventBody, Reply, Request, Response, decode_client_msg,
};

use super::*;
use crate::vm::resume::{bar, resuming};

fn conn() -> (EnvConn, Receiver<Vec<u8>>, u64) {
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

fn welcome(safe_mode: bool, harnesses: &[&str]) -> Item {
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
        harnesses: harnesses.iter().map(|h| (*h).to_owned()).collect(),
        harness_descriptors: Vec::new(),
        safe_mode,
        live_terminals: 0,
        persistence: Persistence::Durable,
        warnings: Vec::new(),
    })))
}

fn ok(id: u64, value: Value) -> Item {
    Item::Msg(DaemonMsg::Response(Response {
        id,
        reply: Reply::Ok(value),
    }))
}

fn core(safe_mode: bool, resuming: &[&str]) -> Item {
    Item::Msg(DaemonMsg::Event(Event {
        seq: 1,
        body: EventBody::Core(CoreEvent {
            safe_mode,
            resuming: resuming.iter().map(|t| t.parse().expect("terminal id")).collect(),
            persistence: Persistence::Durable,
            warnings: Vec::new(),
            updates: Vec::new(),
            clones: Vec::new(),
        }),
    }))
}

/// The requests sent so far.
fn requests(rx: &Receiver<Vec<u8>>) -> Vec<Request> {
    let mut dec = Decoder::new(Origin::Client);
    for bytes in rx.try_iter() {
        dec.feed(&bytes);
    }
    let mut out = Vec::new();
    while let Ok(Some(frame)) = dec.next_frame() {
        let frame: Frame = frame;
        if let Ok(ClientMsg::Request(r)) = decode_client_msg(frame.payload()) {
            out.push(r);
        }
    }
    out
}

fn record(id: &str, state: Value) -> Value {
    json!({"id": id, "title": "codex", "env": "native", "cwd": "/w", "worktree": "/w", "kind": "command",
           "harness": "codex", "running": false, "persistence": "durable", "state": state})
}

/// A welcomed, subscribed connection with `records` listed; the frames so far are drained.
fn live(records: Vec<Value>) -> (EnvConn, Receiver<Vec<u8>>, u64) {
    let (mut c, rx, link) = conn();
    c.on_item(link, welcome(false, &["codex"]), 1);
    let listed = requests(&rx);
    let list = listed.iter().find(|r| r.m == "terminal.list");
    assert!(list.is_none(), "the list follows the subscription: {listed:?}");
    c.on_item(link, ok(3, json!({"seq": 0})), 1);
    let list = requests(&rx)
        .into_iter()
        .find(|r| r.m == "terminal.list")
        .expect("terminal.list");
    c.on_item(link, ok(list.id, json!(records)), 1);
    (c, rx, link)
}

/// AC-STATE-14: a welcome or a `core` event in safe mode shows the banner with `Resume all`; leaving it clears it.
#[test]
fn ac_state_14_safe_mode_banner_follows_the_core() {
    let (mut c, _rx, link) = conn();
    c.on_item(link, welcome(true, &[]), 5);
    let banner = c.state.banner(5, "Linux").expect("banner");
    assert_eq!(
        (banner.key(), banner.text().as_str()),
        ("safe_mode", "Core crashed repeatedly.")
    );
    assert_eq!(banner.actions(), ["Resume all"]);
    c.on_item(link, core(false, &[]), 6);
    assert_eq!(c.state.banner(6, "Linux"), None);
    c.on_item(link, core(true, &[]), 7);
    assert_eq!(c.state.banner(7, "Linux").map(|b| b.key()), Some("safe_mode"));
}

/// `Resume all` sends `core.resume_all`, then reads the terminals again.
#[test]
fn resume_all_sends_core_resume_all_then_lists() {
    let (mut c, rx, link) = live(Vec::new());
    assert!(c.resume_all());
    let sent = requests(&rx);
    assert_eq!(
        sent.iter().map(|r| r.m.as_str()).collect::<Vec<_>>(),
        ["core.resume_all"]
    );
    c.on_item(link, ok(sent[0].id, json!({"resumed": ["t_00000001"]})), 9);
    assert_eq!(
        requests(&rx).iter().map(|r| r.m.as_str()).collect::<Vec<_>>(),
        ["terminal.list"]
    );
}

/// AC-STAT-08: a terminal the core says waits to resume reads `pending` at once, and its records are read again
/// when the set moves; one that left it takes what the list says.
#[test]
fn ac_stat_08_terminals_waiting_to_resume_are_marked() {
    let lost = json!({"type": "lost"});
    let (mut c, rx, link) = live(vec![record("t_00000001", lost.clone()), record("t_00000002", lost)]);
    assert!(c.terminals.iter().all(|t| !resuming(t.state.as_ref())));
    let updates = c.on_item(link, core(false, &["t_00000001"]), 10);
    assert!(updates.contains(&Update::Terminals), "{updates:?}");
    let states: Vec<bool> = c.terminals.iter().map(|t| resuming(t.state.as_ref())).collect();
    assert_eq!(states, [true, false]);
    assert!(bar(&c.terminals[0]).is_none(), "a resuming tab has no bar");
    let sent = requests(&rx);
    assert_eq!(sent.iter().map(|r| r.m.as_str()).collect::<Vec<_>>(), ["terminal.list"]);
    // The same set again asks for nothing.
    assert!(
        c.on_item(link, core(false, &["t_00000001"]), 11)
            .iter()
            .all(|u| *u != Update::Terminals)
    );
    assert!(requests(&rx).is_empty());
    // The resume failed: the list says so, the marker does not stay.
    c.on_item(link, core(false, &[]), 12);
    let list = requests(&rx).pop().expect("terminal.list");
    let failed = json!({"type": "stopped", "reason": "resume_failed"});
    c.on_item(
        link,
        ok(
            list.id,
            json!([
                record("t_00000001", failed),
                record("t_00000002", json!({"type": "lost"}))
            ]),
        ),
        12,
    );
    let bar = bar(&c.terminals[0]).expect("a bar");
    assert_eq!(bar.text, "Could not resume.");
}

/// AC-TABS-21: `core.status` replaces the harnesses the chooser lists.
#[test]
fn core_status_refreshes_the_harnesses() {
    let (mut c, rx, link) = live(Vec::new());
    assert_eq!(c.harnesses(), ["codex"]);
    assert!(c.core_status());
    let sent = requests(&rx);
    assert_eq!(sent.iter().map(|r| r.m.as_str()).collect::<Vec<_>>(), ["core.status"]);
    let status = json!({"running": true, "build": "t", "proto": PROTO, "pid": 1, "started_ms": 1,
        "env": {"id": "native", "kind": "native", "home": "/h", "shell": "/bin/sh", "uid": 1},
        "start_class": "clean", "safe_mode": true, "live_terminals": 0, "persistence": "durable",
        "app_attached": true, "harnesses": ["claude", "pi"]});
    let updates = c.on_item(link, ok(sent[0].id, status), 3);
    assert!(updates.contains(&Update::Harnesses));
    assert_eq!(c.harnesses(), ["claude", "pi"]);
    // The status may be older than the last `core` event, which said the core left safe mode.
    assert_eq!(c.state.banner(7, "Linux").map(|b| b.key()), None);
}

/// The requests of Resume and of a new agent tab.
#[test]
fn resume_and_spawn_requests() {
    let (mut c, rx, _link) = live(Vec::new());
    assert!(c.resume_terminal("t_00000001"));
    assert!(c.spawn_agent("claude", Some(Place::Worktree("w_00000002"))).is_some());
    assert!(c.spawn_agent("pi", Some(Place::Cwd("/srv/x"))).is_some());
    assert!(c.spawn_agent("omp", None).is_some());
    let sent: Vec<(String, Value)> = requests(&rx).into_iter().map(|r| (r.m, r.p)).collect();
    assert_eq!(
        sent,
        [
            ("terminal.resume".to_owned(), json!({"id": "t_00000001"})),
            (
                "agent.spawn".to_owned(),
                json!({"harness": "claude", "worktree": "w_00000002", "focus": false})
            ),
            (
                "agent.spawn".to_owned(),
                json!({"harness": "pi", "cwd": "/srv/x", "focus": false})
            ),
            ("agent.spawn".to_owned(), json!({"harness": "omp", "focus": false})),
        ]
    );
    let _ = TerminalId::from_u32(1);
}

/// An `agent.spawn` answer names its request: the new terminal lists and is created for it; a refusal (or a
/// reply that is no spawn result) is a failure for it, so the app's pending tab and any tab it replaces stay put.
#[test]
fn a_spawn_answer_names_its_request() {
    let (mut c, rx, link) = live(vec![record(
        "t_00000001",
        json!({"type": "stopped", "reason": "resume_failed"}),
    )]);
    let request = c.spawn_agent("codex", None).expect("sent");
    let sent = requests(&rx);
    assert_eq!(sent[0].id, request);
    let spawned = json!({
        "terminal": {"id": "t_00000002", "title": "codex", "env": "native", "cwd": "/w", "worktree": "/w",
                     "kind": "command", "harness": "codex", "running": true, "persistence": "durable"},
        "harness": "codex", "prompt": "none", "focused": false, "persistence": "durable",
    });
    assert_eq!(
        c.on_item(link, ok(request, spawned), 2),
        [
            Update::Terminals,
            Update::TerminalCreated {
                request,
                terminal: "t_00000002".into()
            }
        ]
    );
    assert_eq!(c.terminals.len(), 2);
    let request = c.spawn_agent("codex", None).expect("sent");
    let refused = DaemonMsg::Response(Response {
        id: request,
        reply: Reply::Err(zookeepr_proto::error::ErrorBody::bad_request("harness missing")),
    });
    assert_eq!(
        c.on_item(link, Item::Msg(refused), 3),
        [Update::TerminalNewFailed {
            request,
            message: "harness missing".into()
        }]
    );
    let request = c.spawn_agent("codex", None).expect("sent");
    let updates = c.on_item(link, ok(request, json!({"nope": 1})), 4);
    assert!(matches!(updates[..], [Update::TerminalNewFailed { request: r, .. }] if r == request));
}

/// A shown tab may have no terminal in the core: right after a loss, or when its program ended before the core started
/// again. Its record says so, not an error; what else keeps a terminal from showing is told.
#[test]
fn a_tab_without_a_terminal_is_no_error() {
    let ended = json!({"type": "stopped", "reason": "user"});
    let running = json!({"type": "running"});
    for (state, waiting, code, told) in [
        (&running, &["t_00000001"][..], ErrorCode::TerminalNotFound, 0),
        // The cached record of the last run, before the core's list.
        (&running, &[][..], ErrorCode::TerminalNotFound, 0),
        (&ended, &[][..], ErrorCode::TerminalNotFound, 0),
        (&running, &[][..], ErrorCode::Internal, 1),
    ] {
        let (mut c, rx, link) = live(vec![record("t_00000001", state.clone())]);
        c.on_item(link, core(false, waiting), 1);
        requests(&rx);
        c.show(Some("t_00000001"), (80, 24), |_| false);
        let attach = requests(&rx).pop().expect("an attach");
        assert_eq!(attach.m, TERMINAL_ATTACH);
        let refused = Item::Msg(DaemonMsg::Response(Response {
            id: attach.id,
            reply: Reply::Err(zookeepr_proto::error::ErrorBody::new(code, "no terminal")),
        }));
        assert_eq!(c.on_item(link, refused, 2).len(), told, "{state} {waiting:?} {code:?}");
        assert!(!c.plan.is_attached("t_00000001"));
    }
}
