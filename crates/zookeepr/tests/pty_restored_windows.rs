//! Typing into a tab that came back on Windows, against real daemons and the console host: the line that says which
//! command ended stays whole. Helpers come from `just e2e-build`.
#![cfg(all(windows, feature = "test-hooks"))]

use std::time::Duration;

use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

fn screen(inst: &Instance, t: &str) -> String {
    // Empty while there is nothing to read yet: a terminal that is coming back is not found for a moment.
    let read = inst.cli().args(["terminal", "read", t]).run();
    let text = read.envelope.as_ref().and_then(|e| e["result"]["text"].as_str());
    text.unwrap_or_default().to_owned()
}

#[test]
fn what_is_typed_into_a_restored_tab_leaves_the_line_above_it() {
    // AC-PTY-39
    let inst = Instance::builder().build();
    inst.start_daemon_direct();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let cwd = dir.to_string_lossy().into_owned();
    let new = ["terminal", "new", "--cwd", &cwd, "--", "ping.exe", "-t", "127.0.0.1"];
    let t = inst.cli().args(new).run().assert_ok()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_for("the command's output", PATIENCE, || {
        screen(&inst, &t).contains("TTL=").then_some(())
    });
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    wait_for("the shell's prompt", PATIENCE, || {
        screen(&inst, &t).contains("PS ").then_some(())
    });
    // At the size it started with: a resize would have the console host lay its screen out again.
    let stream = app.attach(&t, 80, 24, true);
    app.until_painted(stream);
    for byte in b"echo zk" {
        app.input(stream, &[*byte]);
        std::thread::sleep(Duration::from_millis(50));
    }
    let shown = wait_for("the typed line", PATIENCE, || {
        Some(screen(&inst, &t)).filter(|text| text.contains("echo zk"))
    });
    let lines: Vec<&str> = shown.lines().collect();
    assert_eq!(
        lines[0], "Previous command ping.exe -t 127.0.0.1 ended; not re-run",
        "{shown}"
    );
    assert!(lines[1].ends_with("> echo zk"), "{shown}");
}
