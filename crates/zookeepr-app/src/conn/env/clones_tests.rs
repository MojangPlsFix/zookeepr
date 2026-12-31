//! One environment's clones, over a wire that a test answers.

use std::sync::mpsc::{Receiver, channel};

use serde_json::json;
use zookeepr_proto::error::Busy;
use zookeepr_proto::handshake::Persistence;
use zookeepr_proto::msg::{
    ClientMsg, CoreEvent, DaemonMsg, EVENTS_SUBSCRIBE, EventBody, Reply, Request, Response, decode_client_msg,
};

use super::*;
use crate::conn::env::tests::{event, last_request, live, ok, op, op_done, sent, welcome};
use crate::conn::{Item, Wire};
use crate::vm::upgrade::Upgrade;

const ZOO: &str = "https://github.com/ada/zoo";

fn refusal(id: u64, err: ErrorBody) -> Item {
    let reply = Reply::Err(err);
    Item::Msg(DaemonMsg::Response(Response { id, reply }))
}

fn requests(rx: &Receiver<Vec<u8>>) -> Vec<Request> {
    let messages = sent(rx).into_iter().map(|frame| decode_client_msg(frame.payload()));
    let requests = messages.filter_map(|message| match message {
        Ok(ClientMsg::Request(request)) => Some(request),
        _ => None,
    });
    requests.collect()
}

/// The link ends and a new one is subscribed with `snapshot`: its number, its wire and what the snapshot brought.
fn link_again(c: &mut EnvConn, snapshot: Value) -> (u64, Receiver<Vec<u8>>, Vec<Update>) {
    c.end_link(2);
    assert!(c.clones().is_empty(), "nobody knows how far it is");
    let (tx, rx) = channel();
    let link = c.adopt(Wire::new(tx), 3);
    let mut item = welcome(Persistence::Durable);
    if let Item::Msg(DaemonMsg::Welcome(welcome)) = &mut item {
        welcome.features.push(PROJECT_CLONE.to_owned());
    }
    c.on_item(link, item, 3);
    let asked = requests(&rx).into_iter().find(|r| r.m == EVENTS_SUBSCRIBE);
    let updates = c.on_item(link, ok(asked.expect("subscribed").id, snapshot), 3);
    (link, rx, updates)
}

fn cloning_core() -> (EnvConn, Receiver<Vec<u8>>, u64) {
    let (mut c, rx, link) = live();
    c.welcome.as_mut().unwrap().features.push(PROJECT_CLONE.to_owned());
    (c, rx, link)
}

fn question() -> ClonePlan {
    ClonePlan {
        address: ZOO.into(),
        path: "~/src".into(),
    }
}

fn state(bits: u32, error: Option<ErrorBody>) -> CloneState {
    let clone = json!({"op": OpId::from_u32(bits), "name": "zoo", "address": ZOO, "path": "/src/zoo", "error": error});
    serde_json::from_value(clone).expect("a clone")
}

fn core(clones: &[CloneState]) -> CoreEvent {
    let core = json!({"safe_mode": false, "resuming": [], "persistence": "durable", "warnings": [], "clones": clones});
    serde_json::from_value(core).expect("a core event")
}

fn project() -> Value {
    json!({"id": "p_00000001", "env": "native", "name": "zoo", "root": "/src/zoo", "kind": "git", "order": 0,
        "cloned": true})
}

fn failure(message: &str) -> Update {
    Update::CloneFailed(Failed {
        address: ZOO.into(),
        name: "zoo".into(),
        folder: None,
        message: message.into(),
    })
}

fn added(updates: &[Update]) -> bool {
    updates.contains(&Update::ProjectAdded("p_00000001".into()))
}

