//! Steps of the two-environment journeys of batch A (E2E-15, E2E-30), beside E2E-18's `env_steps`: the pseudo
//! distro listed as stopped, each environment's attachments and rail button as the app reports them, the app as each
//! daemon sees it, a daemon killed, and the reconnect that follows on the app's virtual clock.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::{AppDriver, pseudo_env};
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{Instance, Must, PATIENCE, POLL};

use crate::env_steps::{FAKE, TwoEnvs};
use crate::git_steps::ok;

/// The app of `t.a` with `t.b` as the distro `wsl:Fake`, which discovery lists as stopped (D37): its snapshot is
/// drawn, and its core connects only once a start is confirmed.
pub fn launch_stopped(t: &TwoEnvs) -> AppDriver {
    let (key, value) = pseudo_env(&[(FAKE, &t.b)]);
    let mut envs: Value = serde_json::from_str(&value).must("ZOOKEEPR_TEST_ENVS is JSON");
    envs[0]["stopped"] = json!(true);
    AppDriver::launch_env(&t.a, &[], &[(key, envs.to_string())])
}

/// Environment `env`'s entry of `$.facts.envs`.
pub fn env_facts<'a>(state: &'a Value, env: &str) -> &'a Value {
    state["facts"]["envs"]
        .as_array()
        .and_then(|envs| envs.iter().find(|e| e["id"] == env))
        .unwrap_or(&Value::Null)
}

/// The terminals environment `env` keeps attached (I5: none for an environment the window does not show).
pub fn attached(state: &Value, env: &str) -> Vec<String> {
    env_facts(state, env)["attached"]
        .as_array()
        .map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// Environment `env`'s rail button (`id`, `state`, `selected`, `badge`).
pub fn rail<'a>(state: &'a Value, env: &str) -> &'a Value {
    state["rail"]
        .as_array()
        .and_then(|r| r.iter().find(|b| b["id"] == env))
        .unwrap_or(&Value::Null)
}

/// The ids of `inst`'s terminals, from its CLI.
pub fn terminal_ids(inst: &Instance) -> Vec<String> {
    let listed = ok(inst, &["terminal", "list"]);
    let mut ids: Vec<String> = listed
        .as_array()
        .must("terminal list")
        .iter()
        .filter_map(|t| t["id"].as_str().map(str::to_owned))
        .collect();
    ids.sort();
    ids
}

/// Whether `inst`'s terminal `id` runs.
pub fn running(inst: &Instance, id: &str) -> bool {
    ok(inst, &["terminal", "list"])
        .as_array()
        .is_some_and(|ts| ts.iter().any(|t| t["id"] == id && t["running"] == true))
}

/// The ids of `inst`'s projects, from its CLI.
pub fn project_ids(inst: &Instance) -> Vec<String> {
    ok(inst, &["project", "list"])
        .as_array()
        .must("project list")
        .iter()
        .filter_map(|p| p["id"].as_str().map(str::to_owned))
        .collect()
}

/// The app as `inst`'s daemon sees it: `status.app` (`null` with no app attached), and `core.status.app_attached`.
pub fn daemon_app(inst: &Instance) -> (Value, Value) {
    let mut conn = RawConn::connect_as(inst.socket(), "cli").must("status connection");
    let status = match conn.call("status", json!({})).must("status") {
        zookeepr_proto::msg::Reply::Ok(v) => v,
        other => panic!("status: {other:?}"),
    };
    (
        status.get("app").cloned().unwrap_or(Value::Null),
        status["core"]["app_attached"].clone(),
    )
}

/// `kill -9` of `inst`'s daemon; returns once it is gone.
pub fn kill_core(inst: &Instance) {
    let mut daemon = inst.daemon();
    daemon.kill9();
    // How fast SIGKILL takes effect is the OS's, not under test.
    daemon.wait_exit(PATIENCE);
}

/// Queries until `holds`, advancing the app's virtual clock by a second each time it does not (E2E.md §2.8), and
/// returns that state. After a core goes away the app's immediate reconnect can reach the dying core's listener and
/// end with no `welcome`; its backed-off retry runs on that clock, which only moves when a journey advances it.
#[track_caller]
pub fn advance_until(app: &mut AppDriver, what: &str, holds: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let state = app.query();
        if holds(&state) {
            return state;
        }
        assert!(Instant::now() < deadline, "{what}: last state {state:#}");
        app.advance(Duration::from_secs(1));
        std::thread::sleep(POLL);
    }
}
