//! Going back to the released build and forward again. `ZOOKEEPR_PREVIOUS_BIN` names the `zookeepr` of the last
//! release (the nightly run downloads it); without it the test says it was not run. A state file this build changed in
//! a way that one cannot read fails here: its core does not start.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::process::Stdio;

use serde_json::{Value, json};
use zookeepr::core::dispatch::METHODS;
use zookeepr_proto::frame::Kind;
use zookeepr_proto::msg::Reply;
use zookeepr_proto::since;
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// The answer of `previous` run on the instance's home.
fn old(inst: &Instance, previous: &str, args: &[&str]) -> Value {
    let mut command = inst.command(previous);
    command.args(args).stdout(Stdio::piped());
    let out = command.output().expect("the previous build runs");
    let answer: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    assert_eq!(answer["ok"], true, "{args:?}: {answer} {}", inst.core_log());
    answer["result"].clone()
}

fn count(rows: &Value) -> usize {
    rows.as_array().map_or(0, Vec::len)
}

#[test]
fn the_released_build_starts_on_this_builds_state_and_nothing_is_lost() {
    // AC-PERSIST-36
    let Some(previous) = std::env::var_os("ZOOKEEPR_PREVIOUS_BIN") else {
        return zookeepr_testkit::skip_without("previous-release", "ZOOKEEPR_PREVIOUS_BIN names no released zookeepr");
    };
    let previous = previous.to_str().expect("a UTF-8 path").to_owned();
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"typed.zkfake\"\n");
    inst.fake().script(
        "typed.zkfake",
        "session hook 0150dfa9-cfda-469c-aca4-03b1d25b2a8f\nemit 7501 state=working app=claude-code\nwait ctl\n",
    );
    inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    app.set_up_agents();
    // The released core has none of the test's stand-ins, and an agent it resumes in vain leaves a shell without options.
    app.ok(
        "core.settings",
        json!({"resume": {"harness_hooks": true, "enabled": false}}),
    );
    drop(app);
    let dir = inst.path("src/w");
    // A repository with a change, for a note on it.
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        let mut command = inst.command("git");
        command
            .current_dir(&dir)
            .args(["-c", "user.name=zk", "-c", "user.email=zk@example.invalid"]);
        assert!(command.args(args).status().expect("git runs").success(), "git {args:?}");
    };
    let in_repo = |args: &[&str]| {
        let mut command = inst.command(inst.zookeepr());
        command.current_dir(&dir).args(args).stdout(Stdio::piped());
        let out = command.output().expect("zookeepr runs");
        let answer: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
        assert_eq!(answer["ok"], true, "{args:?}: {answer}");
        answer["result"].clone()
    };
    git(&["init", "-q"]);
    std::fs::write(dir.join("f.txt"), "one\n").unwrap();
    git(&["add", "f.txt"]);
    git(&["commit", "-qm", "one"]);
    std::fs::write(dir.join("f.txt"), "two\n").unwrap();
    ok(&inst, &["project", "add", dir.to_str().unwrap()]);
    in_repo(&["changes", "note", "f.txt:1", "remember"]);
    let cwd = dir.to_string_lossy().into_owned();
    let new = || {
        ok(&inst, &["terminal", "new", "--cwd", &cwd])["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (typed, closed) = (new(), new());
    let line = format!("'{}' --model opus", inst.path("fakebin/claude").display());
    ok(&inst, &["terminal", "send", &typed, &line]);
    wait_for("the typed agent's options", PATIENCE, || {
        inst.tabs_json()?["options"].as_array()?.first().map(|_| ())
    });
    ok(&inst, &["terminal", "close", &closed, "--force"]);
    ok(&inst, &["core", "stop"]);

    assert_eq!(count(&old(&inst, &previous, &["terminal", "list"])), 1);
    old(&inst, &previous, &["core", "stop"]);

    inst.start_daemon_direct();
    assert_eq!(count(&ok(&inst, &["terminal", "list"])), 1);
    assert_eq!(count(&ok(&inst, &["terminal", "closed"])), 1);
    assert_eq!(inst.tabs_json().unwrap()["options"][0]["options"][1], "opus");
    let notes = in_repo(&["changes", "notes"]).to_string();
    assert!(notes.contains("remember"), "{notes}");
}

/// The same by `core restart`, as the released app's button does it: this build hands its running terminals over, with
/// everything it has to say about them, and the released core starts on what is left.
#[test]
fn the_released_build_starts_after_a_restart_with_a_line_half_typed() {
    // AC-PERSIST-36
    let Some(previous) = std::env::var_os("ZOOKEEPR_PREVIOUS_BIN") else {
        return zookeepr_testkit::skip_without("previous-release", "ZOOKEEPR_PREVIOUS_BIN names no released zookeepr");
    };
    let previous = previous.to_str().expect("a UTF-8 path").to_owned();
    let inst = Instance::builder().build();
    inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    let shell = app.terminal(&["cat"], None);
    let stream = app.attach(&shell, 80, 24, true);
    app.until_painted(stream);
    app.input(stream, b"half");
    wait_for("the half line", PATIENCE, || {
        app.read(&shell, 100)["text"].as_str()?.contains("half").then_some(())
    });
    let closed = app.terminal(&["cat"], None);
    ok(&inst, &["terminal", "close", &closed, "--force"]);

    let mut daemon = inst.daemon();
    let mut admin = RawConn::connect(inst.socket()).expect("the core");
    admin.send("core.restart", json!({"if_idle": false})).expect("asked");
    daemon.wait_exit(PATIENCE);
    drop(app);
    let kept = inst.tabs_json().expect("tabs.json");
    assert_eq!(kept["unfinished"], json!([shell]), "{kept}");
    // What a poll that lowered Claude's usage leaves, as `usage::store` writes it.
    let usage = json!({"version": 1, "env": "native", "readings": [], "backoff": [],
        "lowered": [{"kind": "session", "used_pct": 40.0, "window_min": 300}]});
    std::fs::write(inst.state().join("usage.json"), usage.to_string()).expect("usage.json");

    let listed = old(&inst, &previous, &["terminal", "list"]);
    assert_eq!(count(&listed), 1, "{listed}");
    old(&inst, &previous, &["core", "stop"]);

    inst.start_daemon_direct();
    assert_eq!(count(&ok(&inst, &["terminal", "list"])), 1);
    assert_eq!(count(&ok(&inst, &["terminal", "closed"])), 1);
}

/// The methods of this build that the released core does not have and the app never sends: the command line's alone.
const COMMAND_LINE_ONLY: [&str; 2] = ["terminal.send_key", "terminal.wait"];

#[test]
fn whatever_is_new_for_the_released_core_is_listed() {
    // AC-PERSIST-37
    let Some(previous) = std::env::var_os("ZOOKEEPR_PREVIOUS_BIN") else {
        return zookeepr_testkit::skip_without("previous-release", "ZOOKEEPR_PREVIOUS_BIN names no released zookeepr");
    };
    let previous = previous.to_str().expect("a UTF-8 path").to_owned();
    let inst = Instance::builder().build();
    old(&inst, &previous, &["terminal", "list"]);
    let features = TestApp::connect(&inst).welcome["features"].clone();
    let mut conn = RawConn::connect(inst.socket()).expect("the released core");
    // The verbs that act on the whole core take no parameters to refuse; they are as old as the protocol.
    for (method, _) in METHODS.iter().filter(|(method, _)| !method.starts_with("core.")) {
        // Not an object: a method the core knows refuses it before it does anything.
        let Reply::Err(err) = conn.call(method, json!(7)).expect("an answer") else {
            continue;
        };
        if !err.message.contains("unknown method") {
            continue;
        }
        assert!(
            since::feature(method).is_some() || COMMAND_LINE_ONLY.contains(method),
            "{method} is new: list it in zookeepr_proto::since with the feature the app must see first, or here"
        );
    }
    // One it has since is listed by it: the app goes by that alone.
    let listed = |feature: &str| {
        let features = features.as_array().expect("features").iter();
        features.filter_map(Value::as_str).any(|f| f == feature)
    };
    for (method, feature) in since::METHODS {
        let answer = conn.call(method, json!(7)).expect("an answer");
        let unknown = matches!(&answer, Reply::Err(err) if err.message.contains("unknown method"));
        assert_eq!(!unknown, listed(feature), "{method}: {answer:?}");
    }
    // A frame kind it does not know ends the connection. Those after its last one need a feature of their own.
    assert_eq!(
        &Kind::ALL[9..],
        [Kind::Wheel],
        "gate a new frame kind as `since::WHEEL` does"
    );
    old(&inst, &previous, &["core", "stop"]);
}
