//! INT-15 tray lifecycle (M1.U23, M1.U24; D12): the real app (`AppDriver`, `--e2e-control stdio`) against one real
//! daemon in an isolated `<h>`. Tray-only mode stays connected and shows what arrived meanwhile (AC-CORE-41);
//! `Quit zookeepr` stops the core and brings what ran back (AC-CORE-43); a crash of the app (AC-CORE-42) and a close without a
//! tray host (AC-CORE-44) stop nothing, and the login command line starts tray-only and connects (AC-CORE-45). The CLI form of tray-only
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
use zookeepr_testkit::{BlockHandle, Instance, PATIENCE, TestApp, eventually, wait_for};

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

/// AC-CORE-42: an app that is killed (a crash, the Task Manager) takes its bridges with it, and nothing else: the core, its
/// PTY holders and the terminals are the same processes afterwards, and the next app shows them.
#[test]
fn a_killed_app_leaves_everything_running() {
    let inst = Instance::builder().build();
    let host = Host::start();
    let mut app = launch(&inst, &host, &[]);
    connected(&mut app);
    let block = BlockHandle::new(&inst);
    let id = block_terminal(&inst, &block);
    let core = inst.daemon();
    let holders = || inst.holder_processes().iter().map(|p| p.pid).collect::<Vec<_>>();
    let held = holders();
    assert!(!held.is_empty());
    app.kill();
    let after = inst.daemon();
    assert!(after.same_process(&core), "the app's end stops no core");
    assert_eq!(holders(), held);
    let status = after.core_status();
    assert_eq!(status["live_terminals"], 1, "{status}");
    app.relaunch();
    connected(&mut app);
    let state = app.wait(json!({"path": "$.tabs[0].id", "eq": id}));
    assert_eq!(state["core_pid"], core.pid, "{state:#}");
}

/// Waits until the shell of `id` is at rest: nothing in front of it, which `Quit zookeepr` would ask about. On Unix only once
/// it has printed `word`-42, for its startup files run programs, not all the time. PowerShell runs none here, and a line
/// typed before its prompt can get lost.
fn at_rest(cli: &mut TestApp, id: &str, word: &str) {
    let alone = |cli: &mut TestApp| {
        let list = cli.ok("terminal.list", json!({}));
        let mut tabs = list.as_array().expect("a list").iter();
        tabs.any(|t| t["id"] == id && t["running"] == true && t.get("foreground").is_none())
    };
    if cfg!(unix) {
        cli.ok(
            "terminal.send",
            json!({"id": id, "text": format!("echo {word}-$((6*7))")}),
        );
        eventually("the shell's answer", PATIENCE, || {
            let screen = cli.ok("terminal.read", json!({"id": id}));
            screen["text"]
                .as_str()
                .is_some_and(|text| text.contains(&format!("{word}-42")))
        });
    }
    eventually("the shell at rest", PATIENCE, || alone(cli));
}

/// AC-CORE-43, AC-MODAL-40, AC-RESUME-39: with an idle agent, a shell at its prompt and a running program, `Quit zookeepr`
/// asks about the program alone. `Quit, keep them running` leaves everything; `Quit` ends it, and the next start brings the
/// agent back with its conversation, and the shell and the program's tab as shells. With nothing to lose it asks no more.
#[test]
fn quit_stops_everything_and_the_next_start_brings_it_back() {
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake()
        .script("hold.zkfake", "emit 7501 state=idle app=claude\nwait ctl\n");
    let host = Host::start();
    let mut app = launch(&inst, &host, &[]);
    connected(&mut app);
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let mut cli = TestApp::connect_as(&inst, "cli");
    let cwd = dir.to_str().expect("UTF-8");
    let spawned = cli.ok("agent.spawn", json!({"harness": "claude", "cwd": cwd}));
    let agent = spawned["terminal"]["id"].as_str().expect("a terminal").to_owned();
    let new =
        |cli: &mut TestApp, params: Value| cli.ok("terminal.new", params)["id"].as_str().expect("an id").to_owned();
    let shell = new(&mut cli, json!({"cwd": cwd}));
    let block = BlockHandle::new(&inst);
    let exe = inst.helper("zk-test-block");
    let argv = [exe.to_str().expect("UTF-8"), &block.arg()];
    let program = new(&mut cli, json!({"cwd": cwd, "argv": argv, "title": "watcher"}));
    at_rest(&mut cli, &shell, "first");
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
        app.tray("quit");
        // From the tray with the window closed, the question opens the window first.
        let says = "1 program (watcher) ends and does not come back by itself. Everything else comes back.";
        app.wait(json!({"path": "$.dialog.body", "eq": says}));
        assert!(core.is_alive(), "nothing stopped before the answer");
    };

    ask(&mut app);
    app.click("dialog.btn:alternate");
    assert_quits(&mut app);
    assert!(inst.daemon().same_process(&core), "it keeps them running");
    assert_eq!(inst.daemon().core_status()["live_terminals"], 3);

    let mut app = launch(&inst, &host, &[]);
    connected(&mut app);
    ask(&mut app);
    app.click("dialog.btn:action");
    assert_quits(&mut app);
    eventually("the core exits", TWO_SECONDS, || !core.is_alive());
    assert!(inst.holder_processes().is_empty(), "no PTY holder is left");
    for id in [&agent, &shell, &program] {
        assert_eq!(record_state(&inst, id), json!({"type": "lost"}));
    }

    let mut app = launch(&inst, &host, &[]);
    connected(&mut app);
    let resumed = wait_for("the resumed agent", PATIENCE, || launches().get(1).cloned());
    assert_eq!(
        launch_argv(&resumed),
        ["--resume", spawned["session_id"].as_str().expect("a session")]
    );
    let mut cli = TestApp::connect_as(&inst, "cli");
    for id in [&shell, &program] {
        at_rest(&mut cli, id, "second");
    }
    drop(cli);
    // The program was not started again, so nothing would be lost now.
    let core = inst.daemon();
    app.window_close();
    app.wait(json!({"path": "$.window_open", "eq": false}));
    app.tray("quit");
    assert_quits(&mut app);
    eventually("the core exits", TWO_SECONDS, || !core.is_alive());
}

