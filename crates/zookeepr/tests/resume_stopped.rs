//! `core.stop {resume: true}`, which `Quit zookeepr` and `zookeepr core stop` send, against real daemons (DECISIONS
//! 2026-12-26 "One Quit"; AC-RESUME-39): what it stopped comes back at the next start as after a reboot, each session once,
//! also when the core is killed meanwhile; `core stop --no-resume` brings nothing back (AC-RESUME-07), also when no core runs
//! any more. An agent tab comes back with the conversation it showed
//! last (AC-RESUME-40). Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use serde_json::{Value, json};
use zookeepr_testkit::fake_harness::{claude_transcript, launch_argv};
use zookeepr_testkit::{DaemonHandle, Instance, InstanceBuilder, PATIENCE, TestApp, procs, wait_for};

/// The sessions zookeepr did not begin: of the claude typed by hand, or since `/clear`.
const U: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";
const W: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";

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

/// What `Quit zookeepr` sends.
fn stop_all(app: &mut TestApp) {
    assert_eq!(app.ok("core.stop", json!({"resume": true}))["stopped"], true);
}

#[test]
fn what_core_stop_ended_comes_back_unless_it_was_for_good() {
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

    inst.cli().args(["core", "stop"]).run().assert_ok();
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

    // For good, nothing comes back.
    inst.cli().args(["core", "stop", "--no-resume"]).run().assert_ok();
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

/// The agent in `t`, started last, runs its session hook as after `/clear` or `/resume`: it shows `session` now.
fn shows(inst: &Instance, t: &str, session: &str, source: &str) {
    hook(inst, t, session, source);
    wait_for("the session on the record", PATIENCE, || {
        let workspace = inst.workspace_json()?;
        let mut records = workspace["terminals"].as_array()?.iter();
        (records.find(|r| r["id"] == t)?["typed_agent"]["session_id"] == session).then_some(())
    });
}

fn hook(inst: &Instance, t: &str, session: &str, source: &str) {
    let (pid, _) = process(launches(inst, t).last().unwrap());
    inst.fake()
        .ctl(pid.into())
        .send(&format!("session hook {session} {source}"));
}

/// The row of `t` in `agent list`.
fn listed(inst: &Instance, t: &str) -> Value {
    let list = inst.cli().args(["agent", "list"]).run().assert_ok().clone();
    let mut rows = list.as_array().unwrap().iter();
    rows.find(|row| row["terminal"] == t).expect("a row").clone()
}

fn launch(inst: &Instance, t: &str, n: usize) -> Vec<String> {
    let launched = wait_for("the launch", PATIENCE, || launches(inst, t).get(n - 1).cloned());
    launch_argv(&launched)
}

/// A core whose fake claude waits for what a test makes it do, its hook installed.
fn hooked() -> (Instance, DaemonHandle, TestApp, String) {
    let inst = builder().build();
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script("hold.zkfake", "session hook\nwait ctl\n");
    let daemon = inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    app.set_up_agents();
    let cwd = project(&inst);
    (inst, daemon, app, cwd)
}

#[test]
fn an_agent_tab_comes_back_with_the_conversation_it_showed_last() {
    // AC-RESUME-40
    let (inst, mut daemon, mut app, cwd) = hooked();
    let (cleared, _) = spawn_claude(&inst, &mut app, &cwd);
    shows(&inst, &cleared, U, "clear");
    let listed_before = listed(&inst, &cleared)["session_id"].clone();
    // A `claude -p` the agent runs in its shell starts a session of its own. The fake logs its hook once that has reported.
    let (nesting, own) = spawn_claude(&inst, &mut app, &cwd);
    hook(&inst, &nesting, W, "startup");
    let hooks = || std::fs::read_to_string(inst.path("fake/hooks.jsonl")).unwrap_or_default();
    wait_for("the nested one's hook", PATIENCE, || hooks().contains(W).then_some(()));
    assert_eq!(listed(&inst, &nesting)["session_id"], own.as_str());

    stop_all(&mut app);
    daemon.wait_exit(PATIENCE);
    let mut daemon = inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    assert_eq!(launch(&inst, &cleared, 2), ["--resume", U]);
    assert_eq!(launch(&inst, &nesting, 2), ["--resume", own.as_str()]);
    wait_for("the tab back", PATIENCE, || running(&mut app, &cleared).then_some(()));
    assert_eq!(
        (listed_before, listed(&inst, &cleared)["session_id"].clone()),
        (json!(U), json!(U))
    );
    assert_eq!(launches(&inst, &cleared).len(), 2, "once");

    // After a loss it is still that one, and by hand too.
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    let _daemon = inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    assert_eq!(launch(&inst, &cleared, 3), ["--resume", U]);
    wait_for("the tab back", PATIENCE, || running(&mut app, &cleared).then_some(()));
    app.ok("terminal.kill", json!({"id": cleared}));
    wait_for("its end", PATIENCE, || {
        (state(&inst, &cleared)["type"] != "running" && !running(&mut app, &cleared)).then_some(())
    });
    app.ok("terminal.resume", json!({"id": cleared}));
    assert_eq!(launch(&inst, &cleared, 4), ["--resume", U]);
}

#[test]
fn every_harness_with_a_hook_comes_back_with_what_it_showed_last() {
    // AC-RESUME-40
    let harnesses = ["codex", "omp", "pi", "opencode"];
    let id = |harness: &str| match harness {
        "omp" => W,
        "opencode" => "ses_0a1B2c",
        _ => U,
    };
    let inst = Instance::builder().fake_harnesses(&harnesses).build();
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script("hold.zkfake", "wait ctl\n");
    let mut daemon = inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    app.set_up_agents();
    let cwd = project(&inst);
    let tabs = harnesses.map(|harness| {
        let new = app.ok("agent.spawn", json!({"harness": harness, "cwd": cwd}));
        let t = new["terminal"]["id"].as_str().unwrap().to_owned();
        wait_for("the first launch", PATIENCE, || launches(&inst, &t).first().cloned());
        shows(&inst, &t, id(harness), "resume");
        t
    });
    // AC-RESUME-41: one that no message was sent to has no session, and guesses none.
    let new = app.ok(
        "agent.spawn",
        json!({"harness": "opencode", "cwd": cwd, "prompt": "once"}),
    );
    let unsent = new["terminal"]["id"].as_str().unwrap().to_owned();
    wait_for("its launch", PATIENCE, || launches(&inst, &unsent).first().cloned());
    stop_all(&mut app);
    daemon.wait_exit(PATIENCE);
    let _daemon = inst.start_daemon_direct();
    let sessions = inst.path("fake").join("sessions");
    let file = |id: &str| sessions.join(id).to_string_lossy().into_owned();
    let want = [
        vec!["resume".to_owned(), U.to_owned()],
        vec![format!("--resume={}", file(W))],
        vec!["--session".to_owned(), file(U)],
        vec!["--session".to_owned(), id("opencode").to_owned()],
    ];
    for (t, want) in tabs.iter().zip(want) {
        assert_eq!(launch(&inst, t, 2), want);
    }
    assert!(
        launch(&inst, &unsent, 2).is_empty(),
        "a new session, without the prompt"
    );
}

#[test]
fn a_cleared_agent_nobody_wrote_to_since_comes_back_empty() {
    // AC-RESUME-40
    let (inst, mut daemon, mut app, cwd) = hooked();
    let spawn = ["agent", "spawn", "claude", "--cwd", &cwd, "--", "--model", "opus"];
    let new = inst.cli().args(spawn).run().assert_ok().clone();
    let (t, own) = (
        new["terminal"]["id"].as_str().unwrap(),
        new["session_id"].as_str().unwrap(),
    );
    wait_for("the first launch", PATIENCE, || launches(&inst, t).first().cloned());
    shows(&inst, t, U, "clear");
    // The harness names a file that is not there yet.
    std::fs::remove_file(transcript(&inst, U)).unwrap();
    stop_all(&mut app);
    daemon.wait_exit(PATIENCE);
    let _daemon = inst.start_daemon_direct();
    let argv = launch(&inst, t, 2);
    assert_eq!([&argv[0], &argv[2], &argv[3]], ["--session-id", "--model", "opus"]);
    assert!(
        argv[1] != own && argv[1] != U,
        "neither what was cleared nor what is not there"
    );
    assert_eq!(listed(&inst, t)["session_id"], argv[1].as_str());
    assert!(transcript(&inst, own).is_file(), "`/resume` still finds it");
}

/// The transcript of `session` in the folder of the test's project.
fn transcript(inst: &Instance, session: &str) -> std::path::PathBuf {
    claude_transcript(&inst.path("providers/claude"), &inst.path("src/w"), session)
}

#[test]
fn a_conversation_kept_in_another_folder_comes_back() {
    // AC-RESUME-40, AC-RESUME-35: Claude Code keeps one of another worktree, or moved with `/cd`, in that folder's
    // directory and still names the file it would have in the tab's.
    let (inst, mut daemon, mut app, cwd) = hooked();
    let other = inst.path("providers/claude/projects/-another-worktree");
    std::fs::create_dir_all(&other).unwrap();
    let away = |session: &str| {
        std::fs::rename(transcript(&inst, session), other.join(format!("{session}.jsonl"))).unwrap();
    };
    let (chosen, _) = spawn_claude(&inst, &mut app, &cwd);
    shows(&inst, &chosen, U, "resume");
    away(U);
    let (moved, own) = spawn_claude(&inst, &mut app, &cwd);
    away(&own);
    stop_all(&mut app);
    daemon.wait_exit(PATIENCE);
    let _daemon = inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    for (t, session) in [(&chosen, U), (&moved, own.as_str())] {
        assert_eq!(launch(&inst, t, 2), ["--resume", session]);
        wait_for("the tab back", PATIENCE, || running(&mut app, t).then_some(()));
    }
}

#[test]
fn an_older_core_goes_on_with_what_the_tab_shows() {
    // AC-RESUME-40: 0.1.0-alpha.4 resumes the session on the kind, and keeps the report whatever it starts there.
    let (inst, mut daemon, mut app, cwd) = hooked();
    let (t, started) = spawn_claude(&inst, &mut app, &cwd);
    shows(&inst, &t, U, "clear");
    stop_all(&mut app);
    daemon.wait_exit(PATIENCE);
    let path = inst.state().join("workspace.json");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let kind = &mut doc["terminals"][0]["kind"]["session_id"];
    assert_eq!(*kind, U);
    // What that core leaves once it has another one there: the kind is new, the report is not.
    *kind = json!(started);
    std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
    let _daemon = inst.start_daemon_direct();
    assert_eq!(launch(&inst, &t, 2), ["--resume", started.as_str()]);
    assert_eq!(listed(&inst, &t)["session_id"], started.as_str());
}

#[test]
fn two_tabs_with_one_conversation_bring_it_back_once() {
    // AC-RESUME-40
    let (inst, mut daemon, mut app, cwd) = hooked();
    let (first, session) = spawn_claude(&inst, &mut app, &cwd);
    let (second, _) = spawn_claude(&inst, &mut app, &cwd);
    shows(&inst, &second, &session, "resume");
    stop_all(&mut app);
    daemon.wait_exit(PATIENCE);
    let _daemon = inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    let open = json!({"type": "stopped", "reason": "session_open"});
    let (back, left) = wait_for("one tab back", PATIENCE, || {
        let tabs = [&first, &second];
        let left = tabs.iter().position(|t| state(&inst, t) == open)?;
        running(&mut app, tabs[1 - left]).then_some((tabs[1 - left], tabs[left]))
    });
    assert_eq!(launch(&inst, back, 2), ["--resume", session.as_str()]);
    let resume = |t: &str| inst.cli().args(["agent", "resume", t]).run();
    let refused = resume(left).assert_err("conflict").clone();
    let message = refused["message"].as_str().unwrap();
    assert!(message.ends_with(&format!("is open in terminal {back}")), "{message}");
    assert_eq!(launches(&inst, left).len(), 1);
    // Closed there, it can come back here.
    app.ok("terminal.close", json!({"id": back, "force": true}));
    resume(left).assert_ok();
    assert_eq!(launch(&inst, left, 2), ["--resume", session.as_str()]);
}

#[test]
fn core_stop_without_a_core_lets_nothing_come_back() {
    // AC-RESUME-07
    let (inst, mut daemon, mut app, cwd) = hooked();
    let (agent, _) = spawn_claude(&inst, &mut app, &cwd);
    let shell = app.ok("terminal.new", json!({"cwd": cwd}))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    stop_all(&mut app);
    daemon.wait_exit(PATIENCE);
    assert_eq!(state(&inst, &agent)["type"], "lost");
    let user = json!({"type": "stopped", "reason": "user"});

    // Without the flag there is nothing left to do: it comes back all the same.
    let idle = inst.cli().args(["core", "stop"]).run();
    idle.assert_err("unavailable");
    assert_eq!((idle.exit, state(&inst, &agent)["type"].as_str()), (3, Some("lost")));

    // Not while a core that starts holds the records.
    let layout = inst.layout();
    let _ = std::fs::remove_file(layout.spawn_lock());
    let core = std::fs::File::options().write(true).open(layout.core_lock()).unwrap();
    core.try_lock().unwrap();
    let stopped = std::thread::scope(|scope| {
        let stop = scope.spawn(|| inst.cli().args(["core", "stop", "--no-resume"]).run());
        wait_for("the stop at the locks", PATIENCE, || {
            layout.spawn_lock().exists().then_some(())
        });
        assert_eq!(state(&inst, &agent)["type"], "lost");
        drop(core);
        stop.join().unwrap()
    });
    let refused = stopped.assert_err("unavailable");
    assert_eq!(stopped.exit, 3);
    assert!(refused["message"].as_str().unwrap().starts_with("no core is running ("));
    assert!(
        inst.serve_processes().is_empty() && !inst.daemon_lock_held(),
        "none was started"
    );
    for t in [&agent, &shell] {
        assert_eq!(state(&inst, t), user);
    }

    let mut daemon = inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    assert!(!running(&mut app, &agent) && !running(&mut app, &shell));
    assert_eq!(launches(&inst, &agent).len(), 1);
    app.ok("terminal.resume", json!({"id": agent}));
    wait_for("the agent back by hand", PATIENCE, || {
        running(&mut app, &agent).then_some(())
    });

    // One that starts right then is stopped like any other, once it serves.
    stop_all(&mut app);
    daemon.wait_exit(PATIENCE);
    let launcher = std::fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(layout.spawn_lock())
        .unwrap();
    launcher.try_lock().unwrap();
    let mut core = inst.command(inst.zookeepr()).args(["core", "serve"]).spawn().unwrap();
    procs::own(core.id());
    let stopped = inst.cli().args(["core", "stop", "--no-resume"]).run();
    assert_eq!(stopped.assert_ok()["stopped"], true);
    assert!(core.wait().unwrap().success());
    procs::disown(core.id());
    for t in [&agent, &shell] {
        assert_eq!(state(&inst, t), user);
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
