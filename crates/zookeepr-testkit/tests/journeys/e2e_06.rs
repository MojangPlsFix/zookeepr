//! E2E-06 · Upgrade and Restart core: the protocol-mismatch steps (M2.X4) here, the guarded `restart_if_idle`
//! steps (M5.X1) in `e2e_06/restart.rs`.
//!
//! An "old" core is the current binary started directly with `ZOOKEEPR_TEST_PROTO=<proto − 1>` (another protocol)
//! or `ZOOKEEPR_TEST_BUILD=0.0.1+0ld0ld00` (another build of the same protocol); the app and the CLI are the
//! current build.

use std::process::{Child, Stdio};

use serde_json::{Value, json};
use zookeepr_proto::handshake::PROTO;
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::{
    BlockHandle, DaemonHandle, Instance, PATIENCE, eventually, journey, procs, wait_for, zk_journey,
};

use super::app_steps::{connection_banners, copy, shows, wait_no_connection_banner};

/// The protocol the old core speaks.
fn old_proto() -> String {
    (PROTO - 1).to_string()
}

/// An old core of another protocol: `core serve` with the instance's bootstrap and `ZOOKEEPR_TEST_PROTO=<proto − 1>`,
/// once `core status` (through the management envelope) reports it.
fn start_old_core(inst: &Instance) -> (Child, DaemonHandle) {
    let (child, handle) = start_core_with(inst, &inst.zookeepr(), &[("ZOOKEEPR_TEST_PROTO", old_proto())]);
    assert_eq!(handle.proto, u64::from(PROTO - 1), "the old core's proto");
    (child, handle)
}

/// `<exe> core serve` with the instance's bootstrap and `env`, once `core status` reports it.
fn start_core_with(inst: &Instance, exe: &std::path::Path, env: &[(&str, String)]) -> (Child, DaemonHandle) {
    let n = inst.next_id();
    let log = std::fs::File::create(inst.path(&format!("test/old-serve-{n}.log"))).expect("old serve log");
    let child = inst
        .command(exe)
        .args(["core", "serve"])
        .envs(inst.bootstrap().iter().map(|(k, v)| (k, v)))
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(log.try_clone().expect("clone log"))
        .stderr(log)
        .spawn()
        .expect("spawn the old core");
    procs::own(child.id());
    journey::record(
        "spawn",
        json!({"pid": child.id(), "argv": ["zookeepr", "core", "serve"], "env": env}),
    );
    let pid = child.id();
    let handle = wait_for("the old core to serve", PATIENCE, || {
        DaemonHandle::from_status(inst).filter(|d| d.pid == pid)
    });
    (child, handle)
}

/// Reaps the old core once it exited on its own.
fn reap(mut child: Child) {
    let status = child.wait().expect("wait for the old core");
    procs::disown(child.id());
    journey::record("exit", json!({"pid": child.id(), "code": status.code()}));
}

/// A live terminal on the old core, created by a CLI that speaks its protocol.
fn old_terminal(inst: &Instance, block: &BlockHandle) -> String {
    terminal_with(inst, block, &[("ZOOKEEPR_TEST_PROTO", old_proto())])
}

/// A live `zk-test-block` terminal in the instance's `project` folder, through a CLI with `env`.
fn terminal_with(inst: &Instance, block: &BlockHandle, env: &[(&str, String)]) -> String {
    let block_exe = inst.helper("zk-test-block");
    // A terminal belongs to a project (2026-12-14), added through the old protocol as well.
    let project = inst.base().join("project");
    std::fs::create_dir_all(&project).expect("project dir");
    let project = project.to_str().expect("UTF-8");
    let cli = || {
        let mut cli = inst.cli();
        for (k, v) in env {
            cli = cli.env(k, v);
        }
        cli
    };
    cli().args(["project", "add", "--folder", project]).run().assert_ok();
    let created = cli()
        .args([
            "terminal",
            "new",
            "--cwd",
            project,
            "--",
            block_exe.to_str().expect("UTF-8"),
            &block.arg(),
        ])
        .run();
    created.assert_ok()["id"].as_str().expect("terminal id").to_owned()
}

