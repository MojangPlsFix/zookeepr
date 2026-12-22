//! A spawned agent the user quits leaves its tab to a login shell (Agent decisions 2026-12-21, retest 5, AC-AGENT-49): exit 0
//! turns the agent terminal into a shell terminal in its start cwd, with no harness and no status, and no record ever
//! shows the exit 0 that would close the tab; a crash or a non-zero exit keeps the exited agent and its actions (D41,
//! AC-STATE-16). On Linux and Windows alike. Helpers come from `just e2e-build`.
#![cfg(feature = "test-hooks")]

use std::time::Duration;

use serde_json::Value;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

fn record(inst: &Instance, t: &str) -> Value {
    inst.workspace_json().unwrap()["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == t)
        .cloned()
        .unwrap_or_else(|| panic!("no record {t}"))
}

fn listed(inst: &Instance, t: &str) -> Value {
    ok(inst, &["terminal", "list"])
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == t)
        .cloned()
        .unwrap_or_else(|| panic!("{t} is not listed"))
}

/// A claude agent in `<h>/src/w` holding until told otherwise, once launched: (terminal, its cwd, the fake's pid).
fn spawn_claude(inst: &Instance) -> (String, String, u64) {
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let cwd = dir.to_string_lossy().into_owned();
    let r = ok(inst, &["agent", "spawn", "claude", "--cwd", &cwd]);
    let t = r["terminal"]["id"].as_str().unwrap().to_owned();
    let launch = wait_for("the launch", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t.as_str() && l["mode"] != "help")
    });
    (t, cwd, launch["pid"].as_u64().unwrap())
}

fn instance() -> Instance {
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script(
        "hold.zkfake",
        "print ready\nemit 7501 state=idle app=claude-code\nwait ctl\n",
    );
    inst.start_daemon_direct();
    inst
}

/// The `upsert` events of terminal `t` so far.
fn upserts(app: &TestApp, t: &str) -> Vec<Value> {
    app.events
        .iter()
        .map(|e| serde_json::to_value(e).unwrap())
        .filter(|e| e["ev"] == "upsert" && e["value"]["id"] == t)
        .map(|e| e["value"].clone())
        .collect()
}

#[test]
fn an_agent_quit_with_0_drops_to_a_shell_in_its_tab() {
    // AC-AGENT-49
    let inst = instance();
    let (t, cwd, pid) = spawn_claude(&inst);
    wait_for("the agent's status", PATIENCE, || {
        (listed(&inst, &t)["status"]["word"] == "idle").then_some(())
    });
    let mut app = TestApp::connect(inst.home());
    app.subscribe();
    inst.fake().ctl(pid).send("exit 0");
    let shell = wait_for("the shell in the agent's tab", PATIENCE, || {
        let listed = listed(&inst, &t);
        (listed["running"] == true && listed["kind"] == "shell").then_some(listed)
    });
    assert_eq!(shell["harness"], Value::Null, "{shell}");
    assert_eq!(shell["status"]["word"], Value::Null, "{shell}");
    let cwd_path = std::path::Path::new(shell["cwd"].as_str().expect("shell cwd"));
    assert_eq!(cwd_path, std::path::Path::new(&cwd));
    let rec = record(&inst, &t);
    assert_eq!(rec["kind"]["type"], "shell", "{rec}");
    assert_eq!(rec["state"]["type"], "running", "{rec}");
    let agents = ok(&inst, &["agent", "list"]);
    assert!(
        !agents
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["terminal"] == t.as_str()),
        "{agents}"
    );
    app.drain_for(Duration::from_millis(50));
    let shown = upserts(&app, &t);
    assert!(
        shown.iter().any(|u| u["kind"] == "shell"),
        "the subscriber saw no upsert of the shell: {shown:?}"
    );
    assert!(
        !shown.iter().any(|u| u["running"] == false && u["exit_code"] == 0),
        "an exit 0 would close the tab: {shown:?}"
    );
}

#[test]
fn an_agent_that_fails_keeps_its_exited_tab() {
    // AC-AGENT-49, AC-STATE-16
    let inst = instance();
    let (t, _, pid) = spawn_claude(&inst);
    inst.fake().ctl(pid).send("exit 3");
    let ended = wait_for("the exit", PATIENCE, || {
        let listed = listed(&inst, &t);
        (listed["running"] == false).then_some(listed)
    });
    assert_eq!(ended["exit_code"], 3, "{ended}");
    assert_eq!(ended["harness"], "claude", "{ended}");
    let rec = record(&inst, &t);
    assert_eq!(rec["kind"]["type"], "agent", "{rec}");
    assert_eq!(rec["state"], serde_json::json!({"type": "exited", "code": 3}));
}