#[test]
fn the_plan_names_the_folder_as_the_user_reads_it() {
    let (mut c, rx, link) = cloning_core();
    assert_eq!(c.plan_clone(&question()), Ok(()));
    let asked = last_request(&rx);
    assert_eq!(
        (asked.m.as_str(), asked.p),
        (PROJECT_CLONE_PLAN, json!({"address": ZOO, "path": "~/src"}))
    );
    let plan = json!({"address": ZOO, "name": "zoo", "path": "/home/u/src/zoo", "exists": true});
    let planned = Answer::Ok(Planned {
        address: ZOO.into(),
        name: "zoo".into(),
        path: "/home/u/src/zoo".into(),
        shown: "~/src/zoo".into(),
        exists: true,
    });
    let answer = |answer| Update::ClonePlanned {
        question: question(),
        answer,
    };
    assert_eq!(c.on_item(link, ok(asked.id, plan), 1), [answer(planned)]);
    c.plan_clone(&question()).expect("asked");
    let refused = refusal(last_request(&rx).id, ErrorBody::bad_request("no"));
    assert_eq!(c.on_item(link, refused, 1), [answer(Err("no".into()))]);
}

#[test]
fn an_older_core_is_asked_nothing() {
    let (mut c, rx, _link) = live();
    assert_eq!(c.cannot_clone(), Some(older_core(false)));
    assert_eq!(c.plan_clone(&question()), Err(older_core(false)));
    c.upgrade = Upgrade::Pending(Busy {
        live_terminals: 1,
        pending: 0,
    });
    assert_eq!(c.cannot_clone(), Some(older_core(true)));
    assert_eq!(c.plan_clone(&question()), Err(older_core(true)));
    assert!(!c.clone_repository(ZOO, "zoo", "/src", "/src/zoo"));
    assert!(sent(&rx).is_empty());
}

#[test]
fn a_clone_ends_as_an_added_project() {
    let (mut c, rx, link) = cloning_core();
    assert!(c.clone_repository(ZOO, "zoo", "/src", "/src/zoo"));
    let asked = last_request(&rx);
    assert_eq!(asked.p, json!({"address": ZOO, "path": "/src/zoo", "focus": false}));
    c.on_item(link, op(asked.id, 7), 1);
    let told = |clones: &[CloneState]| event(EventBody::Core(core(clones)));
    assert_eq!(c.on_item(link, told(&[state(7, None)]), 1), [Update::Clones]);
    assert_eq!(c.on_item(link, told(&[state(7, None)]), 1), [], "nothing new");
    assert!(c.cancel_clone(&c.clones()[0].op.clone()));
    let cancel = last_request(&rx);
    assert_eq!(
        (cancel.m.as_str(), cancel.p),
        (PROJECT_CLONE_CANCEL, json!({"op": OpId::from_u32(7)}))
    );
    assert!(added(&c.on_item(link, op_done(7, OpOutcome::Ok(project())), 1)));
}

#[test]
fn only_a_cancel_says_nothing() {
    for (detail, updates) in [(Some(CANCELLED), vec![]), (None, vec![failure("no access")])] {
        let (mut c, rx, link) = cloning_core();
        c.clone_repository(ZOO, "zoo", "/src", "/src/zoo");
        c.on_item(link, op(last_request(&rx).id, 7), 1);
        let mut err = ErrorBody::bad_request("no access");
        err.detail = detail.map(str::to_owned);
        assert_eq!(c.on_item(link, op_done(7, OpOutcome::Err(err)), 1), updates);
    }
}

/// The link breaks and comes back while the core clones on.
#[test]
fn a_new_link_waits_for_the_clones_that_run() {
    let (mut c, rx, link) = cloning_core();
    c.clone_repository(ZOO, "zoo", "/src", "/src/zoo");
    c.on_item(link, op(last_request(&rx).id, 7), 1);
    c.on_item(link, event(EventBody::Core(core(&[state(7, None)]))), 1);
    let broken = ErrorBody::bad_request("the disk is full");
    let snapshot = json!({"seq": 0, "core": core(&[state(7, None), state(8, Some(broken))])});
    let (link, rx, updates) = link_again(&mut c, snapshot);
    assert!(updates.contains(&failure("the disk is full")), "{updates:?}");
    let ops: Vec<&str> = c.clones().iter().map(|clone| clone.op.as_str()).collect();
    assert_eq!(ops, [OpId::from_u32(7).as_str()], "one that failed is no bar");
    assert!(requests(&rx).iter().all(|r| r.m != OP_RESULT), "it is there");
    assert!(added(&c.on_item(link, op_done(7, OpOutcome::Ok(project())), 1)));
}

