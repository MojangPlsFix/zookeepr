//! The user's unfinished line and `terminal wait`, in a real bash with shell integration (AC-CLI-56, AC-CLI-57): a
//! line emptied with Ctrl+W holds nothing back, a restart of the core forgets neither the prompt nor a half-typed
//! line, and `--for` does not answer with what an earlier run printed.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::fs::OpenOptions;
use std::thread;

use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

const HELD: &str = "message held for the user's line";
const WATCHING: &str = "terminal wait watching";

fn shell() -> (Instance, String) {
    let inst = Instance::builder()
        .virtual_clock()
        .bootstrap_env("SHELL", "/bin/bash")
        .bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::term_waits=debug")
        .build();
    inst.start_daemon_direct();
    inst.project();
    let t = ok(&inst, &["terminal", "new"])["id"].as_str().unwrap().to_owned();
    at_prompt(&inst, &t);
    (inst, t)
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// Whether a wait on `t` ends at once because the shell is at its prompt.
fn idle(inst: &Instance, t: &str) -> bool {
    ok(inst, &["terminal", "wait", t, "--timeout", "0"])["reason"] == "idle"
}

fn at_prompt(inst: &Instance, t: &str) {
    wait_for("the prompt", PATIENCE, || idle(inst, t).then_some(()));
}

fn shows(inst: &Instance, t: &str, text: &str) {
    wait_for(text, PATIENCE, || {
        let read = ok(inst, &["terminal", "read", t]);
        read["text"].as_str().unwrap().contains(text).then_some(())
    });
}

/// The app's stream to `t`: what is typed on it is the user's.
fn user(inst: &Instance, t: &str) -> (TestApp, u32) {
    let mut app = TestApp::connect(inst);
    let stream = app.attach(t, 100, 30, true);
    app.until_painted(stream);
    (app, stream)
}

/// Runs `args` on a thread and returns once the core logged `line` once more.
fn waiting(inst: &Instance, args: &[&str], line: &str) -> thread::JoinHandle<Option<Value>> {
    let before = inst.core_log().matches(line).count();
    let cli = inst.cli().args(args.iter().copied());
    let call = thread::spawn(move || cli.run().envelope);
    wait_for(line, PATIENCE, || {
        (inst.core_log().matches(line).count() > before).then_some(())
    });
    call
}

fn advance(inst: &Instance, ms: u64) {
    let mut conn = RawConn::connect(inst.socket()).unwrap();
    let reply = conn.call("test.clock", json!({"advance_ms": ms})).unwrap();
    assert!(matches!(reply, Reply::Ok(_)), "{reply:?}");
}

/// Ctrl+W leaves a count of typed keys behind, the shell's prompt shows that nothing is there.
#[test]
fn a_line_emptied_with_ctrl_w_holds_nothing_back() {
    let (inst, t) = shell();
    let (mut app, stream) = user(&inst, &t);
    app.input(stream, b"abc");
    shows(&inst, &t, "abc");
    app.input(stream, b"\x17");
    wait_for("the word gone", PATIENCE, || {
        let read = ok(&inst, &["terminal", "read", &t]);
        (!read["text"].as_str().unwrap().contains("abc")).then_some(())
    });
    ok(&inst, &["terminal", "send", &t, "echo zk-$((40+2))"]);
    ok(&inst, &["terminal", "wait", &t, "--for", "zk-42"]);
}

/// The next core takes the prompt from the screen it rebuilds, and the line the user had half typed from the last
/// one: a message is not glued to it.
#[test]
fn a_restart_keeps_the_prompt_and_the_half_typed_line() {
    let (inst, idle_one) = shell();
    let typed = ok(&inst, &["terminal", "new"])["id"].as_str().unwrap().to_owned();
    at_prompt(&inst, &typed);
    let (mut app, stream) = user(&inst, &typed);
    app.input(stream, b"echo half");
    shows(&inst, &typed, "echo half");
    drop(app);
    ok(&inst, &["core", "restart"]);

    assert!(idle(&inst, &idle_one), "an idle tab answers at once");
    let call = waiting(&inst, &["terminal", "send", &typed, "MSG"], HELD);
    let row = ok(&inst, &["terminal", "list"]);
    let row = row
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == typed.as_str())
        .unwrap();
    assert_eq!(row["held"], json!(["a command"]), "the app names who waits: {row}");
    advance(&inst, 60_000);
    let out = call.join().unwrap().unwrap();
    assert_eq!(out["error"]["code"], "busy", "{out}");
    let row = ok(&inst, &["terminal", "list"]);
    assert!(row.as_array().unwrap().iter().all(|r| r.get("held").is_none()), "{row}");
}

/// A wait under way is asked again of the next core.
#[test]
fn a_wait_outlasts_a_restart_of_the_core() {
    let (inst, t) = shell();
    let args = ["terminal", "wait", &t, "--for", "zk-77", "--timeout", "60"];
    let call = waiting(&inst, &args, WATCHING);
    ok(&inst, &["core", "restart"]);
    ok(&inst, &["terminal", "send", &t, "echo zk-$((70+7))"]);
    let out = call.join().unwrap().unwrap();
    assert_eq!(out["ok"], true, "{out}");
}

/// A core that crashed wrote nothing about the line: the text behind the rebuilt prompt holds the message too.
#[test]
fn a_crash_of_the_core_keeps_the_half_typed_line() {
    let (inst, t) = shell();
    let (mut app, stream) = user(&inst, &t);
    app.input(stream, b"echo half");
    shows(&inst, &t, "echo half");
    drop(app);
    let mut daemon = inst.daemon();
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();

    let call = waiting(&inst, &["terminal", "send", &t, "MSG"], HELD);
    advance(&inst, 60_000);
    let out = call.join().unwrap().unwrap();
    assert_eq!(out["error"]["code"], "busy", "{out}");
}

/// The same command entered twice: the second wait is for its own output, not the first one's still on screen.
#[test]
fn wait_for_a_text_looks_below_the_line_that_was_just_entered() {
    let (inst, t) = shell();
    let fifo = inst.path("test/again.fifo");
    std::fs::create_dir_all(fifo.parent().unwrap()).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let block = inst.helper("zk-test-block");
    let command = format!("{} {}; echo FIN$((1+1))", block.display(), fifo.display());
    let release = || drop(OpenOptions::new().write(true).open(&fifo).unwrap());

    ok(&inst, &["terminal", "send", &t, &command]);
    release();
    ok(&inst, &["terminal", "wait", &t, "--for", "FIN2"]);
    at_prompt(&inst, &t);

    ok(&inst, &["terminal", "send", &t, &command]);
    shows(&inst, &t, "(1+1))");
    let call = waiting(
        &inst,
        &["terminal", "wait", &t, "--for", "FIN2", "--timeout", "5"],
        WATCHING,
    );
    advance(&inst, 5_000);
    let out = call.join().unwrap().unwrap();
    assert_eq!(
        out["result"]["timed_out"], true,
        "the first run's output is from before: {out}"
    );
    release();
}
