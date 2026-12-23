use serde_json::json;

use super::*;

const H: Harness = Harness::Claude;
const U: &str = "0b5e2c1a-3f4d-4e6b-8a7c-9d0e1f2a3b4c";

fn info(kind: &str, state: Option<&str>) -> TerminalInfo {
    let status = state.map(|state| json!({"seq": 1, "word": "idle", "state": state}));
    serde_json::from_value(json!({
        "id": "t_00000001", "title": "api", "env": "native", "cwd": "/w", "kind": kind, "running": true,
        "harness": "claude", "persistence": "durable", "status": status
    }))
    .unwrap()
}

fn rec(kind: serde_json::Value, typed: serde_json::Value) -> TerminalRec {
    serde_json::from_value(json!({
        "id": "t_00000001", "worktree": "/w", "kind": kind, "argv": [], "start_cwd": "/w", "size": [80, 24],
        "state": {"type": "running"}, "created_by": {"type": "app"}, "typed_agent": typed
    }))
    .unwrap()
}

fn agent(harness: &str, session: &str) -> TerminalRec {
    rec(
        json!({"type": "agent", "harness": harness, "session_id": session}),
        json!(null),
    )
}

fn shell(harness: &str, path: Option<&str>) -> TerminalRec {
    let typed = json!({"harness": harness, "session_id": U, "path": path, "seq": 1, "resumed": true});
    rec(json!({"type": "shell"}), typed)
}

#[test]
fn only_a_session_a_loss_would_bring_back_may_end() {
    let there = |path: &str| path == "/s/there.jsonl";
    let plain = rec(json!({"type": "shell"}), json!(null));
    let other = Told::Resumes(Some(Harness::Omp));
    for (rec, told, want, case) in [
        (agent("claude", U), Told::Nothing, true, "a spawned one"),
        (agent("claude", ""), Told::Nothing, false, "no session known"),
        (agent("claude", "--dangerous"), Told::Nothing, false, "no session id"),
        (agent("codex", U), Told::Nothing, false, "another harness's"),
        (
            shell("claude", None),
            Told::Nothing,
            true,
            "a typed one, resumed a moment ago",
        ),
        (
            shell("claude", Some("/s/there.jsonl")),
            Told::Nothing,
            true,
            "its file is there",
        ),
        (
            shell("claude", Some("/s/gone.jsonl")),
            Told::Nothing,
            false,
            "its file is gone",
        ),
        (shell("pi", None), Told::Nothing, false, "another harness's session"),
        (plain.clone(), Told::Nothing, false, "typed, and told nothing"),
        (plain, Told::Resumes(Some(H)), true, "typed, and told its command"),
        (shell("claude", None), other, false, "another program would come back"),
        (
            agent("claude", U),
            Told::Resumes(None),
            false,
            "an unknown program would",
        ),
        (
            rec(json!({"type": "command", "argv": ["claude"]}), json!(null)),
            Told::Nothing,
            false,
            "a command",
        ),
    ] {
        let at = session(H, &info("shell", Some("idle")), Some(&rec), told, &there);
        assert_eq!(at.returns, want, "{case}");
    }
    assert!(
        !session(H, &info("shell", Some("idle")), None, Told::Nothing, &there).returns,
        "no record"
    );
}

#[test]
fn an_agent_that_does_not_tell_what_it_does_is_never_ended() {
    let rec = agent("claude", U);
    let at = |kind, state| session(H, &info(kind, state), Some(&rec), Told::Nothing, &|_| true);
    for (state, busy, returns) in [
        (Some("working"), true, true),
        (Some("blocked"), true, true),
        (Some("done"), false, true),
        (Some("idle"), false, true),
        (Some("zz_future"), false, false),
        (None, false, false),
    ] {
        let at = at("command", state);
        assert_eq!((at.busy, at.returns, at.in_shell), (busy, returns, false), "{state:?}");
    }
    assert!(at("shell", None).in_shell);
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
