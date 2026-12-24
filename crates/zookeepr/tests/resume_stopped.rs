//! `core.stop {resume: true}`, the app's "Quit and stop all terminals", against real daemons (DECISIONS 2026-12-24
//! "Quit and stop all terminals says what ends"; AC-RESUME-39): what it stopped comes back at the next start as after a
//! reboot, each session once, also when the core is killed meanwhile; `core stop` from the command line still brings
//! nothing back (AC-RESUME-07). Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use serde_json::{Value, json};
use zookeepr_testkit::fake_harness::{claude_transcript, launch_argv};
use zookeepr_testkit::{DaemonHandle, Instance, InstanceBuilder, PATIENCE, TestApp, procs, wait_for};

/// The session of the claude typed by hand.
const U: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";

fn builder() -> InstanceBuilder {
    Instance::builder().fake_harnesses(&["claude"])
}

/// The fake's launches from terminal `t`, in order (`--help` runs aside).
fn launches(inst: &Instance, t: &str) -> Vec<Value> {
    inst.fake()
        .launches()
        .into_iter()
        .filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
        .collect()
}

/// The pid and start time of a launch.
fn process(launch: &Value) -> (u32, u64) {
    let pid = u32::try_from(launch["pid"].as_u64().unwrap()).unwrap();
    (pid, procs::start_time(pid).expect("the agent runs"))
}

fn state(inst: &Instance, t: &str) -> Value {
    let workspace = inst.workspace_json().unwrap();
    let mut records = workspace["terminals"].as_array().unwrap().iter();
    records.find(|r| r["id"] == t).expect("a record")["state"].clone()
}

fn running(app: &mut TestApp, t: &str) -> bool {
    let list = app.ok("terminal.list", json!({}));
    let mut tabs = list.as_array().unwrap().iter();
    tabs.any(|x| x["id"] == t && x["running"] == true)
}

/// `<h>/src/w`, added as a folder project.
fn project(inst: &Instance) -> String {
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    dir.to_string_lossy().into_owned()
}

/// A spawned claude, once launched: (terminal, session).
fn spawn_claude(inst: &Instance, app: &mut TestApp, cwd: &str) -> (String, String) {
    let new = app.ok("agent.spawn", json!({"harness": "claude", "cwd": cwd}));
    let t = new["terminal"]["id"].as_str().unwrap().to_owned();
    wait_for("the first launch", PATIENCE, || launches(inst, &t).first().cloned());
    (t, new["session_id"].as_str().unwrap().to_owned())
}

/// What `Quit and stop all terminals` sends.
fn stop_all(app: &mut TestApp) {
    assert_eq!(app.ok("core.stop", json!({"resume": true}))["stopped"], true);
}

