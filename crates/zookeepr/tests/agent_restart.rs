//! `agent restart` against real daemons and fake harnesses (AC-RESUME-47): an agent ends and comes back in its tab with its
//! conversation and its options, one that works only when forced, one typed by hand inside its shell. Helpers come from
//! `just e2e-build`.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use serde_json::{Value, json};
use zookeepr_testkit::{Instance, PATIENCE, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

fn record(inst: &Instance, t: &str) -> Value {
    let workspace = inst.workspace_json().unwrap();
    let mut terminals = workspace["terminals"].as_array().unwrap().iter();
    terminals.find(|rec| rec["id"] == t).cloned().unwrap()
}

/// The argvs terminal `t` started its agent with, in order.
fn launches(inst: &Instance, t: &str) -> Vec<(Vec<String>, u64)> {
    let all = inst.fake().launches().into_iter();
    let here = all.filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help");
    here.map(|launch| {
        let mut argv = vec![launch["name"].as_str().unwrap().to_owned()];
        argv.extend(zookeepr_testkit::fake_harness::launch_argv(&launch));
        (argv, launch["pid"].as_u64().unwrap())
    })
    .collect()
}

#[track_caller]
fn nth(inst: &Instance, t: &str, n: usize) -> (Vec<String>, u64) {
    wait_for("the launch", PATIENCE, || launches(inst, t).get(n).cloned())
}

fn state(inst: &Instance, t: &str) -> Value {
    let agents = ok(inst, &["agent", "list"]);
    let mut agents = agents.as_array().unwrap().iter();
    // One typed by hand is listed once it reported.
    agents
        .find(|agent| agent["terminal"] == t)
        .map_or(Value::Null, |agent| agent["state"].clone())
}

#[track_caller]
fn wait_state(inst: &Instance, t: &str, want: &str) {
    wait_for(want, PATIENCE, || (state(inst, t) == want).then_some(()));
}

fn serve() -> (Instance, String) {
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"agent.zkfake\"\n");
    inst.fake().script(
        "agent.zkfake",
        "emit 7501 state=idle app=claude-code\nprint ready\nwait ctl\n",
    );
    inst.start_daemon_direct();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let cwd = dir.to_string_lossy().into_owned();
    (inst, cwd)
}

#[test]
fn an_agent_comes_back_in_its_tab_with_its_conversation_and_options() {
    let (inst, cwd) = serve();
    let spawned = ok(
        &inst,
        &[
            "agent", "spawn", "claude", "--cwd", &cwd, "--prompt", "hello", "--", "--model", "opus", "--effort", "high",
        ],
    );
    let t = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    let session = spawned["session_id"].as_str().unwrap().to_owned();
    ok(&inst, &["terminal", "new", "--cwd", &cwd]);
    ok(&inst, &["terminal", "rename", &t, "Mine"]);
    let (_, first) = nth(&inst, &t, 0);
    wait_state(&inst, &t, "idle");

    let back = ok(&inst, &["agent", "restart", &t]);
    assert_eq!(
        (&back["id"], &back["running"], &back["title"]),
        (&json!(t), &json!(true), &json!("Mine"))
    );
    let resumed = ["claude", "--resume", &session, "--model", "opus", "--effort", "high"];
    let (argv, second) = nth(&inst, &t, 1);
    assert_eq!(argv, resumed);
    assert_ne!(first, second);
    let order = ok(&inst, &["terminal", "list"]);
    assert_eq!(order[0]["id"], t.as_str(), "its place");
    // Once more: what it was resumed with holds its options too.
    wait_state(&inst, &t, "idle");
    ok(&inst, &["agent", "restart", &t]);
    assert_eq!(nth(&inst, &t, 2).0, resumed);
    assert_eq!(launches(&inst, &t).len(), 3);
}

#[test]
fn a_working_agent_is_restarted_only_when_forced() {
    let (inst, cwd) = serve();
    let spawned = ok(&inst, &["agent", "spawn", "claude", "--cwd", &cwd, "--prompt", "hello"]);
    let t = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    let (_, pid) = nth(&inst, &t, 0);
    inst.fake().ctl(pid).send("emit 7501 state=blocked app=claude-code");
    wait_state(&inst, &t, "blocked");
    inst.cli().args(["agent", "restart", &t]).run().assert_err("busy");
    assert_eq!(
        (record(&inst, &t)["state"]["type"].clone(), launches(&inst, &t).len()),
        (json!("running"), 1)
    );
    ok(&inst, &["agent", "restart", &t, "--force"]);
    let session = spawned["session_id"].as_str().unwrap();
    assert_eq!(nth(&inst, &t, 1).0, ["claude", "--resume", session]);

    let shell = ok(&inst, &["terminal", "new", "--cwd", &cwd]);
    let shell = shell["id"].as_str().unwrap();
    inst.cli()
        .args(["agent", "restart", shell])
        .run()
        .assert_err("not_an_agent");
    assert_eq!(record(&inst, shell)["state"]["type"], "running");
}

/// What runs beside it in the shell would end too, so that asks first; then both the shell and the agent are back.
#[cfg(target_os = "linux")]
#[test]
fn an_agent_typed_by_hand_comes_back_inside_its_shell() {
    const U: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";
    let (inst, cwd) = serve();
    inst.fake().script(
        "agent.zkfake",
        &format!("session hook {U}\nemit 7501 state=idle app=claude-code\nwait ctl\n"),
    );
    zookeepr_testkit::TestApp::connect(&inst).set_up_agents();
    let t = ok(&inst, &["terminal", "new", "--cwd", &cwd]);
    let t = t["id"].as_str().unwrap();
    let program = inst.path("fakebin/claude");
    let line = format!("sleep 1000 & '{}' --model opus", program.display());
    ok(&inst, &["terminal", "send", t, &line]);
    nth(&inst, t, 0);
    wait_for("the session on the record", PATIENCE, || {
        (record(&inst, t)["typed_agent"]["session_id"] == U).then_some(())
    });
    wait_state(&inst, t, "idle");
    inst.cli().args(["agent", "restart", t]).run().assert_err("busy");
    ok(&inst, &["agent", "restart", t, "--force"]);
    assert_eq!(nth(&inst, t, 1).0, ["claude", "--resume", U, "--model", "opus"]);
    assert_eq!(record(&inst, t)["kind"]["type"], "shell");
}
