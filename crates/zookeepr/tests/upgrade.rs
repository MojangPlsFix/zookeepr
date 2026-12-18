//! Upgrades against real daemons (M5.D1; D11, RA-F6, PLAN §Upgrades): spawns racing `restart_if_idle` are never
//! killed (AC-UPG-09 e2e), and a core of another protocol is driven through the stable management envelope by the
//! current CLI (AC-UPG-12) and the current app (AC-UPG-11 e2e). An "old" core is the current binary started directly
//! with `ZOOKEEPR_TEST_PROTO=<proto − 1>`. Helpers and the app come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::{Arc, Barrier};
use std::thread;

use serde_json::{Value, json};
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{BlockHandle, DaemonHandle, Instance, PATIENCE, eventually, procs, wait_for};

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
    let n = inst.next_id();
    let log = std::fs::File::create(inst.path(&format!("test/old-serve-{n}.log"))).expect("old serve log");
    let child = inst
        .command(inst.zookeepr())
        .args(["core", "serve"])
        .envs(inst.bootstrap().iter().map(|(k, v)| (k, v)))
        .env("ZOOKEEPR_TEST_PROTO", old_proto())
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
