//! What survives the end of a process: the core is killed as soon as the result of `terminal.new`, `terminal.close`
//! or `core.stop` arrived (AC-PERSIST-14), a title set right before `core stop` is kept (AC-PERSIST-17), both on a
//! virtual clock, so no debounced write can happen by itself; and `core restart` starts the next core only once the
//! old process is gone (AC-UPG-13). A program and its history outlive the client that started it (AC-CORE-01).
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use std::fs;
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use zookeepr_testkit::{DaemonHandle, Instance, InstanceBuilder, PATIENCE, TestApp, procs, wait_for};

/// Past the crash-loop window (D41), so a kill of this test never puts the next core in safe mode.
const APART: Duration = Duration::from_secs(6 * 60);
/// `kill -9` rounds (AC-PERSIST-14): 50, shared by homes that run side by side.
const HOMES: usize = 5;
const ROUNDS: usize = 10;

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

/// Runs `rounds` in every home at once.
fn in_every_home(rounds: fn()) {
    std::thread::scope(|scope| {
        for _ in 0..HOMES {
            scope.spawn(rounds);
        }
    });
}

fn blocker(inst: &Instance) -> String {
    inst.helper("zk-test-block").to_string_lossy().into_owned()
}

#[test]
fn a_new_terminal_survives_a_kill_right_after_the_reply() {
    in_every_home(new_then_kill);
}

fn new_then_kill() {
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
    in_every_home(close_then_kill);
}

fn close_then_kill() {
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

#[cfg(unix)]
#[test]
fn an_agents_message_waits_and_the_end_of_its_turn_does_not() {
    // AC-PERSIST-32: the messages of a working agent do not rewrite workspace.json; its result does, and a restart loses
    // neither.
    let inst = builder().build();
    let (mut daemon, mut app) = start(&inst);
    let report =
        |state: &str, msg: &str| format!("printf '\\033]7501;state={state}:app=claude-code:msg={msg}\\033\\\\'");
    let script = [
        report("working", "b25l"),
        report("working", "dHdv"),
        report("done", ""),
        report("working", "bmV4dA=="),
    ]
    .join("; read go; ");
    let id = app.terminal(&["sh", "-c", &format!("{script}; exec cat")], None);
    let status = |app: &mut TestApp, key: &str| {
        let list = app.ok("terminal.list", json!({}));
        let mut all = list.as_array().expect("a list").iter();
        all.find(|t| t["id"] == *id).expect("listed")["status"][key].clone()
    };
    let stored = |key: &str| record(&inst, &id).unwrap()["status"][key].clone();
    let go = |app: &mut TestApp| {
        app.ok("terminal.send", json!({"id": id, "text": "", "enter": true}));
    };
    wait_for("the first report", PATIENCE, || {
        (status(&mut app, "msg") == "one").then_some(())
    });
    inst.clock().advance(Duration::from_millis(500));
    wait_for("the turn on disk", PATIENCE, || (stored("msg") == "one").then_some(()));

    go(&mut app);
    wait_for("the second report", PATIENCE, || {
        (status(&mut app, "msg") == "two").then_some(())
    });
    inst.clock().advance(Duration::from_secs(10));
    assert_eq!(stored("msg"), "one");

    go(&mut app);
    wait_for("the result", PATIENCE, || {
        (status(&mut app, "word") == "done").then_some(())
    });
    inst.clock().advance(Duration::from_millis(500));
    wait_for("the result on disk", PATIENCE, || {
        (stored("completion_gen") == 1).then_some(())
    });

    go(&mut app);
    wait_for("the next turn", PATIENCE, || {
        (status(&mut app, "msg") == "next").then_some(())
    });
    inst.cli().args(["core", "restart"]).run().assert_ok();
    daemon.wait_exit(PATIENCE);
    assert_eq!((stored("msg"), stored("completion_gen")), (json!("next"), json!(1)));
}

fn wall_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).expect("clock");
    u64::try_from(since.as_millis()).expect("ms")
}

/// How often the core said it serves.
fn cores_served(inst: &Instance) -> usize {
    inst.core_log().matches("core serve started").count()
}

#[test]
fn core_restart_starts_the_next_core_only_once_the_old_process_is_gone() {
    // AC-UPG-13, with a live terminal. The old core is held after its drain, before its process ends: its socket
    // is closed by then, so only `core.lock` tells a successor to wait.
    let inst = Instance::builder().build();
    let (mut old, mut app) = start(&inst);
    let id = app.terminal(&[&blocker(&inst)], None);
    let gate = inst.layout().state.join("test.exit_gate");
    fs::write(&gate, "").unwrap();
    let restart = inst
        .command(inst.zookeepr())
        .args(["core", "restart"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("core restart");
    wait_for("the old core at its exit gate", PATIENCE, || {
        inst.core_log().contains("test hold: the exit gate").then_some(())
    });
    assert!(old.is_alive());
    assert!(inst.daemon_lock_held(), "the draining core keeps core.lock");
    let second = inst
        .command(inst.zookeepr())
        .args(["core", "serve"])
        .output()
        .expect("a second core serve");
    assert_eq!(second.status.code(), Some(0), "{second:?}");
    assert_eq!(cores_served(&inst), 1, "{}", inst.core_log());

    fs::remove_file(&gate).unwrap();
    let mut last_alive = 0;
    wait_for("the old core's exit", PATIENCE, || {
        let now = wall_ms();
        if procs::alive(old.pid, old.start_time) {
            last_alive = now;
            return None;
        }
        Some(())
    });
    old.wait_exit(PATIENCE);
    let out = restart.wait_with_output().expect("core restart");
    assert!(out.status.success(), "{out:?}");
    let status = inst.cli().args(["core", "status"]).run().assert_ok().clone();
    assert_ne!(status["pid"], old.pid, "{status}");
    assert!(
        status["started_ms"].as_u64().unwrap() >= last_alive,
        "{status}, old alive at {last_alive}"
    );
    assert_eq!(status["live_terminals"], 1, "{status}");
    assert_eq!(state(&inst, &id).as_deref(), Some("running"));
}

#[cfg(target_os = "linux")]
#[test]
fn a_program_and_its_history_outlive_the_client() {
    // AC-CORE-01.
    let inst = Instance::builder().build();
    let (_daemon, mut app) = start(&inst);
    let id = app.terminal(&["sh", "-c", "seq 1 500; exec cat"], None);
    let cat = wait_for("cat after 500 lines", PATIENCE, || {
        let text = app.read(&id, 100)["text"].as_str().unwrap().to_owned();
        text.lines().any(|l| l == "500").then_some(())?;
        procs::scan(inst.base(), false).into_iter().find(|p| p.cmdline == "cat")
    });
    assert_eq!(
        app.close(Duration::from_secs(1)),
        Some(0),
        "the bridge ends with its client"
    );
    assert!(procs::alive(cat.pid, cat.stat.start), "the program runs on");
    let status = inst.cli().args(["core", "status"]).run().assert_ok().clone();
    assert_eq!(
        (&status["running"], &status["live_terminals"]),
        (&json!(true), &json!(1))
    );

    let mut app = TestApp::connect(&inst);
    let stream = app.attach(&id, 80, 24, true);
    app.until_painted(stream);
    let mirror = app.mirror(stream);
    assert!(mirror.paints[0].history_lines >= 476, "{:?}", mirror.paints[0]);
    let text = mirror.text();
    let numbers: Vec<u32> = text.lines().filter_map(|l| l.trim_end().parse().ok()).collect();
    assert_eq!(numbers, (1..=500).collect::<Vec<_>>());
}
