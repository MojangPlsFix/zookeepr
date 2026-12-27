//! Unit tests of `core.stop`: what it ends and tells.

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
