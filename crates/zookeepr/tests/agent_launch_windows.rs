//! Windows harness resolution and prompt limits of `agent.spawn` (INT-10; M3.A4, M3.A6, D40): a real `.exe`
//! before a shim (AC-AGENT-36), the node entry point behind an npm shim (AC-AGENT-37), an opaque shim's prompt
//! limits failing closed (AC-AGENT-38), a long prompt through a real `.exe` (AC-AGENT-39), and the headless grid and
//! persistence of a spawn with no app attached (AC-AGENT-34, AC-AGENT-35 on Windows). The fakes are
//! `zk-fake-harness` copies; helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", windows))]

use std::fs;

use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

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
    zookeepr_testkit::fake_harness::launch_argv(launch)
}

/// The PTY holder that runs the terminals' programs (PLAN §PTY holder): their parent.
fn holder_pid(inst: &Instance) -> u64 {
    u64::from(inst.home().holder_processes().first().expect("a PTY holder runs").pid)
}

fn cwd(inst: &Instance) -> String {
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    dir.to_string_lossy().into_owned()
}

fn terminal_ids(inst: &Instance) -> Vec<Value> {
    let list = inst.cli().args(["terminal", "list"]).run().assert_ok().clone();
    list.as_array().unwrap().iter().map(|t| t["id"].clone()).collect()
}

/// AC-AGENT-34, AC-AGENT-35 natively: with no app attached an agent starts at 120×32 in a fresh instance, then at
/// the grid of the app's last `display.set`; its `persistence` is the core's.
#[test]
fn headless_spawn_grid() {
    let inst = instance(&["claude"]);
    let dir = cwd(&inst);
    let size = |r: &Value| {
        let id = r["terminal"]["id"].as_str().unwrap();
        let read = inst.cli().args(["terminal", "read", id]).run().assert_ok().clone();
        (read["cols"].as_u64(), read["rows"].as_u64())
    };
    let fresh = spawn(&inst, &["claude", "--cwd", &dir]);
    assert_eq!(size(&fresh), (Some(120), Some(32)));
    assert_eq!(
        (
            fresh["terminal"]["running"].clone(),
            fresh["terminal"]["harness"].clone()
        ),
        (json!(true), json!("claude"))
    );
    assert_ne!(fresh["focused"], true);
    let status = inst.cli().args(["status"]).run().assert_ok().clone();
    assert_eq!(fresh["persistence"], status["core"]["persistence"]);

    let mut app = TestApp::connect(&inst);
    let display = json!({"fg":"#d0d0d0","bg":"#000000","cursor":"#d0d0d0","palette":["#1d1f21","#cc6666"],
                         "cell":[8,15],"grid":[130,48]});
    assert!(matches!(app.call("display.set", display), Reply::Ok(_)));
    drop(app);
    wait_for("the app detached", PATIENCE, || {
        let status = inst.cli().args(["core", "status"]).run().assert_ok().clone();
        (status["app_attached"] == false).then_some(())
    });
    let headless = spawn(&inst, &["claude", "--cwd", &dir]);
    assert_eq!(size(&headless), (Some(130), Some(48)));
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
    // No `cmd.exe` between: the harness is the PTY holder's direct child.
    assert_eq!(launch["ppid"].as_u64(), Some(holder_pid(&inst)));
    let session = r["session_id"].as_str().unwrap();
    assert_eq!(args(&launch), ["--session-id", session, "--", "fix it"]);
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
    assert_eq!(launch["ppid"].as_u64(), Some(holder_pid(&inst)));
    let session = r["session_id"].as_str().unwrap();
    assert_eq!(args(&launch), ["--session-id", session, "--", "fix it"]);
}

/// AC-AGENT-56: npm's shim of a package whose `bin` is a program (OpenCode) is passed over for the program, so a prompt
/// with line breaks reaches it.
#[test]
fn npm_shim_of_a_program_is_not_run_through_cmd() {
    let inst = instance(&["opencode"]);
    assert!(inst.path("fakebin/opencode.cmd").is_file() && !inst.path("fakebin/opencode.exe").exists());
    let prompt = "one\ntwo & \"three\" %PATH%";
    let result = spawn(&inst, &["opencode", "--cwd", &cwd(&inst), "--prompt", prompt]);
    assert_eq!(args(&launch_of(&inst, &result)), [format!("--prompt={prompt}")]);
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
        Some(holder_pid(&inst)),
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
