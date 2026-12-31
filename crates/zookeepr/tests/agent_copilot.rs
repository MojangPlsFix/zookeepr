//! Copilot against a real core with the fake one (AC-AGENT-58, AC-RESUME-48): what of it no other harness has. The rest is its
//! rows in `resume_typed.rs`, `agent_restart.rs` and `user_line/agents.rs`, and its unit tests in
//! `agent/harness/copilot.rs`. Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use serde_json::{Value, json};
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

const KEY: &str = "copilot";
const OTHER: &str = "550e8400-e29b-41d4-a716-446655440000";

fn instance() -> (Instance, String) {
    let inst = Instance::builder().fake_harnesses(&[KEY]).build();
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script("hold.zkfake", "wait ctl\n");
    let dir = inst.path("src/w");
    let cwd = dir.to_string_lossy().into_owned();
    (inst, cwd)
}

/// The `n`th launch in terminal `t`, by the fake's own record.
fn launch(inst: &Instance, t: &str, n: usize) -> Value {
    wait_for("the launch", PATIENCE, || {
        let of = |l: &Value| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t;
        inst.fake().launches().into_iter().filter(of).nth(n - 1)
    })
}

/// AC-AGENT-58: it gets a session of zookeepr's and its prompt as an option, and nothing that allows it more; its own reports
/// are its state, without the setup.
#[test]
fn it_starts_with_its_session_and_reports_itself() {
    let (inst, cwd) = instance();
    inst.start_daemon_direct();
    inst.add_folder(&inst.path("src/w"));
    let cli = inst
        .cli()
        .args(["agent", "spawn", KEY, "--cwd", &cwd, "--prompt=--yolo x"]);
    let spawned = cli.run().assert_ok().clone();
    let (t, id) = (&spawned["terminal"]["id"], &spawned["session_id"]);
    let (t, id) = (t.as_str().unwrap(), id.as_str().unwrap());
    let started = launch(&inst, t, 1);
    assert_eq!(started["argv"], json!(["--session-id", id, "--interactive=--yolo x"]));
    let fake = inst.fake().ctl(started["pid"].as_u64().unwrap());
    for (report, word) in [
        ("state=working app=copilot", "working"),
        ("state=blocked app=copilot kind=permission msg=Allow", "blocked"),
        ("state=done app=copilot", "done"),
    ] {
        fake.send(&format!("emit 7501 {report}"));
        wait_for(word, PATIENCE, || {
            let agents = inst.cli().args(["agent", "list"]).run().assert_ok().clone();
            let of = |agent: &&Value| agent["terminal"] == t;
            let row = agents.as_array()?.iter().find(of)?.clone();
            (row["state"] == word).then_some(())
        });
    }
}

/// AC-RESUME-48: after `/new` its tab comes back with the session it shows, which the hook tells.
#[test]
fn it_comes_back_with_the_session_it_shows() {
    let (inst, cwd) = instance();
    let mut daemon = inst.start_daemon_direct();
    inst.add_folder(&inst.path("src/w"));
    let cli = inst.cli().args(["agent", "spawn", KEY, "--cwd", &cwd]);
    let spawned = cli.run().assert_ok().clone();
    let t = spawned["terminal"]["id"].as_str().unwrap();
    let pid = launch(&inst, t, 1)["pid"].as_u64().unwrap();
    let mut app = TestApp::connect(&inst);
    app.set_up_agents();
    inst.fake().ctl(pid).send(&format!("session hook {OTHER}"));
    wait_for("the session on the record", PATIENCE, || {
        let workspace = inst.workspace_json()?;
        let mut records = workspace["terminals"].as_array()?.iter();
        let record = records.find(|r| r["id"] == t)?;
        (record["typed_agent"]["session_id"] == OTHER).then_some(())
    });
    app.ok("core.stop", json!({"resume": true}));
    daemon.wait_exit(PATIENCE);
    let _daemon = inst.start_daemon_direct();
    assert_eq!(launch(&inst, t, 2)["argv"], json!(["--session-id", OTHER]));
}
