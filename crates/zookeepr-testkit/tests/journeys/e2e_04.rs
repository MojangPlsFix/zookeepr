//! E2E-04 · Crash, auto-resume, safe mode, Resume all — step 1 (wire level, M1): `kill -9` of the daemon, the
//! stale socket replaced by the next lock holder, the start classified `crash`, the terminal created just before
//! the kill durable, and the virtual clock continuing across daemons. Resume (steps 2–5) lands with M3.

use std::io::ErrorKind;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use serde_json::json;
use zookeepr_testkit::clock::VIRTUAL_EPOCH_MS;
use zookeepr_testkit::{BlockHandle, TestApp, sh_quote, zk_journey};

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
                let program = format!("exec {} {}", sh_quote(inst.helper("zk-test-block").to_str().unwrap()), sh_quote(&block.arg()));
                let id = app.terminal(&["sh", "-c", &program], None);
                before.kill9();
                // How fast SIGKILL takes effect is the OS's, not under test.
                before.wait_exit(zookeepr_testkit::PATIENCE);
                assert_eq!(app.wait_closed(ONE_SECOND), Some(0), "the bridge exits 0 at the daemon's EOF");
                let socket = std::fs::symlink_metadata(inst.socket()).expect("the stale socket remains");
                assert!(socket.file_type().is_socket());
                let refused = UnixStream::connect(inst.socket()).expect_err("nobody listens");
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

        j.step("the terminal created before the kill exists, not running", &["AC-PERSIST-14"], || {
            let mut app = TestApp::connect(&inst);
            let list = app.ok("terminal.list", json!({}));
            let record = list
                .as_array()
                .expect("terminal list")
                .iter()
                .find(|t| t["id"] == terminal.as_str())
                .unwrap_or_else(|| panic!("{terminal} lost across the crash: {list}"))
                .clone();
            assert_eq!(record["running"], false, "{record}");
        });

        j.step("virtual time continues across daemons", &[], || {
            assert_eq!(clock.advance(ONE_SECOND), VIRTUAL_EPOCH_MS + 6_000);
            assert_eq!(clock.now_ms(), VIRTUAL_EPOCH_MS + 6_000);
        });
        inst.assert_sentinels_untouched();
    }
}
