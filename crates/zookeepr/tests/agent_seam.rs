//! A harness is one table entry (INT-10, the `zk-add-harness` skill): the test-only fifth harness, which no
//! lifecycle, IPC or UI code names, played by the same `zk-fake-harness` as the real four. It launches, reports
//! status, is listed, takes a pasted image path and resumes. Helpers come from `just e2e-build`.
#![cfg(feature = "test-hooks")]

use std::path::Path;

use serde_json::{Value, json};
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

const KEY: &str = "zk-test-harness";

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// The fake's launches of terminal `t`, in order.
fn launches(inst: &Instance, t: &str) -> Vec<Value> {
    inst.fake()
        .launches()
        .into_iter()
        .filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t)
        .collect()
}

fn argv(launch: &Value) -> Vec<String> {
    let mut argv = vec![launch["name"].as_str().unwrap().to_owned()];
    argv.extend(zookeepr_testkit::fake_harness::launch_argv(launch));
    argv
}

fn row<'a>(rows: &'a Value, t: &str, key: &str) -> Option<&'a Value> {
    rows.as_array().unwrap().iter().find(|r| r[key] == t)
}

#[test]
fn a_fifth_harness_launches_reports_is_listed_takes_an_image_and_resumes() {
    let inst = Instance::builder().fake_harnesses(&[KEY]).build();
    inst.fake().plan("[default]\nscript = \"seam.zkfake\"\n");
    inst.fake().script(
        "seam.zkfake",
        &format!("emit 7501 state=blocked app={KEY} msg=Allow\nprint ready\nwait ctl\n"),
    );
    inst.start_daemon_direct();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let cwd = dir.to_string_lossy().into_owned();

    // Installed and launched.
    let status = ok(&inst, &["core", "status"]);
    assert!(
        status["harnesses"].as_array().unwrap().contains(&json!(KEY)),
        "{status}"
    );
    let spawned = ok(&inst, &["agent", "spawn", KEY, "--cwd", &cwd, "--prompt", "P"]);
    let t = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    let session = spawned["session_id"].as_str().unwrap().to_owned();
    let described = json!({"key": KEY, "name": "Test Harness"});
    assert!(
        status["harness_descriptors"].as_array().unwrap().contains(&described),
        "{status}"
    );
    let launch = wait_for("the launch", PATIENCE, || launches(&inst, &t).first().cloned());
    assert_eq!(argv(&launch), [KEY, "--session-id", &session, "--", "P"]);

    // Status and lists name it by its key.
    let agent = wait_for("the blocked status", PATIENCE, || {
        let agents = ok(&inst, &["agent", "list"]);
        row(&agents, &t, "terminal")
            .filter(|r| r["state"] == "blocked")
            .cloned()
    });
    assert_eq!((&agent["harness"], &agent["app"]), (&json!(KEY), &json!(KEY)));
    let terminals = ok(&inst, &["terminal", "list"]);
    let terminal = row(&terminals, &t, "id").unwrap();
    assert_eq!(terminal["harness"], KEY);
    assert_eq!(terminal["status"]["harness"], KEY, "the key travels with the status");

    // An image paste as the app does it: the file on the terminal's machine, its path into the program.
    let mut app = TestApp::connect(&inst);
    let put = app.ok(
        "terminal.put_file",
        json!({"id": t, "name": "shot.png", "data": zookeepr_proto::base64::encode(b"png")}),
    );
    let path = put["path"].as_str().unwrap().to_owned();
    let stream = app.attach(&t, 120, 40, true);
    app.input(stream, format!("{path}\r").as_bytes());
    let pid = launch["pid"].as_u64().unwrap();
    // A `wait input` script line takes `\` as an escape.
    let typed = path.replace('\\', r"\\");
    inst.fake().ctl(pid).send(&format!("wait input {typed}"));
    inst.fake().ctl(pid).send("print pasted");
    wait_for("the image path read by the harness", PATIENCE, || {
        let screen = app.read(&t, 20);
        screen["text"].as_str().unwrap().contains("pasted").then_some(())
    });
    drop(app);

    // A lost core: it comes back in the same session.
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
    let resumed = wait_for("the resume", PATIENCE, || launches(&inst, &t).get(1).cloned());
    assert_eq!(argv(&resumed), [KEY, "--session-id", &session]);
    // As paths: Windows spells the separators its own way.
    assert_eq!(Path::new(resumed["cwd"].as_str().unwrap()), dir);
}
