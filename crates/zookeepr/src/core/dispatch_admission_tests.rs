//! What admitting each request does (D11): launches and mutations are pending work, an accepted stop closes
//! admission, everything else reserves nothing.

use super::*;

/// The admission of request `m` with `p`, which must have been decoded (not answered at once).
fn admission(h: &mut Harness, m: &str, p: Value) -> Admission {
    let action = h.request(1, m, p);
    assert!(!matches!(action, Action::Send(_)), "{m} was answered: {action:?}");
    action.admission()
}

#[test]
fn launches_and_mutations_are_pending_work() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    for (m, p) in [
        ("terminal.new", json!({})),
        ("agent.spawn", json!({"harness":"claude"})),
        ("terminal.resume", json!({"id":"t_9f2c1a00"})),
        ("agent.restart", json!({"id":"t_9f2c1a00"})),
        ("core.resume_all", json!({})),
        ("core.linger", json!({})),
        ("project.add", json!({"path":"/srv/repo"})),
        ("project.remove", json!({"id":"p_1"})),
        ("project.update", json!({"id":"app","order":2})),
        ("project.rename", json!({"id":"app"})),
        ("worktree.update", json!({"id":"w_0000000a","order":1})),
        ("worktree.rename", json!({"id":"w_1","name":"X"})),
        ("worktree.move", json!({"id":"w_1","group":"none"})),
        ("worktree.hide", json!({"id":"w_1"})),
        ("group.create", json!({"project":"app","name":"G"})),
        ("group.rename", json!({"project":"app","group":"G","name":"H"})),
        ("group.remove", json!({"project":"app","group":"G"})),
        ("worktree.create", json!({"name":"feat/x"})),
        ("worktree.remove", json!({"id":"w_1"})),
        ("skill.install", json!({})),
        ("skill.remove", json!({})),
        ("agent.update", json!({"all":true})),
        ("setup.install", json!({})),
        ("setup.remove", json!({"harness":"claude"})),
        ("setup.answer", json!({"answer":"not_now"})),
    ] {
        assert_eq!(admission(&mut h, m, p), Admission::Work, "{m}");
    }
}

#[test]
fn reads_and_lookups_reserve_nothing() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    let t = json!({"id":"t_9f2c1a00"});
    for (m, p) in [
        ("terminal.list", json!({})),
        ("terminal.read", t.clone()),
        ("terminal.kill", t.clone()),
        ("terminal.close", t.clone()),
        ("terminal.send", json!({"id":"t_9f2c1a00","text":"hi"})),
        ("agent.output", t),
        ("project.list", json!({})),
        ("worktree.list", json!({})),
        ("worktree.current", json!({})),
        ("worktree.branches", json!({"project":"app"})),
        ("skill.status", json!({})),
        ("agent.versions", json!({})),
        ("setup.status", json!({})),
        ("op.result", json!({"op":"op_3f1a"})),
        ("events.subscribe", json!({})),
    ] {
        assert_eq!(admission(&mut h, m, p), Admission::None, "{m}");
    }
    // An answer, including a refused stop, reserves nothing either.
    h.live.live_terminals = 1;
    assert_eq!(h.request(2, "core.status", json!({})).admission(), Admission::None);
    let refused = h.request(3, "core.restart", json!({"if_idle":true}));
    assert_eq!(err(&refused, 3).code, ErrorCode::Busy);
    assert_eq!(refused.admission(), Admission::None);
}

#[test]
fn an_accepted_stop_closes_admission() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    for (m, p) in [
        ("core.stop", json!({})),
        ("core.restart", json!({"if_idle":true})),
        ("core.restart", json!({"if_idle":false})),
    ] {
        assert_eq!(admission(&mut h, m, p), Admission::Close, "{m}");
    }
}
