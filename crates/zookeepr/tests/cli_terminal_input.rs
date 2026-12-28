//! What counts as the user's typing, and what as a program's answer, against a real core: the wheel holds no message
//! back, `send-key ctrl+j` is an Enter, and `terminal wait --for` does not answer with the command just sent.
//! Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::process::Stdio;

use serde_json::Value;
use zookeepr_proto::frame::{Frame, Kind};
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

fn shell(inst: &Instance) -> String {
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let t = ok(inst, &["terminal", "new", "--cwd", dir.to_str().unwrap()])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // The prompt's marks say the shell reads.
    ok(inst, &["terminal", "send", &t, "echo read''y"]);
    ok(inst, &["terminal", "wait", &t, "--for", "ready"]);
    ok(inst, &["terminal", "wait", &t]);
    t
}

#[test]
fn wait_for_a_text_does_not_answer_with_the_command_that_was_sent() {
    // AC-CLI-61
    let inst = Instance::builder().build();
    inst.start_daemon_direct();
    let t = shell(&inst);
    ok(&inst, &["terminal", "send", &t, "sleep 2; echo BUILD-OK"]);
    let waited = ok(&inst, &["terminal", "wait", &t, "--for", "BUILD-OK", "--timeout", "15"]);
    assert_eq!(waited["reason"], "text");
    let screen = ok(&inst, &["terminal", "read", &t]);
    let said = screen["text"].as_str().unwrap().lines().any(|line| line == "BUILD-OK");
    assert!(said, "answered before the program said it: {screen}");
}

#[test]
fn the_wheel_holds_no_message_back_and_ctrl_j_waits_like_enter() {
    // AC-CLI-62
    let inst = Instance::builder()
        .bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::term_waits=debug")
        .build();
    inst.start_daemon_direct();
    let t = shell(&inst);
    let mut app = TestApp::connect(&inst);
    let stream = app.attach(&t, 80, 24, true);
    app.until_painted(stream);
    let wheel = Frame::new(stream, Kind::Wheel, b"\x1b[A".to_vec()).unwrap();
    app.send(&wheel);
    // What the wheel brought back into the shell's line is thrown away by the shell, not typed by the user.
    wait_for("the recalled line", PATIENCE, || {
        ok(&inst, &["terminal", "read", &t])["text"]
            .as_str()?
            .ends_with("echo read''y")
            .then_some(())
    });
    ok(&inst, &["terminal", "send-key", &t, "ctrl+u"]);
    ok(&inst, &["terminal", "send", &t, "echo through"]);
    ok(&inst, &["terminal", "wait", &t, "--for", "through", "--timeout", "15"]);

    app.input(stream, b"echo half");
    wait_for("the typed line", PATIENCE, || {
        ok(&inst, &["terminal", "read", &t])["text"]
            .as_str()?
            .ends_with("echo half")
            .then_some(())
    });
    let mut command = inst.command(inst.zookeepr());
    command
        .args(["terminal", "send-key", &t, "ctrl+j"])
        .stdout(Stdio::piped());
    let held = command.spawn().unwrap();
    wait_for("the key held for the user's line", PATIENCE, || {
        inst.core_log()
            .contains("message held for the user's line")
            .then_some(())
    });
    // He throws the line away: the key goes in.
    app.input(stream, b"\x15");
    let out = held.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
}
