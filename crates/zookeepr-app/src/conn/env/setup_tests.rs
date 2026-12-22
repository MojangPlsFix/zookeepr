//! The requests about the agents' setup, to a core that has it and to one of alpha 2.

use serde_json::{Value, json};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::msg::{DaemonMsg, Reply, Response};
use zookeepr_proto::setup::SetupState;

use super::super::Item;
use super::super::tests::{conn, last_request, live, ok, sent};
use super::*;

fn refused(id: u64, message: &str) -> Item {
    Item::Msg(DaemonMsg::Response(Response {
        id,
        reply: Reply::Err(ErrorBody::new(ErrorCode::Conflict, message)),
    }))
}

/// The one update of an ended call.
#[track_caller]
fn ended(updates: Vec<Update>) -> (SetupCall, Result<SetupStatus, String>) {
    match <[Update; 1]>::try_from(updates) {
        Ok([Update::Setup { call, result }]) => (call, result),
        other => panic!("{other:?}"),
    }
}

fn pi(offer: bool) -> Value {
    json!({"harnesses": [{"harness": "pi", "name": "Pi", "state": "not_installed", "action": "install",
                          "offer": offer}]})
}

#[test]
fn a_core_with_setups_is_asked_by_harness_and_its_offer_is_taken_once() {
    let (mut c, rx, link) = live();
    let features = &mut c.welcome.as_mut().unwrap().features;
    features.push(SETUP_STATUS.to_owned());
    assert_eq!(c.setup(), Known::Nothing);
    let asks = |c: &mut EnvConn, call: SetupCall| {
        assert!(c.request_setup(call), "not sent");
        let req = last_request(&rx);
        (req.id, req.m, req.p)
    };
    let (id, method, params) = asks(&mut c, SetupCall::Status);
    assert_eq!((method.as_str(), params), ("setup.status", json!({})));
    let (call, result) = ended(c.on_item(link, ok(id, pi(true)), 5));
    assert_eq!(call, SetupCall::Status);
    assert_eq!(result.unwrap().offered(), ["pi"]);
    let offers = |c: &EnvConn| match c.setup() {
        Known::Status(status) => (status.offered().len(), status.answered),
        other => panic!("{other:?}"),
    };
    assert_eq!(offers(&c), (1, false));

    // A read and a removal leave the offer; any answer to it takes it at once, before the core says so.
    let (_, method, params) = asks(&mut c, SetupCall::Remove("pi".into()));
    assert_eq!((method.as_str(), params), ("setup.remove", json!({"harness": "pi"})));
    assert_eq!(offers(&c), (1, false));
    for (call, method, params) in [
        (SetupCall::Install(None), "setup.install", json!({})),
        (
            SetupCall::Install(Some(vec!["pi".into()])),
            "setup.install",
            json!({"harnesses": ["pi"]}),
        ),
        (
            SetupCall::Answer { choose: true },
            "setup.answer",
            json!({"answer": "choose"}),
        ),
        (
            SetupCall::Answer { choose: false },
            "setup.answer",
            json!({"answer": "not_now"}),
        ),
    ] {
        let (id, _, _) = asks(&mut c, SetupCall::Status);
        c.on_item(link, ok(id, pi(true)), 6);
        assert_eq!(offers(&c), (1, false));
        let (id, m, p) = asks(&mut c, call.clone());
        assert_eq!((m.as_str(), p), (method, params));
        assert_eq!(offers(&c), (0, true), "{call:?}");
        // A refusal names the call it answers and leaves what was known.
        let end = ended(c.on_item(link, refused(id, "newer"), 7));
        assert_eq!(end, (call, Err("newer".to_owned())));
        assert_eq!(offers(&c), (0, true));
    }
    // Answered while a read is under way: that read's older news offers nothing again.
    let (read, _, _) = asks(&mut c, SetupCall::Status);
    let (answer, _, _) = asks(&mut c, SetupCall::Answer { choose: false });
    c.on_item(link, ok(read, pi(true)), 8);
    assert_eq!(offers(&c), (0, true));
    c.on_item(link, ok(answer, pi(false)), 8);
    assert_eq!(offers(&c), (0, false), "the core's own word");
    // An answer that is no status is an error, not an empty page.
    let (id, _, _) = asks(&mut c, SetupCall::Status);
    assert!(ended(c.on_item(link, ok(id, json!("nope")), 8)).1.is_err());
}

/// AC-PANEL-52
#[test]
fn an_alpha_2_core_is_asked_for_its_skill_alone() {
    let (mut c, rx, link) = live();
    assert_eq!(c.setup(), Known::SkillOnly);
    assert!(c.request_setup(SetupCall::Status));
    let req = last_request(&rx);
    assert_eq!((req.m.as_str(), &req.p), ("skill.status", &json!({})));
    let skills = json!({"targets": [{"target": "claude", "path": "/h/SKILL.md", "state": "installed"}]});
    let (_, result) = ended(c.on_item(link, ok(req.id, skills), 5));
    let rows = result.unwrap().harnesses;
    assert_eq!(
        (rows[0].harness.as_str(), rows[0].state),
        ("claude", SetupState::Installed)
    );
    // What its skill says is no status of the whole setup: nothing is offered from it.
    assert_eq!(c.setup(), Known::SkillOnly);

    assert!(c.request_setup(SetupCall::Install(Some(vec!["agents".into()]))));
    let req = last_request(&rx);
    assert_eq!(
        (req.m.as_str(), &req.p),
        ("skill.install", &json!({"target": "agents"}))
    );
    assert!(c.request_setup(SetupCall::Remove("claude".into())));
    let req = last_request(&rx);
    assert_eq!((req.m.as_str(), &req.p), ("skill.remove", &json!({"target": "claude"})));
    for unknown in [
        SetupCall::Install(None),
        SetupCall::Install(Some(vec!["claude".into(), "agents".into()])),
        SetupCall::Install(Some(vec!["codex".into()])),
        SetupCall::Remove("codex".into()),
        SetupCall::Answer { choose: true },
    ] {
        assert!(!c.request_setup(unknown.clone()), "{unknown:?}");
    }
    assert!(sent(&rx).is_empty());
}

#[test]
fn a_lost_link_ends_what_it_was_asked_and_forgets_what_it_told() {
    let (mut c, rx, link) = live();
    let features = &mut c.welcome.as_mut().unwrap().features;
    features.push(SETUP_STATUS.to_owned());
    c.request_setup(SetupCall::Status);
    let id = last_request(&rx).id;
    c.on_item(link, ok(id, pi(true)), 5);
    assert!(c.request_setup(SetupCall::Install(None)));
    let updates = c.on_item(link, Item::Ended("gone".into()), 6);
    let lost = Update::Setup {
        call: SetupCall::Install(None),
        result: Err("the connection ended".into()),
    };
    assert!(updates.contains(&lost), "{updates:?}");
    assert_eq!(c.setup(), Known::Nothing);

    // Not welcomed yet: nothing is sent.
    let (mut c, rx, _) = conn();
    sent(&rx);
    assert!(!c.request_setup(SetupCall::Status));
    assert!(sent(&rx).is_empty());
}
