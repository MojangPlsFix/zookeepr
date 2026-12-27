//! E2E-16 · Lifecycle and quit semantics (M2.X4): the tray menu, a second launch, an app crash, an app that ends without
//! Quit, Quit, `core stop` shapes, idle exit and (Linux) no tray host.
//!
//! Linux runs the app's real StatusNotifierItem on a `FakeSessionBus` (with its watcher for the tray-host steps,
//! without it for the no-host step); Windows uses the recorded tray. The daemon runs on the virtual clock, so idle
//! exit is a `clock.advance`. Without the app, a fake `claude` agent going blocked raises no notification on the bus
//! (AC-TRAY-21).

use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::fake_harness::launch_argv;
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, eventually, journey, procs, wait_for, zk_journey};

use super::app_steps::{connected, copy, new_shell_tab};

const TWO_SECONDS: Duration = Duration::from_secs(2);
/// Long enough for a notification to arrive if one were raised.
const QUIET: Duration = Duration::from_millis(100);

/// The variables that put the app's tray on the fake session bus (Linux); none on Windows.
#[cfg(target_os = "linux")]
type Bus = zookeepr_testkit::bus::FakeSessionBus;
#[cfg(target_os = "linux")]
fn tray_env(bus: &Bus) -> Vec<(String, String)> {
    vec![bus.env()]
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

/// Runs a second `zookeepr-app` in `inst`; returns its exit code and stdout once it exited.
fn second_launch(inst: &Instance) -> (Option<i32>, String) {
    let exe = inst
        .path("install")
        .join(format!("zookeepr-app{}", std::env::consts::EXE_SUFFIX));
    let mut child = inst
        .command(&exe)
        .args(["--e2e-control", "stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the second app");
    procs::own(child.id());
    journey::record(
        "spawn",
        json!({"pid": child.id(), "argv": ["zookeepr-app", "--e2e-control", "stdio"]}),
    );
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("try_wait on the second app") {
            break status;
        }
        assert!(start.elapsed() < TWO_SECONDS, "the second app still runs after 2 s");
        std::thread::sleep(zookeepr_testkit::POLL);
    };
    procs::disown(child.id());
    let mut out = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take().expect("stdout"), &mut out).expect("read stdout");
    (status.code(), out)
}

/// The clients that connected in `log`, a tail of `core.log`, and have not left.
fn clients(log: &str) -> usize {
    let ids = |what: &str| -> std::collections::BTreeSet<String> {
        let id = |line: &str| Some(line.split_once(what)?.1.split_whitespace().next()?.to_owned());
        log.lines().filter_map(id).collect()
    };
    ids("client connected client=")
        .difference(&ids("client disconnected client="))
        .count()
}

/// Waits up to 2 s for the app to exit and checks it exited 0 through the tray lifecycle.
fn assert_quits(app: &mut AppDriver) {
    let status = app.wait_exit(TWO_SECONDS).expect("the app exits within 2 s");
    assert!(status.success(), "{status}");
    assert_eq!(
        app.exit_event.as_ref().map(|e| e["reason"].clone()),
        Some(json!("quit"))
    );
}

