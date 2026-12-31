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
        let at = session(&info("command", state), Some(Back::Session), false);
        assert_eq!(
            (at.busy, at.returns, at.empty, at.in_shell),
            (busy, returns, false, false),
            "{state:?}"
        );
        // One nobody has written to is ended only while it rests.
        let at = session(&info("command", state), Some(Back::Empty), false);
        assert_eq!((at.returns, at.empty), (false, returns && !busy), "{state:?}");
    }
    let gone = session(&info("command", Some("idle")), None, false);
    assert!(!gone.returns && !gone.empty, "its session would not come back");
    assert!(session(&info("shell", None), Some(Back::Session), false).in_shell);
}

#[test]
fn one_that_would_not_come_back_or_works_decides_for_all() {
    let at = |title: &str, busy, returns| RunningIn {
        terminal: "t_00000001".parse().unwrap(),
        title: title.to_owned(),
        busy,
        returns,
        empty: false,
        in_shell: false,
        limited: false,
    };
    let empty = RunningIn {
        empty: true,
        ..at("e", false, false)
    };
    assert_eq!(seen(&[], 7, &[]), Seen::Idle(7));
    let idle = [at("a", false, true), empty, at("b", false, true)];
    assert_eq!(
        seen(&idle, 7, &[]),
        Seen::Idle(7),
        "one without a session is in nobody's way"
    );
    let works = at("b", true, true);
    let busy = Seen::Busy(vec![works.clone()]);
    assert_eq!(seen(&[at("a", false, true), works.clone()], 7, &[]), busy);
    let stuck = |running: &[RunningIn]| match seen(running, 7, &[]) {
        Seen::Stuck(error) => error.message,
        other => panic!("a session would be lost: {other:?}"),
    };
    let several = [works, at("c", false, false), at("d", true, false)];
    assert_eq!(stuck(&several), "“c”, “d” have no session to come back to");
    assert_eq!(stuck(&several[..2]), "“c” has no session to come back to");
    // AC-AGENT-54: one that would have more access than now is told apart.
    let limited = |title: &str| RunningIn {
        limited: true,
        ..at(title, false, false)
    };
    let one = "the limits “x” was started with cannot be set again, so it keeps running as it is";
    assert_eq!(stuck(&[limited("x")]), one);
    assert_eq!(
        stuck(&[limited("x"), limited("y")]),
        "the limits “x”, “y” were started with cannot be set again, so they keep running as they are"
    );
    let both = format!("“c” has no session to come back to; {one}");
    assert_eq!(stuck(&[limited("x"), at("c", false, false)]), both);
    let hint = |running: &[RunningIn]| match seen(running, 7, &[]) {
        Seen::Stuck(error) => error.hint,
        _ => None,
    };
    assert_eq!(
        hint(&[limited("x")]).as_deref(),
        Some("close it, then update"),
        "no message helps"
    );
    assert_eq!(hint(&[limited("x"), at("c", false, false)]), hint(&several));
}
