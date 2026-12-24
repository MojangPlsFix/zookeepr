//! What no update may do: end a session nobody was asked about or that would not come back, or run where the next core
//! would not know of it (the reviews of alpha 4).

use zookeepr_testkit::wire::RawConn;

use super::*;

fn first(inst: &Instance) -> String {
    let workspace = inst.workspace_json().unwrap();
    workspace["terminals"][0]["id"].as_str().unwrap().to_owned()
}

/// The core ends as planned and the next one is there.
#[cfg(unix)]
fn restart(inst: &Instance) {
    let before = inst.daemon();
    ok(inst, &["core", "restart"]);
    wait_for("the next core", PATIENCE, || {
        inst.try_daemon().filter(|now| !now.same_process(&before)).map(drop)
    });
}

/// A yes that arrives after the last waiting session was resumed by hand ends none.
#[test]
fn a_late_yes_ends_nothing() {
    let (inst, mut app, sessions) = asking("version 1.2.0\n", |builder| builder);
    let round = told(&mut app)[0]["round"].clone();
    ok(&inst, &["agent", "resume", "--all"]);
    all_back_once(&inst, &sessions);
    say(&mut app, KEY, "update", &round);
    assert!(told(&mut app).is_empty(), "a new update");
    assert!(updaters(&inst).is_empty());
    all_back_once(&inst, &sessions);
}

/// The question was about the lost sessions: one resumed by hand since is not ended for a yes, and the rest come back.
#[test]
fn a_session_resumed_since_the_question_is_not_ended() {
    let (inst, mut app, sessions) = asking("version 1.2.0\n", |builder| builder);
    let one = first(&inst);
    ok(&inst, &["agent", "resume", &one]);
    idle(&inst, &[(one, String::new())]);
    answer(&mut app, true);
    let failed = phase(&mut app, "failed");
    let message = failed["error"]["message"].as_str().unwrap();
    assert!(message.starts_with("Test Harness was started again in"), "{message}");
    all_back_once(&inst, &sessions);
    assert!(updaters(&inst).is_empty());
}

/// The app quits, or an agent begins to work and the app quits, between the click and the first end: nobody is there who
/// was told what is lost, so none ends, also once all are idle again.
#[test]
fn an_update_ends_nothing_once_the_app_has_quit() {
    for works in [false, true] {
        let inst = rig("version 1.2.0\n", |builder| {
            builder
                .virtual_clock()
                .bootstrap_env("ZOOKEEPR_TEST_HOLD", "agent.session_ready")
        });
        let agent = spawn(&inst, KEY);
        idle(&inst, std::slice::from_ref(&agent));
        inst.clock().advance(Duration::from_secs(60));
        let mut asks = app(&inst, Some("ask"));
        answer(&mut asks, true);
        wait_for("the first end", PATIENCE, || {
            inst.core_log().contains("agent.session_ready waits").then_some(())
        });
        if works {
            report(&inst, &agent.0, "working");
        }
        drop(asks);
        wait_for("the app gone", PATIENCE, || {
            (inst.daemon().core_status()["app_attached"] == false).then_some(())
        });
        let mut conn = RawConn::connect(inst.socket()).unwrap();
        conn.call("test.release", json!({"point": "agent.session_ready"}))
            .unwrap();
        wait_for("its end", PATIENCE, || {
            inst.core_log().contains("its sessions come back").then_some(())
        });
        if works {
            report(&inst, &agent.0, "idle");
        }
        inst.clock().advance(Duration::from_secs(60));
        let mut app = app(&inst, Some("ask"));
        let failed = phase(&mut app, "failed");
        assert_eq!(failed["error"]["message"], "the app was closed while the update waited");
        assert_eq!((states(&inst), updaters(&inst).len()), (vec![json!("running")], 0));
    }
}

/// Where the running updater cannot be noted, as in a newer build's file, none starts.
#[cfg(unix)]
#[test]
fn no_updater_runs_that_the_next_core_would_not_know() {
    let inst = plain("version 1.2.0\n");
    let agent = spawn(&inst, KEY);
    idle(&inst, std::slice::from_ref(&agent));
    let mut daemon = inst.daemon();
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
    std::fs::write(inst.state().join("agent-versions.json"), "{\"version\":999}").unwrap();
    next_core(&inst);
    let refused = inst
        .cli()
        .args(["agent", "update", "pi"])
        .run()
        .assert_err("update_failed")
        .clone();
    assert!(refused.to_string().contains("agent-versions.json"), "{refused}");
    // A killed core's successor may not know what the agent told last.
    report(&inst, &agent.0, "idle");
    ok(&inst, &["agent", "update"]);
    let mut app = app(&inst, Some("ask"));
    answer(&mut app, true);
    let failed = phase(&mut app, "failed");
    assert_eq!(failed["error"]["code"], "update_failed", "{failed}");
    assert_eq!((states(&inst), updaters(&inst).len()), (vec![json!("running")], 0));
}

/// A planned end of the core that waits for an updater left behind keeps the note of it for the next one.
#[cfg(unix)]
#[test]
fn a_planned_restart_keeps_waiting_for_the_updater_left_behind() {
    let (inst, mut asks, sessions) = asking(WAITS, |builder| builder);
    answer(&mut asks, true);
    let left = updater(&inst, 0);
    drop(asks);
    crash(&inst);
    drop(app(&inst, Some("never")));
    restart(&inst);
    let mut app = app(&inst, Some("never"));
    assert_eq!(phase(&mut app, "updating")["sessions"], 2);
    assert!(alive(&left));
    assert_eq!(started(&inst, KEY), times(&[&sessions[0], &sessions[1]], 1));
    go_on(&inst, &left);
    all_back_once(&inst, &sessions);
}

/// "Resume everything" also answers the question that would follow an updater left behind.
#[cfg(unix)]
#[test]
fn resuming_everything_leaves_no_question_for_later() {
    let (inst, mut asks, sessions) = asking("wait ctl\n", |builder| builder);
    answer(&mut asks, true);
    let left = updater(&inst, 0);
    drop(asks);
    crash(&inst);
    let mut app = app(&inst, Some("ask"));
    phase(&mut app, "updating");
    ok(&inst, &["agent", "resume", "--all"]);
    assert_eq!(started(&inst, KEY).len(), 2, "beside its updater");
    go_on(&inst, &left);
    all_back_once(&inst, &sessions);
    assert!(told(&mut app).is_empty());
}

/// An update cut short by the core's planned end leaves the harness known as outdated: the next core asks.
#[cfg(unix)]
#[test]
fn an_update_the_core_ended_is_asked_about_again() {
    let inst = plain(WAITS);
    let mut asks = app(&inst, Some("ask"));
    let agents: Vec<(String, String)> = (0..2).map(|_| spawn(&inst, KEY)).collect();
    idle(&inst, &agents);
    answer(&mut asks, true);
    updater(&inst, 0);
    drop(asks);
    restart(&inst);
    let mut app = app(&inst, Some("ask"));
    assert_eq!(phase(&mut app, "asking")["sessions"], 2);
    answer(&mut app, false);
    let sessions: Vec<String> = agents.into_iter().map(|(_, session)| session).collect();
    all_back_once(&inst, &sessions);
}