zk_journey! {
    id = "E2E-16", milestone = "M2", platforms = "linux,windows", tier = "fast",
    fn e2e_16_lifecycle_quit(j) {
        // The connection records say when the core has noticed that a client left.
        let inst = j.instance(|b| {
            b.virtual_clock()
                .fake_harnesses(&["claude"])
                .bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::conn=debug")
        });
        inst.fake().plan("[default]\nscript = \"ctl.zkfake\"\n");
        inst.fake().script("ctl.zkfake", "wait ctl\n");
        #[cfg(target_os = "linux")]
        let mut bus = Bus::start().expect("E2E-16 needs dbus-daemon for the tray host");
        #[cfg(target_os = "linux")]
        let env = tray_env(&bus);
        #[cfg(windows)]
        let env: Vec<(String, String)> = Vec::new();
        let mut app = AppDriver::launch_env(&inst, &[], &env);
        connected(&mut app);
        app.add_folder_project("proj");
        let tab = new_shell_tab(&mut app);

        j.step("window close: the tray menu is Open, Settings and Quit", &["AC-TRAY-02"], || {
            app.window_close();
            let state = app.wait(json!({"path": "$.window_open", "eq": false}));
            // One shell runs, no agent and no reading.
            let expected = [copy("tray_open"), copy("tray_settings"), "-".to_owned(), copy("tray_quit")];
            assert_eq!(state["tray_menu"], json!(expected), "{state:#}");
            #[cfg(target_os = "linux")]
            {
                assert_eq!(state["tray"]["kind"], "sni", "{state:#}");
                let name = zookeepr_testkit::wait_for("the item to register", PATIENCE, || {
                    bus.registrations().first().cloned()
                });
                let labels: Vec<Option<String>> = bus.menu(&name).into_iter().map(|(_, label)| label).collect();
                let want: Vec<Option<String>> =
                    expected.iter().map(|l| (l != "-").then(|| l.clone())).collect();
                assert_eq!(labels, want, "the real StatusNotifierItem menu");
            }
        });

        j.step(
            "second launch: app.activate through the core shows the first app's window; the second exits 0",
            &["AC-CORE-38", "AC-TRAY-25"],
            || {
                // Closed to the tray: the activation brings the window back.
                let (code, out) = second_launch(&inst);
                assert_eq!(code, Some(0), "the second app's exit; stdout {out:?}");
                assert!(!out.contains("\"ready\""), "the second app started a UI: {out:?}");
                app.wait(json!({"path": "$.window_open", "eq": true}));
                // Shown: the shown window handles exactly one `app.activate`.
                let before = app.query()["activations"].as_u64().expect("activations");
                let (code, out) = second_launch(&inst);
                assert_eq!(code, Some(0), "the second app's exit; stdout {out:?}");
                let state = app.wait(json!({"path": "$.activations", "eq": before + 1}));
                assert_eq!(state["window_open"], true, "{state:#}");
                assert!(app.wait_exit(Duration::ZERO).is_none(), "the first app keeps running");
            },
        );

        j.step("app crash: kill -9 frees app.lock; the relaunch is primary", &["AC-CORE-39"], || {
            app.kill();
            app.relaunch();
            let state = connected(&mut app);
            assert_eq!(state["activations"], 0, "{state:#}");
            app.wait(json!({"path": "$.tabs[0].id", "eq": tab}));
        });

        j.step(
            "an app that ends without Quit exits 0, its bridges exit, the core keeps its pid and terminals",
            &["AC-CORE-42"],
            || {
                let core = inst.daemon();
                let live = core.core_status()["live_terminals"].clone();
                assert_eq!(live, 1, "the shell tab");
                let bridges: Vec<(u32, u64)> = app
                    .bridges()
                    .into_iter()
                    .map(|(_, pid)| (pid, procs::start_time(pid).expect("a live bridge")))
                    .collect();
                app.leave();
                for (pid, start) in bridges {
                    eventually("the bridge exits", TWO_SECONDS, || !procs::alive(pid, start));
                }
                let after = inst.daemon();
                assert!(after.same_process(&core), "it stops no core");
                assert_eq!(after.core_status()["live_terminals"], live);
                // The core learns of the app's exit from its connection's EOF, after the bridges are gone.
                eventually("the core sees no app", TWO_SECONDS, || after.core_status()["app_attached"] == false);
            },
        );

        j.step("without the app, a blocked agent raises no notification", &["AC-TRAY-21"], || {
            let cwd = inst.path("src/claude");
            inst.add_folder(&cwd);
            let spawned = inst
                .cli()
                .args(["agent", "spawn", "claude", "--cwd", cwd.to_str().expect("UTF-8")])
                .run()
                .assert_ok()
                .clone();
            let t = spawned["terminal"]["id"].as_str().expect("terminal id").to_owned();
            let launch = wait_for("the fake launch", PATIENCE, || {
                inst.fake()
                    .launches()
                    .into_iter()
                    .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t.as_str())
            });
            inst.fake()
                .ctl(launch["pid"].as_u64().expect("pid"))
                .send("emit 7501 state=blocked msg=\"Allow edit to docs/PLAN.md?\"");
            wait_for("the agent blocked", PATIENCE, || {
                let list = inst.cli().args(["terminal", "list"]).run().assert_ok().clone();
                list.as_array()?
                    .iter()
                    .any(|x| x["id"] == t.as_str() && x["status"]["word"] == "blocked")
                    .then_some(())
            });
            std::thread::sleep(QUIET);
            // Attention goes to the app only, and none is attached: the recorded platform on Windows has no
            // toasts to read once the app exited, so this is what both platforms can assert.
            assert_eq!(inst.daemon().core_status()["app_attached"], false, "no app to notify");
            #[cfg(target_os = "linux")]
            assert_eq!(bus.notify_calls(), [], "no Notify without the app");
        });

        j.step(
            "Quit: the question names the interrupted agent, the core gets core.stop, terminals are lost, the core and app exit",
            &["AC-CORE-43", "AC-TRAY-03", "AC-MODAL-40"],
            || {
                app.relaunch();
                connected(&mut app);
                let mut core = inst.daemon();
                app.tray("quit");
                // Nothing is stopped before the answer.
                let says = "1 agent stops in the middle of its work. It comes back with its conversation. Everything else \
                            comes back.";
                let state = app.wait(json!({"path": "$.dialog.body", "eq": says}));
                assert!(core.is_alive(), "nothing stopped before the confirmation: {state:#}");
                app.click("dialog.btn:action");
                assert_quits(&mut app);
                core.wait_exit(TWO_SECONDS);
                assert_eq!(record_state(&inst, &tab), json!({"type": "lost"}));
                assert!(inst.serve_processes().is_empty(), "no core serve is left");
            },
        );

        j.step(
            "the next app start is clean and brings the shell and the agent back in their tabs",
            &["AC-RESUME-39", "AC-CORE-43"],
            || {
                let first = inst.fake().launches().len();
                app.relaunch();
                connected(&mut app);
                assert_eq!(inst.daemon().core_status()["start_class"], "clean");
                eventually("both are back", PATIENCE, || inst.daemon().core_status()["live_terminals"] == 2);
                assert_eq!(record_state(&inst, &tab), json!({"type": "running"}));
                let resumed = wait_for("the resumed agent", PATIENCE, || inst.fake().launches().get(first).cloned());
                assert_eq!(launch_argv(&resumed)[0], "--resume");
                assert_eq!(inst.fake().launches().len(), first + 1, "once");
                app.leave();
            },
        );

        j.step(
            "core stop with 4 live terminals: {stopped:true, terminals:4}; the next start is clean and, with --no-resume, resumes nothing",
            &["AC-CORE-17", "AC-CLI-18", "AC-RESUME-07"],
            || {
                let mut wire = TestApp::connect_as(&inst, "cli");
                let block = zookeepr_testkit::BlockHandle::new(&inst);
                let block_exe = inst.helper("zk-test-block");
                let argv = [block_exe.to_str().expect("UTF-8"), &block.arg()];
                let ids = [wire.terminal(&argv, None), wire.terminal(&argv, None), tab.clone()];
                drop(wire);
                // The two programs end with the first stop and come back as shells; for good, the agent ends too.
                let block_name = format!("zk-test-block{}", std::env::consts::EXE_SUFFIX);
                let programs = json!({"stopped": true, "terminals": 4, "ended": [block_name, block_name]});
                for (flags, state, live, answer) in [
                    (&[][..], json!({"type": "lost"}), 4, programs),
                    (&["--no-resume"], json!({"type": "stopped", "reason": "user"}), 0, json!({"stopped": true, "terminals": 4, "ended": ["claude"]})),
                ] {
                    let mut core = inst.daemon();
                    let stopped = inst.cli().args(["core", "stop"]).args(flags.iter().copied()).run().assert_ok().clone();
                    assert_eq!(stopped, answer);
                    core.wait_exit(TWO_SECONDS);
                    for id in &ids {
                        assert_eq!(record_state(&inst, id), state);
                    }
                    let launches = inst.fake().launches().len();
                    inst.cli().args(["project", "list"]).run().assert_ok();
                    let next = inst.daemon();
                    assert_eq!(next.core_status()["start_class"], "clean");
                    eventually("what is resumed", PATIENCE, || next.core_status()["live_terminals"] == live);
                    let again = usize::from(live > 0);
                    eventually("the agent", PATIENCE, || inst.fake().launches().len() == launches + again);
                }
            },
        );

        j.step(
            "idle exit: exited terminals, a keeper and a reporter, a killed CLI; 60 s virtual later a clean exit",
            &["AC-CORE-12", "AC-CORE-14", "AC-CORE-15", "AC-CORE-16"],
            || {
                let clock = inst.clock();
                let mut core = inst.daemon();
                let before = inst.core_log().len();
                let mut wire = TestApp::connect_as(&inst, "cli");
                let emit = inst.helper("zk-emit");
                let exited = wire.terminal(&[emit.to_str().expect("UTF-8"), "--lines", "1"], None);
                eventually("the terminal exits", PATIENCE, || {
                    wire.ok("terminal.list", json!({}))
                        .as_array()
                        .is_some_and(|l| l.iter().any(|t| t["id"] == exited.as_str() && t["running"] == false))
                });
                drop(wire);
                let keeper = RawConn::connect_as(inst.socket(), "keepalive").expect("a keeper connection");
                let reporter = RawConn::connect(inst.socket()).expect("a reporter connection");
                // A CLI-role client killed while connected: the daemon drops it.
                let cli = TestApp::connect_as(&inst, "cli");
                let (pid, start) = (cli.pid(), procs::start_time(cli.pid()).expect("the CLI bridge runs"));
                assert!(procs::kill9(pid, start));
                eventually("the killed CLI is gone", Duration::from_secs(1), || !procs::alive(pid, start));
                drop(cli);
                // The 60 s count from when the core sees the last CLI client leave, not from when it left.
                eventually("only the keeper and the reporter are connected", PATIENCE, || {
                    clients(&inst.core_log()[before..]) == 2
                });
                clock.advance(Duration::from_millis(59_999));
                assert!(core.is_alive(), "still running at 59 999 ms");
                clock.advance(Duration::from_millis(1));
                core.wait_exit(TWO_SECONDS);
                assert_eq!(inst.core_json().expect("core.json")["clean_exit"], true);
                assert!(inst.core_log().contains("idle for 60 s"), "the idle-exit line");
                assert!(inst.socket().exists(), "the socket file is left in place");
                drop((keeper, reporter));
                inst.cli().args(["project", "list"]).run().assert_ok();
                assert_eq!(inst.daemon().core_status()["start_class"], "clean");
            },
        );

        #[cfg(target_os = "linux")]
        j.step(
            "no tray host: closing the window quits the app; the core keeps running with its terminals",
            &["AC-CORE-44", "AC-TRAY-04"],
            || {
                bus.remove_host();
                let mut app = AppDriver::launch_env(&inst, &[], &env);
                let state = connected(&mut app);
                assert_eq!(state["tray"]["host"], false, "{state:#}");
                app.wait(json!({"path": "$.selected_worktree", "ne": null}));
                new_shell_tab(&mut app);
                let core = inst.daemon();
                app.window_close();
                assert_quits(&mut app);
                let after = inst.daemon();
                assert!(after.same_process(&core), "the core keeps running");
                assert_eq!(after.core_status()["live_terminals"], 1);
            },
        );
        drop(app);
        inst.assert_sentinels_untouched();
    }
}
