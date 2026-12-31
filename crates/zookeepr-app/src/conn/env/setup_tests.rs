//! The requests about the agents' setup, to a core that has it and to one of alpha 2.

use serde_json::{Value, json};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::msg::{ClientMsg, DaemonMsg, Reply, Response, Settings, decode_client_msg};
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
        Ok(
            [
                Update::Setup {
                    call,
                    result,
                    void: false,
                },
            ],
        ) => (call, result),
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

/// A read that failed is told apart from one still on its way, until another one succeeds; what was read before stays
/// when a later one fails. A failed install says nothing of what is there.
#[test]
fn a_core_that_cannot_tell_its_setup_is_known_to() {
    let (mut c, rx, link) = live();
    let features = &mut c.welcome.as_mut().unwrap().features;
    features.push(SETUP_STATUS.to_owned());
    assert!(c.request_setup(SetupCall::Install(None)));
    c.on_item(link, refused(last_request(&rx).id, "disk full"), 5);
    assert_eq!(c.setup(), Known::Nothing);
    let read = |c: &mut EnvConn, answer: fn(u64) -> Item| {
        assert!(c.request_setup(SetupCall::Status));
        c.on_item(link, answer(last_request(&rx).id), 5);
    };
    read(&mut c, |id| refused(id, "disk full"));
    assert_eq!(c.setup(), Known::Failed);
    read(&mut c, |id| ok(id, pi(true)));
    assert!(matches!(c.setup(), Known::Status(_)));
    read(&mut c, |id| ok(id, json!("nope")));
    assert!(matches!(c.setup(), Known::Status(_)));
}

/// AC-PANEL-35, AC-PANEL-48: whether the hooks belong to a setup is the config's: a changed `harness_hooks` reads the
/// setup again after the core got it, any other setting does not.
#[test]
fn a_changed_hook_setting_reads_the_setup_again() {
    let (mut c, rx, _) = live();
    let pushed = |c: &mut EnvConn, settings: &Settings| -> Vec<String> {
        c.push_settings(settings.clone());
        let frames = sent(&rx);
        let method = |f: &zookeepr_proto::frame::Frame| match decode_client_msg(f.payload()) {
            Ok(ClientMsg::Request(r)) => r.m,
            other => panic!("{other:?}"),
        };
        frames.iter().map(method).collect()
    };
    let mut settings = Settings::default();
    settings.resume.harness_hooks = false;
    assert_eq!(pushed(&mut c, &settings), ["core.settings"], "an alpha 2 core");
    c.welcome.as_mut().unwrap().features.push(SETUP_STATUS.to_owned());
    settings.scrollback.lines += 1;
    assert_eq!(pushed(&mut c, &settings), ["core.settings"]);
    settings.resume.harness_hooks = true;
    assert_eq!(pushed(&mut c, &settings), ["core.settings", "setup.status"]);
    // Which setting the core had is unknown while the app had none of the user's.
    c.settings = None;
    assert_eq!(pushed(&mut c, &settings), ["core.settings", "setup.status"]);
}

/// AC-PANEL-48: what was told under another `harness_hooks` is over the moment it changes, and an answer still on its way
/// tells only that its call ended; what is asked after the change counts.
#[test]
fn a_changed_hook_setting_voids_what_was_told_and_what_is_on_its_way() {
    let (mut c, rx, link) = live();
    c.welcome.as_mut().unwrap().features.push(SETUP_STATUS.to_owned());
    let asks = |c: &mut EnvConn, call: SetupCall| {
        assert!(c.request_setup(call));
        last_request(&rx).id
    };
    let told = |updates: Vec<Update>| match <[Update; 1]>::try_from(updates) {
        Ok([Update::Setup { call, void, .. }]) => (call, void),
        other => panic!("{other:?}"),
    };
    let read = asks(&mut c, SetupCall::Status);
    c.on_item(link, ok(read, pi(true)), 5);
    let mut settings = Settings::default();
    settings.agents.check_updates = false;
    assert!(!c.push_settings(settings.clone()));
    assert!(matches!(c.setup(), Known::Status(_)), "another setting");

    let read = asks(&mut c, SetupCall::Status);
    let install = asks(&mut c, SetupCall::Install(None));
    settings.resume.harness_hooks = false;
    assert!(c.push_settings(settings));
    let again = last_request(&rx);
    assert_eq!(again.m, "setup.status");
    assert_eq!(c.setup(), Known::Nothing);
    assert_eq!(told(c.on_item(link, ok(read, pi(true)), 6)), (SetupCall::Status, true));
    let ended = c.on_item(link, refused(install, "disk full"), 6);
    assert_eq!(told(ended), (SetupCall::Install(None), true));
    assert_eq!(c.setup(), Known::Nothing);
    assert_eq!(
        told(c.on_item(link, ok(again.id, pi(true)), 7)),
        (SetupCall::Status, false)
    );
    assert!(matches!(c.setup(), Known::Status(_)));
}

/// AC-PANEL-52: the skill alone does not depend on the hooks, so nothing an alpha 2 core tells is void.
#[test]
fn a_changed_hook_setting_leaves_an_alpha_2_core_alone() {
    let (mut c, rx, link) = live();
    assert!(c.request_setup(SetupCall::Status));
    let read = last_request(&rx).id;
    let mut settings = Settings::default();
    settings.resume.harness_hooks = false;
    assert!(!c.push_settings(settings));
    let (call, _) = ended(c.on_item(link, ok(read, json!({"targets": []})), 5));
    assert_eq!(call, SetupCall::Status);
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
        void: false,
    };
    assert!(updates.contains(&lost), "{updates:?}");
    assert_eq!(c.setup(), Known::Nothing);

    // Not welcomed yet: nothing is sent.
    let (mut c, rx, _) = conn();
    sent(&rx);
    assert!(!c.request_setup(SetupCall::Status));
    assert!(sent(&rx).is_empty());
}

/// AC-TABS-25: a list from before the core knew the `PATH` counts for nothing, also when it comes last.
#[test]
fn the_harnesses_are_known_once_the_core_looked_for_their_setup() {
    let (mut c, rx, link) = live();
    assert!(c.harnesses_known(), "an older core says nothing of it");
    let features = &mut c.welcome.as_mut().unwrap().features;
    features.push(SETUP_STATUS.to_owned());
    assert!(!c.harnesses_known());
    assert!(c.core_status());
    let early = last_request(&rx).id;
    assert!(c.request_setup(SetupCall::Status));
    let setup = last_request(&rx).id;
    c.on_item(link, ok(setup, pi(true)), 5);
    let asked = last_request(&rx);
    assert_eq!(asked.m, "core.status");
    c.on_item(link, ok(early, json!({})), 6);
    assert!(!c.harnesses_known());
    c.on_item(link, ok(asked.id, json!({})), 7);
    assert!(c.harnesses_known());
    assert!(c.request_setup(SetupCall::Status));
    let again = last_request(&rx).id;
    sent(&rx);
    c.on_item(link, ok(again, pi(true)), 8);
    assert!(sent(&rx).is_empty(), "asked once a connection");
    c.on_item(link, Item::Ended("gone".into()), 9);
    assert!(!c.harnesses_known());
}