/// A project of its own, in whose folder terminals start.
fn project(inst: &Instance) -> String {
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    dir.to_str().expect("UTF-8").to_owned()
}

/// A shell at its prompt that has started a program in its background, which runs on.
fn shell_with_a_job(inst: &Instance) {
    let mut cli = TestApp::connect_as(inst, "cli");
    let id = cli.ok("terminal.new", json!({"cwd": project(inst)}))["id"].clone();
    let line = if cfg!(windows) {
        "Start-Process -NoNewWindow ping -ArgumentList '-n','300','127.0.0.1'"
    } else {
        "sleep 5151 &"
    };
    cli.ok("terminal.send", json!({"id": id, "text": line, "enter": true}));
    let program = if cfg!(windows) { "ping" } else { "sleep" };
    eventually("the job in the background", PATIENCE, || {
        let list = cli.ok("terminal.list", json!({}));
        let front = list[0]["foreground"].as_str().unwrap_or_default().to_lowercase();
        // A pseudo console has no foreground, so the newest program is named as the one in front.
        list[0]["jobs"] == json!([program]) || (cfg!(windows) && front.starts_with(program))
    });
}

/// AC-MODAL-40, AC-TABS-13: a program in the background of a shell ends with it, so quitting and closing its tab ask.
#[test]
fn a_background_job_is_asked_about() {
    let inst = Instance::builder().build();
    let host = Host::start();
    let mut app = launch(&inst, &host, &[]);
    connected(&mut app);
    shell_with_a_job(&inst);
    app.tray("quit");
    let state = app.wait(json!({"path": "$.dialog.title", "eq": "Quit zookeepr?"}));
    let body = state["dialog"]["body"].as_str().expect("a body").to_lowercase();
    assert!(
        body.starts_with("1 program (") && body.contains(") ends and does not"),
        "{body}"
    );
    app.click("dialog.btn:cancel");
    app.wait(json!({"path": "$.dialog", "exists": false}));
    app.action("tab.close");
    app.wait(json!({"path": "$.dialog.title", "eq": "Close a running program?"}));
}

/// AC-MODAL-40, AC-SSH-56: a core that hangs is asked about, whatever it said before. The user stays when it does not
/// confirm the stop, and once it goes on it has not been stopped.
#[cfg(target_os = "linux")]
#[test]
fn a_core_that_hangs_is_asked_about_and_not_stopped_later() {
    let inst = Instance::builder().build();
    let host = Host::start();
    let mut app = launch(&inst, &host, &[]);
    connected(&mut app);
    let mut cli = TestApp::connect_as(&inst, "cli");
    let cwd = project(&inst);
    cli.ok("terminal.new", json!({"cwd": cwd}));
    eventually("the prompt", PATIENCE, || {
        let list = cli.ok("terminal.list", json!({}));
        list[0]["running"] == true && list[0].get("foreground").is_none()
    });
    let id = cli.ok("terminal.list", json!({}))[0]["id"].clone();
    app.wait(json!({"path": "$.tabs[0].id", "eq": id}));
    let core = inst.daemon();
    let signal = |signal: &str| {
        let sent = std::process::Command::new("kill")
            .args([signal, &core.pid.to_string()])
            .status();
        assert!(sent.expect("kill").success());
    };
    signal("-STOP");
    app.tray("quit");
    app.advance(Duration::from_millis(2_100));
    let state = app.wait(json!({"path": "$.dialog.title", "eq": "Quit zookeepr?"}));
    let body = state["dialog"]["body"].as_str().expect("a body");
    assert!(body.starts_with("zookeepr does not know yet what runs here."), "{body}");
    app.click("dialog.btn:action");
    app.wait(json!({"path": "$.dialog", "exists": false}));
    app.advance(Duration::from_millis(5_100));
    let state = app.wait(json!({"path": "$.dialog.title", "eq": "Quit zookeepr?"}));
    let body = state["dialog"]["body"].as_str().expect("a body");
    assert!(body.contains("did not confirm the stop."), "{body}");
    app.click("dialog.btn:cancel");
    app.wait(json!({"path": "$.dialog", "exists": false}));
    signal("-CONT");
    // It has read all that waited for it once it answers a later request.
    let id = cli.ok("terminal.new", json!({"cwd": cwd}))["id"].clone();
    app.wait(json!({"path": "$.tabs[1].id", "eq": id}));
    let after = inst.daemon();
    assert!(after.same_process(&core));
    assert_eq!(after.core_status()["live_terminals"], 2);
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
    inst.start_at_login();
    // A first start registers the login launch; then nothing runs.
    let mut app = launch(&inst, &host, &[]);
    connected(&mut app);
    app.leave();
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
    app.leave();
}
