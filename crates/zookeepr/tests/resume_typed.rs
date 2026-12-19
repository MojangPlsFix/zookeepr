//! Auto-resume of an agent typed by hand into a shell tab, against real daemons (D41 amended 2026-12-18,
//! AC-RESUME-27): the fake `claude` records its session the way Claude Code does
//! (`<h>/providers/claude/sessions/<pid>.json`), and after a loss (the core and its PTY holder killed) the resumed shell runs
//! `claude --resume U`; once the agent has exited, the shell comes back alone. Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use serde_json::{Value, json};
use zookeepr_testkit::{Instance, PATIENCE, wait_for};

const U: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";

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
        .unwrap()
}

fn running(inst: &Instance, t: &str) -> bool {
    listed(inst, t)["running"] == true
}

/// The fake's launches from terminal `t`, in order (`--help` runs aside).
fn launches(inst: &Instance, t: &str) -> Vec<Value> {
    inst.fake()
        .launches()
        .into_iter()
        .filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
        .collect()
}

/// A loss the terminals do not survive (the core and its PTY holder killed, as in a reboot), then a fresh core.
fn lose(inst: &Instance) {
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
}

fn argv(launch: &Value) -> Vec<String> {
    let mut argv = vec![launch["name"].as_str().unwrap().to_owned()];
    argv.extend(zookeepr_testkit::fake_harness::launch_argv(launch));
    argv
}

#[test]
fn hand_typed_claude_resumes_inside_its_shell() {
    // AC-RESUME-27
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan(
        "[default]\nscript = \"hold.zkfake\"\n[[launch]]\nharness = \"claude\"\nargv = []\nscript = \"typed.zkfake\"\n",
    );
    inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
    inst.fake().script(
        "typed.zkfake",
        &format!("session report {U}\nemit 7501 state=working app=claude-code\nwait ctl\n"),
    );
    inst.start_daemon_direct();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let cwd = dir.to_string_lossy().into_owned();
    let t = ok(&inst, &["terminal", "new", "--cwd", &cwd])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let claude = inst.path("fakebin/claude");
    ok(&inst, &["terminal", "send", &t, claude.to_str().unwrap()]);
    wait_for("the typed claude", PATIENCE, || launches(&inst, &t).first().cloned());
    let typed = json!({"harness": "claude", "session_id": U});
    wait_for("the session on the record", PATIENCE, || {
        (record(&inst, &t)["typed_agent"] == typed).then_some(())
    });

    lose(&inst);
    let resumed = wait_for("the resume inside the shell", PATIENCE, || {
        launches(&inst, &t).get(1).cloned()
    });
    assert_eq!(argv(&resumed), ["claude", "--resume", U]);
    assert_eq!(resumed["cwd"], cwd);
    wait_for("the shell running", PATIENCE, || running(&inst, &t).then_some(()));
    let rec = record(&inst, &t);
    assert_eq!(
        (&rec["kind"]["type"], &rec["typed_agent"]),
        (&json!("shell"), &typed),
        "{rec}"
    );
    assert_eq!(listed(&inst, &t)["harness"], "claude");

    // Quitting the agent returns to the shell, which forgets it.
    inst.fake().ctl(resumed["pid"].as_u64().unwrap()).send("exit 0");
    wait_for("the agent forgotten", PATIENCE, || {
        record(&inst, &t).get("typed_agent").is_none().then_some(())
    });
    assert!(running(&inst, &t));
    lose(&inst);
    wait_for("the shell back", PATIENCE, || running(&inst, &t).then_some(()));
    assert_eq!(listed(&inst, &t)["harness"], Value::Null);
    assert_eq!(launches(&inst, &t).len(), 2, "an exited agent is not resumed");
}
