//! Upgrades against real daemons (M5.D1; D11, RA-F6, PLAN §Upgrades): spawns racing `restart_if_idle` are never
//! killed (AC-UPG-09 e2e), a core of another protocol is driven through the stable management envelope by the
//! current CLI (AC-UPG-12) and the current app (AC-UPG-11 e2e), and the terminals of an old core use the new one's
//! build (AC-UPG-15). An "old" core is the current binary started directly with `ZOOKEEPR_TEST_PROTO=<proto − 1>`.
//! Helpers and the app come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Barrier};
use std::thread;

use serde_json::{Value, json};
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::msg::{EventBody, Reply};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{BlockHandle, DaemonHandle, Instance, PATIENCE, TestApp, eventually, procs, wait_for};

/// The races of AC-UPG-09's e2e variant.
const RACES: usize = 50;

fn s(path: &Path) -> &str {
    path.to_str().expect("UTF-8 path")
}

/// The protocol the old core speaks.
fn old_proto() -> String {
    (PROTO - 1).to_string()
}

/// An old core: `core serve` with `ZOOKEEPR_TEST_PROTO=<proto − 1>`, once `core status` (through the envelope)
/// reports it.
fn start_old_core(inst: &Instance) -> (Child, DaemonHandle) {
    start_core(inst, &inst.zookeepr(), &old_proto())
}

/// `<exe> core serve` with `ZOOKEEPR_TEST_PROTO=<hook>`, which names the old protocol.
fn start_core(inst: &Instance, exe: &Path, hook: &str) -> (Child, DaemonHandle) {
    let n = inst.next_id();
    let log = std::fs::File::create(inst.path(&format!("test/old-serve-{n}.log"))).expect("old serve log");
    let child = inst
        .command(exe)
        .args(["core", "serve"])
        .envs(inst.bootstrap().iter().map(|(k, v)| (k, v)))
        .env("ZOOKEEPR_TEST_PROTO", hook)
        .stdin(Stdio::null())
        .stdout(log.try_clone().expect("clone log"))
        .stderr(log)
        .spawn()
        .expect("spawn the old core");
    procs::own(child.id());
    let pid = child.id();
    let handle = wait_for("the old core to serve", PATIENCE, || {
        DaemonHandle::from_status(inst).filter(|d| d.pid == pid)
    });
    assert_eq!(handle.proto, u64::from(PROTO - 1), "the old core's proto");
    (child, handle)
}

/// Reaps the old core once it exited on its own.
fn reap(mut child: Child) {
    child.wait().expect("wait for the old core");
    procs::disown(child.id());
}

/// A live terminal on the old core, created by a CLI speaking its protocol in a project added the same way.
fn old_terminal(inst: &Instance, block: &BlockHandle) -> String {
    let project = inst.base().join("project");
    std::fs::create_dir_all(&project).expect("project dir");
    let old_cli = || inst.cli().env("ZOOKEEPR_TEST_PROTO", old_proto());
    old_cli()
        .args(["project", "add", "--folder", s(&project)])
        .run()
        .assert_ok();
    let block_exe = inst.helper("zk-test-block");
    let created = old_cli()
        .args([
            "terminal",
            "new",
            "--cwd",
            s(&project),
            "--",
            s(&block_exe),
            &block.arg(),
        ])
        .run();
    created.assert_ok()["id"].as_str().expect("terminal id").to_owned()
}

/// The core is a new one of the current protocol, run from its versioned copy, and the only `core serve` of `<h>`.
fn assert_current_core(inst: &Instance, old: &DaemonHandle) -> DaemonHandle {
    let new = inst.daemon();
    assert!(!new.same_process(old), "a new core");
    assert_eq!(new.proto, u64::from(PROTO), "the current protocol");
    assert_eq!(inst.serve_processes().len(), 1, "exactly one core serve for <h>");
    let exe = new.exe().expect("the new core's image");
    assert!(
        exe.starts_with(&inst.layout().core),
        "runs from its versioned copy: {}",
        exe.display()
    );
    new
}

#[test]
fn cli_drives_mismatched_core_via_envelope() {
    // AC-UPG-12: status, stop and restart of a core of another protocol, through the management envelope.
    let inst = Instance::builder().build();
    let (child, old) = start_old_core(&inst);
    let status = inst.cli().args(["core", "status"]).run().assert_ok().clone();
    assert_eq!(
        (&status["running"], &status["pid"], &status["build"]),
        (&json!(true), &json!(old.pid), &json!(old.build)),
        "{status}"
    );
    let stopped = inst.cli().args(["core", "stop"]).run().assert_ok().clone();
    assert_eq!(stopped["stopped"], true, "{stopped}");
    reap(child);
    assert!(!old.is_alive());

    let (child, old) = start_old_core(&inst);
    inst.cli().args(["core", "restart"]).run().assert_ok();
    reap(child);
    assert!(!old.is_alive(), "the old core exited");
    // The CLI's own build: its protocol, from its versioned copy.
    assert_current_core(&inst, &old);
}

