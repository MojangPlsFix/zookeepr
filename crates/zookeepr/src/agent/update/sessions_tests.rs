use serde_json::json;

use super::*;

#[test]
fn an_agent_that_does_not_tell_what_it_does_is_never_ended() {
    let info = |kind: &str, state: Option<&str>| -> TerminalInfo {
        let status = state.map(|state| json!({"seq": 1, "word": "idle", "state": state}));
        serde_json::from_value(json!({
            "id": "t_00000001", "title": "api", "env": "native", "cwd": "/w", "kind": kind, "running": true,
            "harness": "claude", "persistence": "durable", "status": status
        }))
        .unwrap()
    };
    for (state, busy, returns) in [
        (Some("working"), true, true),
        (Some("blocked"), true, true),
        (Some("done"), false, true),
        (Some("idle"), false, true),
        (Some("zz_future"), false, false),
        (None, false, false),
    ] {
        let at = session(&info("command", state), true);
        assert_eq!((at.busy, at.returns, at.in_shell), (busy, returns, false), "{state:?}");
    }
    assert!(
        !session(&info("command", Some("idle")), false).returns,
        "its session would not come back"
    );
    assert!(session(&info("shell", None), true).in_shell);
}

#[test]
fn one_that_would_not_come_back_or_works_decides_for_all() {
    let at = |title: &str, busy, returns| RunningIn {
        terminal: "t_00000001".parse().unwrap(),
        title: title.to_owned(),
        busy,
        returns,
        in_shell: false,
    };
    assert_eq!(seen(&[], 7), Seen::Idle(7));
    assert_eq!(seen(&[at("a", false, true), at("b", false, true)], 7), Seen::Idle(7));
    let works = at("b", true, true);
    let busy = Seen::Busy(vec![works.clone()]);
    assert_eq!(seen(&[at("a", false, true), works.clone()], 7), busy);
    let stuck = |running: &[RunningIn]| match seen(running, 7) {
        Seen::Stuck(error) => error.message,
        other => panic!("a session would be lost: {other:?}"),
    };
    let several = [works, at("c", false, false), at("d", true, false)];
    assert_eq!(stuck(&several), "“c”, “d” have no session to come back to");
    assert_eq!(stuck(&several[..2]), "“c” has no session to come back to");
}
