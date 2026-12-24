//! INT-15 tray lifecycle (M1.U23, M1.U24; D12): the real app (`AppDriver`, `--e2e-control stdio`) against one real
//! daemon in an isolated `<h>`. Tray-only mode stays connected and shows what arrived meanwhile (AC-CORE-41), Quit
//! leaves the cores running (AC-CORE-42), Quit and stop all stops them and brings what ran back (AC-CORE-43), no tray host makes close quit
//! (AC-CORE-44), and the login command line starts tray-only and connects (AC-CORE-45). The CLI form of tray-only
//! mode: `zookeepr status` and `zookeepr terminal new` from a terminal (AC-CORE-51, M3.C1).
//!
//! On Linux the tray is the app's real StatusNotifierItem on a `FakeSessionBus` (its watcher is the tray host);
//! Windows uses the recorded tray, whose host is always present. `dbus-daemon` is required on Linux.
//!
//! It drives `target/e2e/bin/` (`just e2e-build`), so it runs only with the `int-tests` feature (`just test-int`).
#![cfg(all(feature = "int-tests", any(target_os = "linux", windows)))]

use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_app::vm::autostart::{self, BACKGROUND_FLAG};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::fake_harness::launch_argv;
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{BlockHandle, Instance, PATIENCE, TestApp, eventually, procs, wait_for};

const TWO_SECONDS: Duration = Duration::from_secs(2);

/// The tray host: a `FakeSessionBus` with its watcher on Linux, the recorded tray on Windows.
#[cfg(target_os = "linux")]
struct Host(zookeepr_testkit::bus::FakeSessionBus);
#[cfg(windows)]
struct Host;

impl Host {
    #[cfg(target_os = "linux")]
    fn start() -> Host {
        Host(zookeepr_testkit::bus::FakeSessionBus::start().expect("INT-15 needs dbus-daemon for the tray host"))
    }

    #[cfg(windows)]
    fn start() -> Host {
        Host
    }

    #[cfg(target_os = "linux")]
    fn env(&self) -> Vec<(String, String)> {
        vec![self.0.env()]
    }

    #[cfg(windows)]
    fn env(&self) -> Vec<(String, String)> {
        Vec::new()
    }
}

fn launch(inst: &Instance, host: &Host, args: &[&str]) -> AppDriver {
    AppDriver::launch_env(inst, args, &host.env())
}

fn connected(app: &mut AppDriver) -> Value {
    app.wait(json!({"path": "$.phase", "eq": "connected"}))
}

/// A live `zk-test-block` terminal created over the wire by a `cli` connection.
fn block_terminal(inst: &Instance, block: &BlockHandle) -> String {
    let exe = inst.helper("zk-test-block");
    TestApp::connect_as(inst, "cli").terminal(&[exe.to_str().expect("UTF-8"), &block.arg()], None)
}

/// The app exits 0 within 2 s through the tray lifecycle.
fn assert_quits(app: &mut AppDriver) {
    let status = app.wait_exit(TWO_SECONDS).expect("the app exits within 2 s");
    assert!(status.success(), "{status}");
}

/// The state of `id`'s record in `workspace.json`.
fn record_state(inst: &Instance, id: &str) -> Value {
    let ws = inst.workspace_json().expect("workspace.json");
    ws["terminals"]
        .as_array()
        .and_then(|ts| ts.iter().find(|t| t["id"] == id))
        .map(|t| t["state"].clone())
        .unwrap_or_else(|| panic!("{id} is not in workspace.json: {ws}"))
}

/// AC-CORE-41: closed to the tray, the app's connection stays (`status` reports it attached, unfocused, with no
/// visible terminal); a terminal created meanwhile is a tab once Open is chosen, over the same bridge.
#[test]
fn tray_only_stays_connected() {
    let inst = Instance::builder().build();
    let host = Host::start();
    let mut app = launch(&inst, &host, &[]);
    connected(&mut app);
    let bridges = app.bridges();
    app.window_close();
    app.wait(json!({"path": "$.window_open", "eq": false}));

    let mut status = RawConn::connect_as(inst.socket(), "cli").expect("status connection");
    let reply = match status.call("status", json!({})).expect("status") {
        zookeepr_proto::msg::Reply::Ok(v) => v,
        other => panic!("status: {other:?}"),
    };
    assert_eq!(reply["core"]["app_attached"], true, "{reply}");
    assert_eq!(reply["app"]["focused"], false, "{reply}");
    assert!(reply["app"].get("visible_terminal").is_none(), "{reply}");
    assert_eq!(inst.daemon().core_status()["app_attached"], true);

    let block = BlockHandle::new(&inst);
    let id = block_terminal(&inst, &block);
    app.tray("open");
    app.wait(json!({"path": "$.window_open", "eq": true}));
    let state = app.wait(json!({"path": "$.tabs[0].id", "eq": id}));
    assert_eq!(state["tabs"].as_array().map(Vec::len), Some(1), "{state:#}");
    assert_eq!(app.bridges(), bridges, "no reconnect");
}

