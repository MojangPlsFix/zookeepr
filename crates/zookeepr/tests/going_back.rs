//! Going back to the released build and forward again. `ZOOKEEPR_PREVIOUS_BIN` names the `zookeepr` of the last
//! release (the nightly run downloads it); without it the test says it was not run. A state file this build changed in
//! a way that one cannot read fails here: its core does not start.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::process::Stdio;

use serde_json::Value;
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
    TestApp::connect(&inst).set_up_agents();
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