#[test]
fn what_quit_and_stop_all_ended_comes_back_and_what_core_stop_ended_does_not() {
    // AC-RESUME-39, AC-RESUME-07
    let inst = builder().build();
    inst.fake().plan(
        "[default]\nscript = \"hold.zkfake\"\n[[launch]]\nharness = \"claude\"\nargv = []\nscript = \"typed.zkfake\"\n",
    );
    inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
    inst.fake()
        .script("typed.zkfake", &format!("session hook {U}\nwait ctl\n"));
    let mut daemon = inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    app.set_up_agents();
    let cwd = project(&inst);
    let shell = app.ok("terminal.new", json!({"cwd": cwd}))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (agent, session) = spawn_claude(&inst, &mut app, &cwd);
    let typed = app.ok("terminal.new", json!({"cwd": cwd}))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let claude = inst.path(&format!("fakebin/claude{}", std::env::consts::EXE_SUFFIX));
    let line = if cfg!(windows) {
        format!("& '{}'", claude.display())
    } else {
        claude.display().to_string()
    };
    app.ok("terminal.send", json!({"id": typed, "text": line, "enter": true}));
    wait_for("the typed session on the record", PATIENCE, || {
        let workspace = inst.workspace_json()?;
        let mut records = workspace["terminals"].as_array()?.iter();
        let record = records.find(|r| r["id"] == typed.as_str())?;
        (record["typed_agent"]["session_id"] == U).then_some(())
    });
    // One nobody has written to: Claude Code writes its transcript with the first message only.
    let spawn = ["agent", "spawn", "claude", "--cwd", &cwd, "--", "--model", "opus"];
    let new = inst.cli().args(spawn).run().assert_ok().clone();
    let unused = new["terminal"]["id"].as_str().unwrap().to_owned();
    let transcript = claude_transcript(
        &inst.path("providers/claude"),
        &inst.path("src/w"),
        new["session_id"].as_str().unwrap(),
    );
    wait_for("its transcript", PATIENCE, || transcript.is_file().then_some(()));
    std::fs::remove_file(&transcript).unwrap();
    let emit = inst.helper("zk-emit");
    let ended = app.terminal(&[emit.to_str().unwrap(), "--lines", "1"], None);
    wait_for("the ended command", PATIENCE, || {
        (state(&inst, &ended)["type"] == "exited").then_some(())
    });
    let old = [
        process(&launches(&inst, &agent)[0]),
        process(&launches(&inst, &typed)[0]),
    ];

    stop_all(&mut app);
    daemon.wait_exit(PATIENCE);
    for (pid, start) in old {
        assert!(!procs::alive(pid, start), "a program outlived the stop");
    }
    assert!(inst.holder_processes().is_empty(), "no PTY holder is left");
    assert_eq!(inst.core_json().unwrap()["clean_exit"], true);

    let mut daemon = inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    for (t, id) in [(&agent, session.as_str()), (&typed, U)] {
        let resumed = wait_for("the resumed agent", PATIENCE, || launches(&inst, t).get(1).cloned());
        assert_eq!(launch_argv(&resumed), ["--resume", id]);
    }
    let empty = wait_for("the empty agent", PATIENCE, || launches(&inst, &unused).get(1).cloned());
    let args = launch_argv(&empty);
    assert_ne!(args[1], new["session_id"].as_str().unwrap());
    assert_eq!([&args[0], &args[2], &args[3]], ["--session-id", "--model", "opus"]);
    for t in [&shell, &agent, &typed, &unused] {
        wait_for("the tab back", PATIENCE, || running(&mut app, t).then_some(()));
    }
    assert_eq!(state(&inst, &ended)["type"], "exited", "it had ended by itself");

    // From the command line nothing comes back.
    inst.cli().args(["core", "stop"]).run().assert_ok();
    daemon.wait_exit(PATIENCE);
    let _daemon = inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    for t in [&shell, &agent, &typed, &unused] {
        assert_eq!(state(&inst, t), json!({"type": "stopped", "reason": "user"}));
        assert!(!running(&mut app, t));
    }
    for t in [&agent, &typed, &unused] {
        assert_eq!(launches(&inst, t).len(), 2);
    }
}

/// `kill -9` of the core alone: its PTY holder and what runs in it stay.
fn kill(mut daemon: DaemonHandle) {
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
}

#[test]
fn a_core_killed_while_it_stops_or_starts_again_resumes_each_session_once() {
    // AC-RESUME-39
    let inst = builder()
        .bootstrap_env("ZOOKEEPR_TEST_HOLD", "serve.drain,resume.spawn")
        .build();
    // On Unix it ignores the hangup, so it still runs when the next core plans the resume.
    let first = if cfg!(unix) {
        "wait signal HUP\nwait ctl\n"
    } else {
        "wait ctl\n"
    };
    inst.fake().plan(
        "[default]\nscript = \"hold.zkfake\"\n[[launch]]\nharness = \"claude\"\nscript = \"first.zkfake\"\ntimes = 1\n",
    );
    inst.fake().script("first.zkfake", first);
    inst.fake().script("hold.zkfake", "wait ctl\n");
    let daemon = inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    let cwd = project(&inst);
    let (agent, session) = spawn_claude(&inst, &mut app, &cwd);
    let (pid, start) = process(&launches(&inst, &agent)[0]);

    // Answered, and killed before it ended anything: the holder still runs the agent.
    stop_all(&mut app);
    kill(daemon);
    assert!(procs::alive(pid, start));
    let daemon = inst.start_daemon_direct();
    wait_for("the planned resume", PATIENCE, || {
        (state(&inst, &agent)["type"] == "pending").then_some(())
    });
    // Killed again right before the program starts.
    kill(daemon);
    let _daemon = inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    app.ok("test.release", json!({"point": "resume.spawn"}));
    let resumed = wait_for("the resumed agent", PATIENCE, || {
        launches(&inst, &agent).get(1).cloned()
    });
    assert_eq!(launch_argv(&resumed), ["--resume", session.as_str()]);
    assert!(!procs::alive(pid, start), "two programs with one session");
    wait_for("the tab back", PATIENCE, || running(&mut app, &agent).then_some(()));
    assert_eq!(launches(&inst, &agent).len(), 2);
    // Let the core of the test's teardown drain.
    app.ok("test.release", json!({"point": "serve.drain"}));
}
