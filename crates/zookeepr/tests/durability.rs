//! What a reply already promises is on disk (AC-PERSIST-14, AC-PERSIST-17): the core is killed as soon as the
//! result of `terminal.new`, `terminal.close` or `core.stop` arrived, and a title set right before `core stop` is
//! kept. The daemon runs on a virtual clock, so no debounced write can happen by itself.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::{DaemonHandle, Instance, InstanceBuilder, PATIENCE, TestApp};

/// Past the crash-loop window (D41), so a kill of this test never puts the next core in safe mode.
const APART: Duration = Duration::from_secs(6 * 60);
/// `kill -9` rounds (AC-PERSIST-14).
const ROUNDS: usize = 50;

fn builder() -> InstanceBuilder {
    Instance::builder().virtual_clock()
}

fn start(inst: &Instance) -> (DaemonHandle, TestApp) {
    let daemon = inst.start_daemon_direct();
    let app = TestApp::connect(inst);
    (daemon, app)
}

/// Kills the core and then its holders (a loss the terminals do not survive: a kill of the core alone leaves them
/// running in their holder), and moves past the crash-loop window.
fn crash(inst: &Instance, mut daemon: DaemonHandle) {
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    inst.clock().advance(APART);
}

/// The record of `id` in `workspace.json`.
fn record(inst: &Instance, id: &str) -> Option<Value> {
    let workspace = inst.workspace_json().expect("workspace.json");
    let records = workspace["terminals"].as_array().expect("terminals");
    records.iter().find(|r| r["id"] == id).cloned()
}

fn state(inst: &Instance, id: &str) -> Option<String> {
    record(inst, id).map(|r| r["state"]["type"].as_str().expect("state").to_owned())
}

fn blocker(inst: &Instance) -> String {
    inst.helper("zk-test-block").to_string_lossy().into_owned()
}

#[test]
fn a_new_terminal_survives_a_kill_right_after_the_reply() {
    // AC-PERSIST-14. The next core reconciles the running record it finds without a holder to `lost` and queues
    // its resume at once; held before the launch, the record stays `pending`, the state only that queue makes.
    let inst = builder().bootstrap_env("ZOOKEEPR_TEST_HOLD", "resume.spawn").build();
    let block = blocker(&inst);
    let mut before: Option<String> = None;
    for _ in 0..ROUNDS {
        let (daemon, mut app) = start(&inst);
        if let Some(made) = before.take() {
            assert_eq!(
                state(&inst, &made).as_deref(),
                Some("pending"),
                "{made}: made before the kill"
            );
        }
        before = Some(app.terminal(&[&block], None));
        crash(&inst, daemon);
    }
    let _last = start(&inst);
    assert_eq!(state(&inst, &before.unwrap()).as_deref(), Some("pending"));
}

#[test]
fn a_closed_terminal_stays_gone_after_a_kill_right_after_the_reply() {
    // AC-PERSIST-14.
    let inst = builder().build();
    let block = blocker(&inst);
    let mut before: Option<String> = None;
    for _ in 0..ROUNDS {
        let (daemon, mut app) = start(&inst);
        if let Some(gone) = before.take() {
            assert_eq!(state(&inst, &gone), None, "{gone}: closed before the kill");
        }
        let id = app.terminal(&[&block], None);
        app.ok("terminal.close", json!({"id": id}));
        crash(&inst, daemon);
        before = Some(id);
    }
    let _last = start(&inst);
    assert_eq!(state(&inst, &before.unwrap()), None);
}

#[test]
fn a_stop_survives_a_kill_right_after_the_reply() {
    // AC-PERSIST-14. The drain is held, so only what the reply itself guarantees is on disk when the core dies.
    let inst = builder().bootstrap_env("ZOOKEEPR_TEST_HOLD", "serve.drain").build();
    let (daemon, mut app) = start(&inst);
    let id = app.terminal(&[&blocker(&inst)], None);
    assert_eq!(app.ok("core.stop", json!({}))["stopped"], true);
    let mut daemon = daemon;
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
    assert_eq!(
        record(&inst, &id).unwrap()["state"],
        json!({"type": "stopped", "reason": "user"})
    );
    // The holder still runs the program; the next core ends it and leaves the record stopped.
    let (_next, mut app) = start(&inst);
    assert_eq!(state(&inst, &id).as_deref(), Some("stopped"));
    // Let the core of the test's teardown drain.
    app.ok("test.release", json!({"point": "serve.drain"}));
}

#[test]
fn a_title_set_right_before_core_stop_is_kept() {
    // AC-PERSIST-17: the write is debounced and the virtual clock never moves, so only the stop can flush it.
    let inst = builder().build();
    let (mut daemon, mut app) = start(&inst);
    let id = app.terminal(&[&blocker(&inst)], None);
    app.ok("terminal.update", json!({"id": id, "title": "x"}));
    assert_eq!(record(&inst, &id).unwrap()["title_user"], Value::Null, "debounced");
    inst.cli().args(["core", "stop"]).run().assert_ok();
    daemon.wait_exit(PATIENCE);
    assert_eq!(record(&inst, &id).unwrap()["title_user"], "x");
}