/// What one side of a race got: `Some(true)` ok, `Some(false)` refused (`busy`, or the core gone before admission).
fn outcome(reply: std::io::Result<Reply>, side: &str) -> (bool, Option<Value>) {
    match reply {
        Ok(Reply::Ok(ok)) => (true, Some(ok)),
        Ok(Reply::Err(err)) if err.code == ErrorCode::Busy => (false, None),
        // The core drained and closed this link before reading the request: refused before admission.
        Err(err) if side == "spawn" => (false, Some(json!(err.to_string()))),
        other => panic!("{side}: {other:?}"),
    }
}

/// The live `zk-test-block` processes holding `block`.
fn blocked(inst: &Instance, block: &BlockHandle) -> Vec<(u32, u64)> {
    procs::scan(inst.base(), false)
        .into_iter()
        .filter(|p| p.cmdline.contains(&block.arg()) && procs::alive(p.pid, p.stat.start))
        .map(|p| (p.pid, p.stat.start))
        .collect()
}

#[test]
fn concurrent_spawn_never_killed() {
    // AC-UPG-09 (e2e): `terminal.new` racing `core.restart {if_idle:true}` ends (spawn ok, restart busy) or (spawn
    // refused, restart ok), and the restart never kills a spawned PTY.
    let inst = Instance::builder().build();
    let project = inst.path("src/w");
    // Adding the project autostarts the first core.
    inst.add_folder(&project);
    let block_exe = inst.helper("zk-test-block");
    let mut daemon = inst.daemon();
    let mut outcomes = [0usize; 2];
    for race in 0..RACES {
        let block = BlockHandle::new(&inst);
        let spawn_params = json!({"cwd": s(&project), "argv": [s(&block_exe), block.arg()]});
        let barrier = Arc::new(Barrier::new(2));
        let mut spawner = RawConn::connect_as(inst.socket(), "cli").expect("spawn link");
        let mut restarter = RawConn::connect_as(inst.socket(), "cli").expect("restart link");
        let spawn = thread::spawn({
            let barrier = Arc::clone(&barrier);
            move || {
                barrier.wait();
                spawner.call("terminal.new", spawn_params)
            }
        });
        let restart = thread::spawn({
            let barrier = Arc::clone(&barrier);
            move || {
                barrier.wait();
                restarter.call("core.restart", json!({"if_idle": true}))
            }
        });
        let (spawned, terminal) = outcome(spawn.join().expect("spawn thread"), "spawn");
        let (restarted, _) = outcome(restart.join().expect("restart thread"), "restart");
        match (spawned, restarted) {
            (true, false) => {
                let terminal = terminal.expect("the new terminal");
                let pid = wait_for("the spawned PTY", PATIENCE, || blocked(&inst, &block).pop());
                assert!(daemon.is_alive(), "race {race}: the busy core keeps serving");
                assert!(
                    procs::alive(pid.0, pid.1),
                    "race {race}: the spawned PTY {} runs",
                    pid.0
                );
                inst.cli()
                    .args([
                        "terminal",
                        "close",
                        terminal["id"].as_str().expect("terminal id"),
                        "--force",
                    ])
                    .run()
                    .assert_ok();
                block.release();
                eventually("the terminal gone", PATIENCE, || {
                    daemon.core_status()["live_terminals"] == 0
                });
                outcomes[0] += 1;
            }
            (false, true) => {
                daemon.wait_exit(PATIENCE);
                assert_eq!(blocked(&inst, &block), [], "race {race}: nothing was launched");
                drop(block);
                daemon = inst.start_daemon_direct();
                outcomes[1] += 1;
            }
            other => panic!("race {race}: (spawn ok, restart ok) = {other:?}: {}", inst.core_log()),
        }
    }
    eprintln!(
        "upgrade: {RACES} races, (spawn ok, restart busy) {}, (spawn refused, restart ok) {}",
        outcomes[0], outcomes[1]
    );
}

fn copy_tree(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir(to).expect("create dir");
        for entry in std::fs::read_dir(from).expect("read dir").flatten() {
            copy_tree(&entry.path(), &to.join(entry.file_name()));
        }
    } else {
        std::fs::copy(from, to).expect("copy");
    }
}

