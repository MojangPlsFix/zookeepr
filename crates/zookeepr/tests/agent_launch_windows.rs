//! Windows harness resolution and prompt limits of `agent.spawn` (INT-10; M3.A4, M3.A6, D40): a real `.exe`
//! before a shim (AC-AGENT-36), the node entry point behind an npm shim (AC-AGENT-37), an opaque shim's prompt
//! limits failing closed (AC-AGENT-38) and a long prompt through a real `.exe` (AC-AGENT-39). The fakes are
//! `zk-fake-harness` copies; helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", windows))]

use std::fs;

use serde_json::Value;
use zookeepr_testkit::{Instance, PATIENCE, wait_for};

fn instance(names: &[&str]) -> Instance {
    Instance::builder().fake_harnesses(names).build()
}

#[track_caller]
fn spawn(inst: &Instance, args: &[&str]) -> Value {
    inst.cli()
        .args(["agent", "spawn"])
        .args(args.iter().copied())
        .run()
        .assert_ok()
        .clone()
}

fn launch_of(inst: &Instance, result: &Value) -> Value {
    let t = result["terminal"]["id"].as_str().unwrap().to_owned();
    wait_for(&format!("the fake launch of {t}"), PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t.as_str())
    })
}

fn args(launch: &Value) -> Vec<String> {
    serde_json::from_value(launch["argv"].clone()).unwrap()
}

fn daemon_pid(inst: &Instance) -> u64 {
    inst.cli().args(["core", "status"]).run().assert_ok()["pid"]
        .as_u64()
        .unwrap()
}

fn cwd(inst: &Instance) -> String {
    let dir = inst.path("src/w");
    fs::create_dir_all(&dir).unwrap();
    dir.to_string_lossy().into_owned()
}

fn terminal_ids(inst: &Instance) -> Vec<Value> {
    let list = inst.cli().args(["terminal", "list"]).run().assert_ok().clone();
    list.as_array().unwrap().iter().map(|t| t["id"].clone()).collect()
}

#[test]
fn prefers_real_exe_over_shim() {
    let inst = instance(&["claude"]);
    inst.fake().npm_shim("claude");
    inst.start_daemon_direct();
    let dir = cwd(&inst);
    let r = spawn(&inst, &["claude", "--cwd", &dir, "--prompt", "fix it"]);
    let launch = launch_of(&inst, &r);
    assert_eq!(launch["name"], "claude");
    assert!(launch["node_entry"].is_null(), "{launch}");
    // No `cmd.exe` between: the harness is the daemon's direct child.
    assert_eq!(launch["ppid"].as_u64(), Some(daemon_pid(&inst)));
    let session = r["session_id"].as_str().unwrap();
    assert_eq!(args(&launch), ["--session-id", session, "fix it"]);
}

#[test]
fn npm_shim_resolves_node_entry() {
    let inst = instance(&[]);
    let fake = inst.fake();
    fake.npm_shim("claude");
    inst.start_daemon_direct();
    let dir = cwd(&inst);
    let r = spawn(&inst, &["claude", "--cwd", &dir, "--prompt", "fix it"]);
    let launch = launch_of(&inst, &r);
    let entry = fake.npm_entry_path("claude").to_string_lossy().replace('/', "\\");
    assert_eq!(launch["node_entry"].as_str().map(|e| e.replace('/', "\\")), Some(entry));
    assert_eq!(launch["ppid"].as_u64(), Some(daemon_pid(&inst)));
    let session = r["session_id"].as_str().unwrap();
    assert_eq!(args(&launch), ["--session-id", session, "fix it"]);
}

#[test]
fn shim_prompt_limits_fail_closed() {
    let inst = instance(&[]);
    // An opaque shim: a batch file running a copy of the fake under another name (the fake must sit in
    // `<h>/fakebin/` to find its home).
    fs::copy(inst.helper("zk-fake-harness"), inst.path("fakebin/claude-real.exe")).unwrap();
    fs::write(inst.path("fakebin/claude.cmd"), "@\"%~dp0claude-real.exe\" %*\r\n").unwrap();
    inst.start_daemon_direct();
    let dir = cwd(&inst);

    let r = spawn(&inst, &["claude", "--cwd", &dir, "--prompt", "fix it"]);
    let launch = launch_of(&inst, &r);
    assert_ne!(
        launch["ppid"].as_u64(),
        Some(daemon_pid(&inst)),
        "a shim runs through cmd.exe"
    );
    assert_eq!(args(&launch).last().map(String::as_str), Some("fix it"));

    let before = terminal_ids(&inst);
    let launches = inst.fake().launches().len();
    let long = "x".repeat(9000);
    let err = inst
        .cli()
        .args(["agent", "spawn", "claude", "--cwd", &dir, "--prompt", &long])
        .run()
        .assert_err("prompt_too_long")
        .clone();
    assert!(err["hint"].as_str().is_some_and(|h| h.contains("file")), "{err}");
    inst.cli()
        .args(["agent", "spawn", "claude", "--cwd", &dir, "--prompt", "two\nlines"])
        .run()
        .assert_err("prompt_unencodable");
    assert_eq!(terminal_ids(&inst), before);
    assert_eq!(inst.fake().launches().len(), launches);
}

#[test]
fn long_prompt_with_real_exe() {
    let inst = instance(&["codex"]);
    inst.start_daemon_direct();
    let dir = cwd(&inst);
    let prompt: String = "日本 \"q\" & x ".repeat(2000).chars().take(20_000).collect();
    let r = spawn(&inst, &["codex", "--cwd", &dir, "--prompt", &prompt]);
    assert_eq!(r["prompt"], "argv");
    let launch = launch_of(&inst, &r);
    assert_eq!(args(&launch).last(), Some(&prompt));
}