zk_journey! {
    id = "E2E-06", milestone = "M2", platforms = "linux,windows", tier = "fast",
    fn e2e_06_protocol_mismatch(j) {
        let inst = j.instance(|b| b);
        let block = BlockHandle::new(&inst);

        j.step(
            "the current CLI drives an old core through the envelope: status, stop",
            &["AC-PROTO-11", "AC-UPG-12"],
            || {
                let (child, old) = start_old_core(&inst);
                let status = inst.cli().args(["core", "status"]).run().assert_ok().clone();
                assert_eq!((status["running"].clone(), status["pid"].clone()), (json!(true), json!(old.pid)), "{status}");
                assert_eq!(status["build"], old.build.as_str(), "{status}");
                let stopped = inst.cli().args(["core", "stop"]).run().assert_ok().clone();
                assert_eq!(stopped["stopped"], true, "{stopped}");
                reap(child);
                assert!(!old.is_alive());
            },
        );

        let (child, old) = start_old_core(&inst);
        let terminals = [old_terminal(&inst, &block), old_terminal(&inst, &block)];

        j.step(
            "the current CLI: proto_mismatch with the restart hint; --if-idle is busy and the pid stays",
            &["AC-PROTO-14", "AC-CLI-06", "AC-UPG-10", "AC-PROTO-10"],
            || {
                let out = inst.cli().args(["project", "list"]).run();
                let err = out.assert_err("proto_mismatch").clone();
                assert!(err["hint"].as_str().is_some_and(|h| h.contains("zookeepr core restart")), "{err}");
                let busy = inst.cli().args(["core", "restart", "--if-idle"]).run();
                busy.assert_err("busy");
                assert_eq!(inst.daemon().pid, old.pid, "the pid is unchanged");
                assert_eq!(inst.cli().args(["core", "status"]).run().assert_ok()["live_terminals"], 2);
            },
        );

        let mut app = AppDriver::launch(&inst);
        let restart_label = copy("restart_core_action").replace("{n}", "2");
        j.step(
            "the app is refused: Mismatch, the update banner with the live-terminal count, nothing attached",
            &["AC-STATE-13", "AC-UPG-11", "AC-PROTO-10"],
            || {
                let state = app.wait(json!({"path": "$.phase", "eq": "refused"}));
                let state = if shows(&state, "term.banner:update") {
                    state
                } else {
                    app.wait(json!({"path": "$.banners", "contains": "update"}))
                };
                assert_eq!(state["banners"], json!(["update"]), "{state:#}");
                assert!(shows(&state, &format!("term.banner.action:{restart_label}")), "{state:#}");
                assert_eq!(state["tabs"], json!([]), "nothing attached: {state:#}");
                assert_eq!(state["rail"][0]["id"], "native", "the environment stays listed: {state:#}");
                assert_eq!(inst.daemon().pid, old.pid, "no restart before consent");
                assert_eq!(inst.cli().args(["core", "status"]).run().assert_ok()["live_terminals"], 2);
            },
        );

        j.step(
            "confirm: the old core commits its terminals lost and stops, the app's build autostarts and the app connects",
            &["AC-UPG-11", "AC-UPG-10", "AC-UPG-01"],
            || {
                app.click(&format!("term.banner.action:{restart_label}"));
                let state = app.wait(json!({"path": "$.phase", "eq": "connected"}));
                let state = if connection_banners(&state).is_empty() { state } else { wait_no_connection_banner(&mut app) };
                reap(child);
                assert!(!old.is_alive());
                // The old core committed both records `lost` before it exited (AC-CORE-18). The new core rewrites
                // workspace.json at once (`pending`, then `running`), so the old core's final write is read from the
                // log both share: its drain changed both records, and the new core found none left running to
                // reconcile (which a missing commit would have left for it).
                let log = inst.core_log();
                let after = log
                    .split_once("committed final terminal states kind=Restart terminals=2")
                    .unwrap_or_else(|| panic!("the old core's final commit: {log}"))
                    .1;
                assert!(!after.contains("reconciled the previous run's terminals"), "{log}");
                let new = inst.daemon();
                assert_eq!(new.proto, u64::from(PROTO), "the app's protocol");
                assert_eq!(state["core_pid"], new.pid, "{state:#}");
                assert_eq!(inst.serve_processes().len(), 1, "exactly one core serve for <h>");
                let exe = new.exe().expect("the new core's image");
                let versioned = exe.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned());
                assert!(
                    exe.starts_with(&inst.layout().core) && versioned == Some(new.build.replace('+', "-")),
                    "the new core ({}) runs from its versioned copy: {}",
                    new.build,
                    exe.display()
                );
                // D41 (AC-RESUME-08): the restart left the old core's terminals lost, the new core plans them `pending`
                // and resumes them, so they run again.
                eventually("the old core's terminals are resumed", PATIENCE, || {
                    let list = inst.cli().args(["terminal", "list"]).run().assert_ok().clone();
                    terminals.iter().all(|id| {
                        let record = list
                            .as_array()
                            .and_then(|l| l.iter().find(|t| t["id"] == id.as_str()))
                            .unwrap_or_else(|| panic!("{id} lost across the restart: {list}"));
                        record["running"] == Value::Bool(true)
                    })
                });
                eventually("the app is attached", PATIENCE, || new.core_status()["app_attached"] == true);
            },
        );
        drop(app);
        drop(block);
        inst.assert_sentinels_untouched();
    }
}

#[path = "e2e_06/restart.rs"]
mod restart;