/// It ended meanwhile, or the core did.
#[test]
fn a_clone_that_is_gone_is_asked_about() {
    let done = json!({"state": "done", "result": {"ok": project()}});
    let refused = json!({"state": "done", "result": {"err": ErrorBody::bad_request("no access")}});
    let unknown = failure("The core ended while it cloned zoo.");
    for (answer, end) in [
        (Some(done), None),
        (Some(refused), Some(failure("no access"))),
        (None, Some(unknown)),
    ] {
        let (mut c, rx, link) = cloning_core();
        c.clone_repository(ZOO, "zoo", "/src", "/src/zoo");
        c.on_item(link, op(last_request(&rx).id, 7), 1);
        let (link, rx, _) = link_again(&mut c, json!({"seq": 0, "core": core(&[])}));
        let ask = requests(&rx).into_iter().find(|r| r.m == OP_RESULT).expect("op.result");
        assert_eq!(ask.p, json!({"op": OpId::from_u32(7)}));
        let reply = match answer {
            Some(answer) => ok(ask.id, answer),
            None => refusal(ask.id, ErrorBody::bad_request("no such operation")),
        };
        let updates = c.on_item(link, reply, 1);
        match end {
            None => assert!(added(&updates)),
            Some(end) => assert_eq!(updates, [end]),
        }
    }
}

/// AC-STATE-31: a link that ends before the core told how it ended says nothing about the core: the next one asks again.
#[test]
fn a_clone_is_asked_about_until_the_core_tells() {
    let (mut c, rx, link) = cloning_core();
    c.clone_repository(ZOO, "zoo", "/src", "/src/zoo");
    c.on_item(link, op(last_request(&rx).id, 7), 1);
    let quiet = json!({"seq": 0, "core": core(&[])});
    link_again(&mut c, quiet.clone());
    let ended = c.end_link(4);
    assert!(
        !ended.iter().any(|update| matches!(update, Update::CloneFailed(_))),
        "{ended:?}"
    );
    let (link, rx, _) = link_again(&mut c, quiet);
    let ask = requests(&rx).into_iter().find(|r| r.m == OP_RESULT).expect("op.result");
    assert_eq!(ask.p, json!({"op": OpId::from_u32(7)}));
    let done = json!({"state": "done", "result": {"ok": project()}});
    assert!(added(&c.on_item(link, ok(ask.id, done), 5)));
}

/// The step that opens again is the one the fault is about.
#[test]
fn a_folder_at_fault_is_kept_as_it_was_typed() {
    let full = || ErrorBody::bad_request("the disk is full").with_detail(FOLDER);
    let at = |folder: &str| {
        Update::CloneFailed(Failed {
            address: ZOO.into(),
            name: "zoo".into(),
            folder: Some(folder.into()),
            message: "the disk is full".into(),
        })
    };
    let (mut c, rx, link) = cloning_core();
    c.clone_repository(ZOO, "zoo", "~/src/", "/home/u/src/zoo");
    c.on_item(link, op(last_request(&rx).id, 7), 1);
    let ended = c.on_item(link, op_done(7, OpOutcome::Err(full())), 1);
    assert_eq!(ended, [at("~/src/")]);
    // Another window's: where it was to go.
    let snapshot = json!({"seq": 0, "core": core(&[state(8, Some(full()))])});
    let (_, _, updates) = link_again(&mut c, snapshot);
    assert!(updates.contains(&at("/src/zoo")), "{updates:?}");
}

#[test]
fn a_failed_clone_is_offered_once() {
    let (mut c, _rx, _link) = cloning_core();
    let failed = Failed::lost(ZOO.into(), "zoo".into());
    c.clone_again(failed.clone());
    assert_eq!(c.failed_to_repeat(), Some(failed.clone()));
    assert_eq!(c.failed_to_repeat(), None);
    c.clone_again(failed);
    c.clone_repository(ZOO, "zoo", "/src", "/src/zoo");
    assert_eq!(c.failed_to_repeat(), None, "it is cloned again");
}
