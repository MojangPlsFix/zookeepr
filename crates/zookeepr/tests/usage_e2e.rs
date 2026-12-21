//! INT-14 · readings per environment (D49, D52; AC-USE-21): two daemons in separate isolated homes, each with its
//! own Claude credentials and fixture answers, serve only their own readings, read from their own
//! `<h>/providers/`, tagged with their own environment. The scripted flows of the usage service (watch, throttles,
//! holds, switches, persistence) are journey E2E-10. `sentinels` searches everything a daemon left behind for the
//! provider token, the screen content and a secret of its environment (AC-USE-22, AC-USE-23, AC-PERSIST-18,
//! AC-SHELL-22). Helpers come from `just e2e-build`.
#![cfg(feature = "test-hooks")]

#[cfg(unix)]
#[path = "usage_e2e/sentinels.rs"]
mod sentinels;

use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::usage::{CLAUDE_URL, claude_200, claude_credentials, http_calls, http_script};
use zookeepr_testkit::{Instance, TestApp};

/// An instance whose Claude answers `pct` %, refreshed once; returns it with its `events.subscribe` snapshot.
fn home(pct: f64) -> (Instance, Value, Value) {
    let inst = Instance::builder().build();
    claude_credentials(&inst);
    http_script(&inst, &json!({"claude": [claude_200(pct, 1.0)]}));
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    let (_, reply) = app.call_op("usage.refresh", json!({"provider": "claude"}));
    assert!(matches!(reply, Reply::Ok(_)), "{reply:?}");
    assert_eq!(http_calls(&inst, CLAUDE_URL), 1);
    let snapshot = TestApp::connect_as(&inst, "cli").subscribe();
    let env = inst.daemon().core_status()["env"]["id"].clone();
    (inst, snapshot, env)
}

fn claude_pct(snapshot: &Value) -> Vec<f64> {
    snapshot["usage"]
        .as_array()
        .expect("usage readings")
        .iter()
        .filter(|r| r["provider"] == "claude")
        .flat_map(|r| r["windows"].as_array().cloned().unwrap_or_default())
        .filter(|w| w["kind"] == "five_hour")
        .filter_map(|w| w["used_pct"].as_f64())
        .collect()
}

#[test]
fn two_envs_never_substitute() {
    let (a, snap_a, env_a) = home(11.0);
    let (b, snap_b, env_b) = home(77.0);
    assert_eq!(claude_pct(&snap_a), [11.0], "{snap_a}");
    assert_eq!(claude_pct(&snap_b), [77.0], "{snap_b}");
    for (snapshot, env) in [(&snap_a, &env_a), (&snap_b, &env_b)] {
        for reading in snapshot["usage"].as_array().expect("readings") {
            assert_eq!(&reading["env"], env, "a reading of another environment: {reading}");
        }
    }
    // Each daemon's credential roots are its own home's.
    for inst in [&a, &b] {
        let roots = &inst.layout().providers;
        for root in [&roots.claude, &roots.codex, &roots.copilot] {
            assert!(root.starts_with(inst.root()), "{} is outside <h>", root.display());
        }
    }
}
