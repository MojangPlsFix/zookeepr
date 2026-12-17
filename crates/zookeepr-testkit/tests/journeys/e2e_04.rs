//! E2E-04 · Crash, auto-resume, safe mode, Resume all — step 1 (wire level, M1): `kill -9` of the daemon, the
//! stale socket replaced by the next lock holder, the start classified `crash`, the terminal created just before
//! the kill durable and resumed by the next daemon (D41), and the virtual clock continuing across daemons. The
//! resume order, backoff and safe mode (steps 2–5) are INT-10 (`resume_e2e`).
//! Windows ("one crash"): the kill is `TerminateProcess`.
//!
//! `e2e_04_crash_banner` (M2.X4, `AppDriver`) is step 1 seen from the real app: the disconnected banner and title
//! while the test holds `spawn.lock` (so the stale socket stays until the next lock holder), then the app's own
//! reconnect autostarting the replacement, which classifies the start `crash`.

use std::io::ErrorKind;
use std::time::Duration;

use serde_json::json;
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::clock::VIRTUAL_EPOCH_MS;
use zookeepr_testkit::wire::{connect, socket_kind};
use zookeepr_testkit::{BlockHandle, PATIENCE, TestApp, wait_for, zk_journey};

use super::app_steps::{connected, connection_banners, copy, new_shell_tab, shows, wait_no_connection_banner};

const ONE_SECOND: Duration = Duration::from_secs(1);

zk_journey! {
    id = "E2E-04", milestone = "M1", platforms = "linux,windows,wsl", tier = "fast",
    fn e2e_04_crash_restart(j) {
        let inst = j.instance(|b| b.virtual_clock());
        let clock = inst.clock();
        let block = BlockHandle::new(&inst);
        let mut app = TestApp::connect(&inst);
        app.subscribe();
        let mut before = inst.daemon();
        assert_eq!(clock.advance(Duration::from_secs(5)), VIRTUAL_EPOCH_MS + 5_000);

        let terminal = j.step(
            "kill -9 right after terminal.new: the bridge ends, the socket is stale",
            &["AC-PERSIST-14", "AC-PROTO-35"],
            || {
                let id = app.terminal(&[inst.helper("zk-test-block").to_str().unwrap(), &block.arg()], None);
                before.kill9();
                // How fast SIGKILL takes effect is the OS's, not under test.
                before.wait_exit(zookeepr_testkit::PATIENCE);
                assert_eq!(app.wait_closed(ONE_SECOND), Some(0), "the bridge exits 0 at the daemon's EOF");
                assert_eq!(socket_kind(inst.socket()), Some(true), "the stale socket remains");
                let refused = connect(inst.socket()).expect_err("nobody listens");
                assert_eq!(refused.kind(), ErrorKind::ConnectionRefused);
                id
            },
        );

        j.step(
            "the next unmanaged call autostarts a replacement classified crash",
            &["AC-CORE-06", "AC-PERSIST-13"],
            || {
                assert_eq!(inst.cli().args(["project", "list"]).run().assert_ok(), &json!([]));
                let after = inst.daemon();
                assert!(!after.same_process(&before), "a new daemon serves");
                assert!(after.is_alive() && !before.is_alive());
                assert_eq!(after.core_status()["start_class"], "crash");
                assert_eq!(inst.serve_processes().len(), 1, "exactly one core serve for <h>");
            },
        );

        j.step("the terminal created before the kill is resumed by the new daemon", &["AC-PERSIST-14"], || {
            let mut app = TestApp::connect(&inst);
            // D41: the lost record turns pending and then runs again; a missing record fails at once.
            wait_for("the terminal to be resumed", PATIENCE, || {
                let list = app.ok("terminal.list", json!({}));
                let record = list
                    .as_array()
                    .expect("terminal list")
                    .iter()
                    .find(|t| t["id"] == terminal.as_str())
                    .unwrap_or_else(|| panic!("{terminal} lost across the crash: {list}"));
                (record["running"] == true).then_some(())
            });
        });

        j.step("virtual time continues across daemons", &[], || {
            assert_eq!(clock.advance(ONE_SECOND), VIRTUAL_EPOCH_MS + 6_000);
            assert_eq!(clock.now_ms(), VIRTUAL_EPOCH_MS + 6_000);
        });
        inst.assert_sentinels_untouched();
    }
}

zk_journey! {
    id = "E2E-04", milestone = "M2", platforms = "linux,windows,wsl", tier = "fast",
    fn e2e_04_crash_banner(j) {
        let inst = j.instance(|b| b.virtual_clock());
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        app.add_folder_project("proj");
        let tab = new_shell_tab(&mut app);
        let mut before = inst.daemon();
        let spawn_lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(inst.layout().spawn_lock())
            .expect("open spawn.lock");

        j.step(
            "kill -9: the app shows the disconnected banner and title; the stale socket waits for the lock holder",
            &["AC-STATE-08", "AC-CORE-06"],
            || {
                spawn_lock.lock().expect("hold spawn.lock");
                before.kill9();
                before.wait_exit(PATIENCE);
                let state = app.wait(json!({"path": "$.banners", "contains": "disconnected"}));
                assert_eq!(state["phase"], "disconnected", "{state:#}");
                assert_eq!(state["title"], copy("window_title_reconnecting"), "{state:#}");
                assert!(shows(&state, "term.banner:disconnected"), "{state:#}");
                assert_eq!(state["tabs"][0]["id"], tab.as_str(), "the tab stays, frozen: {state:#}");
                // The app's bridge waits on the lock: nobody replaced the stale socket.
                assert_eq!(socket_kind(inst.socket()), Some(true), "the stale socket remains");
                let refused = connect(inst.socket()).expect_err("nobody listens");
                assert_eq!(refused.kind(), ErrorKind::ConnectionRefused);
                assert!(inst.serve_processes().is_empty(), "no core serve while the lock is held");
            },
        );

        j.step(
            "the lock is free: the app's reconnect autostarts a replacement classified crash; the banner clears",
            &["AC-CORE-06", "AC-PERSIST-13", "AC-PERSIST-14"],
            || {
                spawn_lock.unlock().expect("release spawn.lock");
                let state = app.wait(json!({"path": "$.phase", "eq": "connected"}));
                let state = if connection_banners(&state).is_empty() { state } else { wait_no_connection_banner(&mut app) };
                assert_eq!(state["title"], copy("window_title"), "{state:#}");
                let after = inst.daemon();
                assert!(!after.same_process(&before), "a new daemon serves");
                assert_eq!(state["core_pid"], after.pid, "{state:#}");
                assert_eq!(after.core_status()["start_class"], "crash");
                assert_eq!(inst.serve_processes().len(), 1, "exactly one core serve for <h>");
                // The terminal created before the kill is still a record; D41 resumes it.
                let mut wire = TestApp::connect_as(&inst, "cli");
                wait_for("the tab's terminal to be resumed", PATIENCE, || {
                    let list = wire.ok("terminal.list", json!({}));
                    let record = list
                        .as_array()
                        .and_then(|l| l.iter().find(|t| t["id"] == tab.as_str()))
                        .unwrap_or_else(|| panic!("{tab} lost across the crash: {list}"));
                    (record["running"] == true).then_some(())
                });
                app.wait(json!({"path": "$.tabs[0].id", "eq": tab}));
            },
        );
        drop(app);
        inst.assert_sentinels_untouched();
    }
}