/// AC-CORE-51: closed to the tray, `zookeepr status` in a terminal reports the app attached, unfocused, with no
/// visible terminal; `zookeepr terminal new` is a tab once Open is chosen, over the same bridge.
#[test]
fn tray_only_cli_status_and_new() {
    let inst = Instance::builder().build();
    let host = Host::start();
    let mut app = launch(&inst, &host, &[]);
    connected(&mut app);
    let bridges = app.bridges();
    app.window_close();
    app.wait(json!({"path": "$.window_open", "eq": false}));

    let block = BlockHandle::new(&inst);
    let caller = block_terminal(&inst, &block);
    let managed = || {
        inst.cli()
            .env("ZOOKEEPR_SOCKET", inst.socket().to_str().expect("UTF-8"))
            .env("ZOOKEEPR_TERMINAL_ID", caller.as_str())
    };
    let status = managed().arg("status").run().assert_ok().clone();
    assert_eq!(status["core"]["app_attached"], true, "{status}");
    assert_eq!(status["app"]["focused"], false, "{status}");
    assert!(status["app"].get("visible_terminal").is_none(), "{status}");
    assert_eq!(status["caller"]["terminal"], caller.as_str());

    let exe = inst.helper("zk-test-block");
    let created = managed()
        .args(["terminal", "new", "--", exe.to_str().expect("UTF-8"), &block.arg()])
        .run()
        .assert_ok()
        .clone();
    let id = created["id"].as_str().expect("id").to_owned();
    assert_eq!(created["focused"], false);
    app.tray("open");
    app.wait(json!({"path": "$.window_open", "eq": true}));
    // The caller's tab, then the new one.
    let state = app.wait(json!({"path": "$.tabs[1].id", "eq": id}));
    assert_eq!(state["tabs"][0]["id"], caller.as_str(), "{state:#}");
    assert_eq!(app.bridges(), bridges, "no reconnect");
}

/// AC-CORE-42: Quit exits 0 within 2 s and every bridge exits; the core keeps its pid and live terminals.
#[test]
fn quit_leaves_cores_running() {
    let inst = Instance::builder().build();
    let host = Host::start();
    let mut app = launch(&inst, &host, &[]);
    connected(&mut app);
    let block = BlockHandle::new(&inst);
    block_terminal(&inst, &block);
    let core = inst.daemon();
    let bridges: Vec<(u32, u64)> = app
        .bridges()
        .into_iter()
        .map(|(_, pid)| (pid, procs::start_time(pid).expect("a live bridge")))
        .collect();
    assert!(!bridges.is_empty());
    app.tray("quit");
    assert_quits(&mut app);
    for (pid, start) in bridges {
        eventually("the bridge exits", TWO_SECONDS, || !procs::alive(pid, start));
    }
    let after = inst.daemon();
    assert!(after.same_process(&core), "Quit stops no core");
    let status = after.core_status();
    assert_eq!(
        (status["live_terminals"].clone(), status["app_attached"].clone()),
        (json!(1), json!(false))
    );
}

