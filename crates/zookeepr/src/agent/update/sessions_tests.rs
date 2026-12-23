use serde_json::json;

use super::*;

const H: Harness = Harness::Claude;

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
    assert_eq!(seen(H, &[]), Seen::Idle);
    assert_eq!(seen(H, &[at("a", false, true), at("b", false, true)]), Seen::Idle);
    let works = at("b", true, true);
    assert_eq!(
        seen(H, &[at("a", false, true), works.clone()]),
        Seen::Busy(vec![works.clone()])
    );
    let Seen::Stuck(error) = seen(H, &[works, at("c", false, false), at("d", true, false)]) else {
        panic!("a session would be lost");
    };
    assert_eq!(error.message, "zookeepr cannot bring back Claude Code in “c”, “d”");
}