/// An old build in its versioned dir, as a launcher left it: the binary under test with bytes appended, so the same
/// code is another build.
fn old_build(inst: &Instance) -> (PathBuf, String) {
    let source = inst.zookeepr();
    let name = source.file_name().expect("exe name");
    let staging = inst.path("test/old-build");
    std::fs::create_dir_all(&staging).expect("old build dir");
    let exe = staging.join(name);
    std::fs::copy(&source, &exe).expect("copy zookeepr");
    // Windows: the files it loads from its own dir.
    let install = source.parent().expect("install dir");
    for entry in std::fs::read_dir(install).expect("install dir").flatten() {
        let file = entry.file_name();
        if file == "conpty" || Path::new(&file).extension().is_some_and(|e| e == "dll") {
            copy_tree(&entry.path(), &staging.join(file));
        }
    }
    std::fs::OpenOptions::new()
        .append(true)
        .open(&exe)
        .and_then(|mut file| file.write_all(b"an older build"))
        .expect("append to the old binary");
    let out = inst.command(&exe).arg("--version").output().expect("old --version");
    let version = String::from_utf8(out.stdout).expect("UTF-8 version");
    let build = version.trim().strip_prefix("zookeepr ").expect("a build").to_owned();
    let dir = inst.layout().core.join(build.replace('+', "-"));
    std::fs::create_dir_all(&inst.layout().core).expect("core dir");
    // Copied, not renamed: Windows holds the exe that just ran a moment longer than its process.
    copy_tree(&staging, &dir);
    (dir.join(name), build)
}

/// The pid of the fake agent running in terminal `t`.
fn agent_pid(inst: &Instance, t: &str) -> u64 {
    wait_for("the fake agent", PATIENCE, || {
        inst.fake()
            .launches()
            .iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
            .and_then(|l| l["pid"].as_u64())
    })
}

/// Runs `zookeepr <args>` from inside the terminal of fake agent `pid`, and returns what it did.
fn in_terminal(inst: &Instance, pid: u64, args: &str) -> Value {
    let done = inst.fake().cli_calls(pid).len();
    inst.fake().ctl(pid).send(&format!("cli {args}"));
    let call = wait_for(&format!("`zookeepr {args}` in the terminal"), PATIENCE, || {
        inst.fake().cli_calls(pid).get(done).cloned()
    });
    assert_eq!(call["exit"], 0, "{call}");
    call
}

#[test]
fn old_terminals_use_the_serving_build() {
    // AC-UPG-15: after an upgrade, a terminal the old core started runs the CLI, the session hook and the usage
    // reporter of the new core's build, and `core restart` typed in it keeps that build.
    const U: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script("hold.zkfake", "wait ctl\n");
    let (old_exe, old_build) = old_build(&inst);
    // The old binary speaks the old protocol wherever it runs: as the core and inside that core's terminals.
    let (child, old) = start_core(&inst, &old_exe, &format!("{}@{old_build}", old_proto()));
    assert_eq!(old.build, old_build);

    let old_cli = |args: &[&str]| {
        inst.cli()
            .env("ZOOKEEPR_TEST_PROTO", old_proto())
            .args(args.iter().copied())
            .run()
            .assert_ok()
            .clone()
    };
    let project = inst.path("src/w");
    std::fs::create_dir_all(&project).expect("project dir");
    old_cli(&["project", "add", "--folder", s(&project)]);
    // A shell tab with an agent typed into it (session hook), and an agent tab (injected statusline).
    let shell = old_cli(&["terminal", "new", "--cwd", s(&project)])["id"]
        .as_str()
        .expect("terminal id")
        .to_owned();
    old_cli(&["terminal", "send", &shell, s(&inst.helper("claude"))]);
    let typed = agent_pid(&inst, &shell);
    let spawned = old_cli(&["agent", "spawn", "claude", "--cwd", s(&project)])["terminal"]["id"]
        .as_str()
        .expect("terminal id")
        .to_owned();
    let spawned = agent_pid(&inst, &spawned);

    // The upgrade: the new build takes over; the holder keeps the terminals.
    inst.cli().args(["core", "restart"]).run().assert_ok();
    reap(child);
    let new = assert_current_core(&inst, &old);
    assert_ne!(new.build, old.build);
    let serving = format!("zookeepr {}", new.build);

    let status = in_terminal(&inst, typed, "status");
    let status: Value = serde_json::from_str(status["stdout"].as_str().expect("stdout")).expect("JSON");
    assert_eq!(status["result"]["core"]["pid"], new.pid, "{status}");
    let version = in_terminal(&inst, typed, "--version");
    assert_eq!(version["stdout"].as_str().map(str::trim), Some(serving.as_str()));

    TestApp::connect(&inst).set_up_agents();
    inst.fake().ctl(typed).send(&format!("session hook {U}"));
    wait_for("the session the old terminal's hook reports", PATIENCE, || {
        let records = inst.workspace_json()?;
        let record = records["terminals"]
            .as_array()?
            .iter()
            .find(|r| r["id"] == shell.as_str())?;
        (record["typed_agent"]["session_id"] == U).then_some(())
    });

    let mut app = TestApp::connect(&inst);
    app.subscribe();
    let limits = r#"{"rate_limits":{"five_hour":{"used_percentage":23.5,"resets_at":4102444800}}}"#;
    let quoted = limits.replace('"', "\\\"");
    inst.fake().ctl(spawned).send(&format!("statusline \"{quoted}\""));
    app.until("usage.changed from the old terminal's statusline", |app| {
        app.events.iter().any(|e| {
            matches!(&e.body, EventBody::UsageChanged { readings, .. }
                if readings.to_string().contains("claude_statusline") || readings.to_string().contains("ClaudeStatusline"))
        })
    });
    drop(app);

    in_terminal(&inst, typed, "core restart");
    let again = inst.daemon();
    assert!(!again.same_process(&new), "restarted");
    assert_eq!(
        (&again.build, again.proto),
        (&new.build, u64::from(PROTO)),
        "the build that was serving"
    );
    let version = in_terminal(&inst, typed, "--version");
    assert_eq!(version["stdout"].as_str().map(str::trim), Some(serving.as_str()));

    // The named build is gone (deleted, quarantined): the terminals' copy, an old build, serves nothing itself.
    let terminal_bin = inst.layout().state.join("terminal-bin");
    let gone = inst.path("test/gone").join("zookeepr");
    std::fs::write(terminal_bin.join("serving"), s(&gone)).expect("repoint");
    let copy = terminal_bin.join(format!("zookeepr{}", std::env::consts::EXE_SUFFIX));
    let run = |args: &[&str]| {
        let out = inst.command(&copy).args(args).output().expect("run the copy");
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(3), "{args:?}: {stderr}");
        assert!(stderr.contains(s(&gone)), "{args:?}: {stderr}");
        out.stdout
    };
    // A JSON command answers like any other that cannot reach the core; a hook's or reporter's verb says nothing.
    let answer: Value = serde_json::from_slice(&run(&["core", "restart"])).expect("an envelope");
    assert_eq!(
        (&answer["ok"], &answer["error"]["code"]),
        (&json!(false), &json!("unavailable"))
    );
    for hidden in [["agent", "report-session"], ["usage", "report-claude"]] {
        assert_eq!(run(&hidden), b"", "{hidden:?}");
    }
    assert!(inst.daemon().same_process(&again), "the serving core is untouched");
}