/// AC-CORE-43, AC-MODAL-40: `Quit, keep them running` of the question leaves the core and its terminals as they are; the
/// confirmed stop ends them, the app exits, and the next app start resumes them in their tabs (AC-RESUME-39).
#[test]
fn quit_and_stop_all_stops_cores() {
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
    let host = Host::start();
    let mut app = launch(&inst, &host, &[]);
    connected(&mut app);
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let mut cli = TestApp::connect_as(&inst, "cli");
    let cwd = dir.to_str().expect("UTF-8");
    let spawned = cli.ok("agent.spawn", json!({"harness": "claude", "cwd": cwd}));
    let agent = spawned["terminal"]["id"].as_str().expect("a terminal").to_owned();
    let shell = cli.ok("terminal.new", json!({"cwd": cwd}))["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    drop(cli);
    let launches = || {
        let all = inst.fake().launches().into_iter();
        all.filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == agent.as_str() && l["mode"] != "help")
            .collect::<Vec<_>>()
    };
    wait_for("the agent", PATIENCE, || (launches().len() == 1).then_some(()));
    let core = inst.daemon();
    let ask = |app: &mut AppDriver| {
        app.window_close();
        app.wait(json!({"path": "$.window_open", "eq": false}));
        app.tray("quit_and_stop");
        // From the tray with the window closed, the confirmation opens the window first.
        let says = "1 agent and 1 other terminal end. The agent comes back with its conversation at the next start. \
                    Everything else running in a terminal is lost.";
        app.wait(json!({"path": "$.dialog.body", "eq": says}));
        assert!(core.is_alive(), "nothing stopped before the answer");
    };

    ask(&mut app);
    app.click("dialog.btn:alternate");
    assert_quits(&mut app);
    assert!(inst.daemon().same_process(&core), "the plain Quit stops no core");
    assert_eq!(inst.daemon().core_status()["live_terminals"], 2);

    let mut app = launch(&inst, &host, &[]);
    connected(&mut app);
    ask(&mut app);
    app.click("dialog.btn:action");
    assert_quits(&mut app);
    eventually("the core exits", TWO_SECONDS, || !core.is_alive());
    for id in [&agent, &shell] {
        assert_eq!(record_state(&inst, id), json!({"type": "lost"}));
    }

    let mut app = launch(&inst, &host, &[]);
    connected(&mut app);
    let resumed = wait_for("the resumed agent", PATIENCE, || launches().get(1).cloned());
    assert_eq!(
        launch_argv(&resumed),
        ["--resume", spawned["session_id"].as_str().expect("a session")]
    );
    eventually("both tabs back", PATIENCE, || {
        [&agent, &shell]
            .iter()
            .all(|id| record_state(&inst, id)["type"] == "running")
    });
    app.tray("quit");
    assert_quits(&mut app);
}

/// AC-CORE-44: with no StatusNotifierWatcher on the session bus, closing the window quits the app (0, within 2 s)
/// and the core keeps running with its terminals.
#[cfg(target_os = "linux")]
#[test]
fn no_sni_host_close_quits() {
    let inst = Instance::builder().build();
    let mut host = Host::start();
    host.0.remove_host();
    let mut app = launch(&inst, &host, &[]);
    let state = connected(&mut app);
    assert_eq!(state["tray"]["host"], false, "{state:#}");
    let block = BlockHandle::new(&inst);
    block_terminal(&inst, &block);
    let core = inst.daemon();
    app.window_close();
    assert_quits(&mut app);
    let after = inst.daemon();
    assert!(after.same_process(&core), "the core keeps running");
    assert_eq!(after.core_status()["live_terminals"], 1);
}

/// The login registration's command line under `<h>/autostart/`: the executable and its arguments.
fn login_command(inst: &Instance) -> (String, Vec<String>) {
    let dir = inst.path(autostart::ISOLATED_DIR);
    if cfg!(windows) {
        let text = std::fs::read_to_string(dir.join(autostart::RUN_FILE)).expect("the Run value stand-in");
        let rest = text.trim().strip_prefix('"').expect("a quoted exe");
        let (exe, args) = rest.split_once('"').expect("the closing quote");
        (exe.to_owned(), args.split_whitespace().map(str::to_owned).collect())
    } else {
        let text = std::fs::read_to_string(dir.join(autostart::DESKTOP_FILE)).expect("the desktop entry");
        let exec = text
            .lines()
            .find_map(|l| l.strip_prefix("Exec="))
            .expect("an Exec line");
        let mut words = exec.split_whitespace().map(str::to_owned);
        let exe = words.next().expect("the exe");
        (exe, words.collect())
    }
}

/// AC-CORE-45: the app started with the login registration's exact command line creates no window and connects
/// to the native core, autostarting it.
#[test]
fn login_launch_is_tray_only() {
    let inst = Instance::builder().build();
    let host = Host::start();
    // A first start registers the login launch; then nothing runs.
    let mut app = launch(&inst, &host, &[]);
    connected(&mut app);
    app.tray("quit");
    assert_quits(&mut app);
    inst.cli().args(["core", "stop"]).run().assert_ok();
    assert!(inst.try_daemon().is_none());

    let (exe, args) = login_command(&inst);
    let installed = inst
        .path("install")
        .join(format!("zookeepr-app{}", std::env::consts::EXE_SUFFIX));
    assert_eq!(
        std::path::PathBuf::from(&exe),
        installed,
        "the registration starts the installed app"
    );
    assert_eq!(args, [BACKGROUND_FLAG], "the login arguments");
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut app = launch(&inst, &host, &args);
    let state = connected(&mut app);
    assert_eq!(state["window_open"], false, "no window: {state:#}");
    assert_eq!(state["window"], Value::Null, "{state:#}");
    let core = inst.daemon();
    assert_eq!(state["core_pid"], core.pid, "autostarted and connected: {state:#}");
    assert!(
        state["platform_log"]
            .as_array()
            .is_some_and(|l| !l.contains(&json!({"window": "shown"}))),
        "{state:#}"
    );
    app.tray("quit");
    assert_quits(&mut app);
}
