//! Unit tests of `core.stop`: what it ends and tells, and one that comes too late.

use super::*;

#[test]
fn core_stop_reports_stopped_terminals() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    h.live.live_terminals = 2;
    for (params, resume, for_good, removed) in [
        (json!({}), false, false, false),
        (json!({"resume":true}), true, false, false),
        (json!({"resume":true,"for_good":true}), true, true, false),
        (json!({"removed":true}), false, true, true),
    ] {
        let (v, kind) = stop(&h.request(1, "core.stop", params), 1);
        assert_eq!(v, json!({"stopped":true,"terminals":2}));
        assert_eq!(
            kind,
            StopKind::Stop {
                resume,
                for_good,
                removed
            }
        );
    }
    assert_eq!(err(&h.request(2, "core.stop", json!(5)), 2).code, ErrorCode::BadRequest);
}

/// AC-SSH-78: a stop that the network kept too long after the last `core.status` does nothing.
#[test]
fn a_stop_that_comes_late_is_refused() {
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    let fresh = json!({"resume":true,"for_good":true,"fresh_ms":5000});
    let refused = |h: &mut Harness| err(&h.request(9, "core.stop", fresh.clone()), 9).code;
    assert_eq!(refused(&mut h), ErrorCode::Timeout, "never told");
    h.now_ms = 1_000;
    ok(&h.request(1, "core.status", json!({})), 1);
    h.now_ms = 6_001;
    assert_eq!(refused(&mut h), ErrorCode::Timeout);
    h.now_ms = 6_000;
    stop(&h.request(2, "core.stop", fresh.clone()), 2);
    h.now_ms = 90_000;
    ok(&h.request(3, "core.status", json!({})), 3);
    stop(&h.request(4, "core.stop", fresh.clone()), 4);
    h.now_ms = 990_000;
    stop(&h.request(5, "core.stop", json!({})), 5);
}