/// The `term.banner.action:*` id the app's state shows, if any.
fn banner_action(state: &Value) -> Option<String> {
    state["ids"].as_array()?.iter().find_map(|i| {
        let id = i["id"].as_str()?;
        (i["visible"] == true && id.starts_with("term.banner.action:")).then(|| id.to_owned())
    })
}

#[test]
fn app_restarts_mismatched_core() {
    // AC-UPG-11 (e2e): the app is refused by a core of another protocol and stays in Mismatch with the update banner,
    // nothing attached; once the user confirms, `core.restart {if_idle:false}` stops the old core, the app's build is
    // autostarted and the app connects.
    let inst = Instance::builder().build();
    let block = BlockHandle::new(&inst);
    let (child, old) = start_old_core(&inst);
    let terminal = old_terminal(&inst, &block);
    let mut app = AppDriver::launch(&inst);
    let state = app.wait(json!({"path": "$.phase", "eq": "refused"}));
    let state = if banner_action(&state).is_some() {
        state
    } else {
        app.wait(json!({"path": "$.banners", "contains": "update"}))
    };
    assert_eq!(state["banners"], json!(["update"]), "{state:#}");
    assert_eq!(state["tabs"], json!([]), "nothing attached: {state:#}");
    let status = inst
        .cli()
        .env("ZOOKEEPR_TEST_PROTO", old_proto())
        .args(["core", "status"])
        .run();
    assert_eq!(
        status.assert_ok()["app_attached"],
        false,
        "the refused app holds no role"
    );
    assert!(old.is_alive(), "no restart before consent");

    let action = banner_action(&state).expect("the update banner's action");
    app.click(&action);
    let state = app.wait(json!({"path": "$.phase", "eq": "connected"}));
    reap(child);
    assert!(!old.is_alive());
    let new = assert_current_core(&inst, &old);
    assert_eq!(state["core_pid"], new.pid, "{state:#}");
    // D41: the old core's terminal was left lost and comes back with the new core.
    eventually("the old core's terminal resumed", PATIENCE, || {
        let list = inst.cli().args(["terminal", "list"]).run().assert_ok().clone();
        list.as_array()
            .and_then(|l| l.iter().find(|t| t["id"] == terminal.as_str()))
            .is_some_and(|t| t["running"] == true)
    });
    eventually("the app is attached", PATIENCE, || {
        new.core_status()["app_attached"] == true
    });
    drop(app);
    drop(block);
}
