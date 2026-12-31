//! What these tests share: the user at the app's stream, and waits that are under way.

use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

pub const HELD: &str = "message held for the user's line";

pub const WATCHING: &str = "terminal wait watching";

pub fn new_terminal(inst: &Instance) -> String {
    ok(inst, &["terminal", "new"])["id"].as_str().unwrap().to_owned()
}

#[track_caller]
pub fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// Whether a wait on `t` ends at once because the shell is at its prompt.
#[cfg(target_os = "linux")]
pub fn idle(inst: &Instance, t: &str) -> bool {
    ok(inst, &["terminal", "wait", t, "--timeout", "0"])["reason"] == "idle"
}

#[cfg(target_os = "linux")]
pub fn at_prompt(inst: &Instance, t: &str) {
    wait_for("the prompt", PATIENCE, || idle(inst, t).then_some(()));
}

pub fn screen(inst: &Instance, t: &str) -> String {
    ok(inst, &["terminal", "read", t])["text"].as_str().unwrap().to_owned()
}

pub fn shows(inst: &Instance, t: &str, text: &str) {
    wait_for(text, PATIENCE, || screen(inst, t).contains(text).then_some(()));
}

/// The app's stream to `t`: what is typed on it is the user's.
pub fn user(inst: &Instance, t: &str) -> (TestApp, u32) {
    let mut app = TestApp::connect(inst);
    let stream = app.attach(t, 100, 30, true);
    app.until_painted(stream);
    (app, stream)
}

/// Runs `args` on a thread and returns once the core logged `line` once more.
pub fn waiting(inst: &Instance, args: &[&str], line: &str) -> thread::JoinHandle<Value> {
    let before = inst.core_log().matches(line).count();
    let cli = inst.cli().args(args.iter().copied());
    let call = thread::spawn(move || cli.run().envelope.unwrap());
    let begun = || inst.core_log().matches(line).count() > before;
    let over = wait_for(line, PATIENCE, || {
        // It may log the line and end between the two looks.
        let over = call.is_finished();
        if begun() { Some(false) } else { over.then_some(true) }
    });
    assert!(!over, "{args:?} did not wait: {}", call.join().unwrap());
    call
}

pub fn advance(inst: &Instance, ms: u64) {
    let mut conn = RawConn::connect(inst.socket()).unwrap();
    let reply = conn.call("test.clock", json!({"advance_ms": ms})).unwrap();
    assert!(matches!(reply, Reply::Ok(_)), "{reply:?}");
}

/// Lets an agent's first composer stand for long enough to be more than its first frame.
#[cfg(target_os = "linux")]
pub fn stood(inst: &Instance) {
    advance(inst, 1_000);
}

/// Lets the terminal be left alone long enough for an empty input on its screen to be believed.
pub fn leave_alone(inst: &Instance) {
    advance(inst, 2_000);
}

/// What `args` answers while the seconds pass.
pub fn answer(inst: &Instance, args: &[&str]) -> Value {
    let cli = inst.cli().args(args.iter().copied());
    let call = thread::spawn(move || cli.run().envelope.unwrap());
    // Well under the minute after which it is given up.
    for _ in 0..20 {
        if call.is_finished() {
            break;
        }
        advance(inst, 1_000);
        thread::sleep(Duration::from_millis(50));
    }
    call.join().unwrap()
}

/// A message sent now goes in once the terminal was left alone: a shell may still draw when the first seconds pass.
#[track_caller]
pub fn goes_in(inst: &Instance, args: &[&str]) -> Value {
    let out = answer(inst, args);
    assert_eq!(out["ok"], true, "{out}: {}", screen(inst, args[2]));
    out["result"].clone()
}

/// A message sent now waits for the user's line: it fails after a minute, without having gone in.
pub fn is_held(inst: &Instance, t: &str) {
    let call = waiting(inst, &["terminal", "send", t, "MSG"], HELD);
    let rows = ok(inst, &["terminal", "list"]);
    let row = rows.as_array().unwrap().iter().find(|r| r["id"] == t).unwrap();
    assert_eq!(row["held"], json!(["a command"]), "the app names who waits: {row}");
    advance(inst, 60_000);
    let out = call.join().unwrap();
    assert_eq!(out["error"]["code"], "busy", "{out}");
    assert!(!screen(inst, t).contains("MSG"), "{}", screen(inst, t));
}

/// The user's key, taken by the core when this returns: a command on another connection comes after it.
pub fn press(app: &mut TestApp, stream: u32, bytes: &[u8]) {
    app.input(stream, bytes);
    app.ok("usage.show", json!({}));
}

#[cfg(target_os = "linux")]
pub fn foreground(inst: &Instance, t: &str) -> String {
    let rows = ok(inst, &["terminal", "list"]);
    let row = rows.as_array().unwrap().iter().find(|r| r["id"] == t);
    row.and_then(|r| r["foreground"].as_str())
        .unwrap_or_default()
        .to_owned()
}
