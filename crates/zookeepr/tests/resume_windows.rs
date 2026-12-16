//! Auto-resume on Windows (M3.A8; D10, D41): the killed daemon's kill-on-close job ends the old terminal tree, so
//! the next daemon's resume never runs beside a survivor (AC-RESUME-24). The fakes are `zk-fake-harness` copies;
//! helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", windows))]

use std::fs;

use serde_json::Value;
use zookeepr_testkit::{Instance, PATIENCE, procs, wait_for};

fn launches(inst: &Instance, t: &str) -> Vec<Value> {
    inst.fake()
        .launches()
        .into_iter()
        .filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
        .collect()
}

fn pid(launch: &Value) -> u32 {
    u32::try_from(launch["pid"].as_u64().unwrap()).unwrap()
}

#[test]
fn no_duplicate_after_daemon_kill() {
    // AC-RESUME-24
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
    inst.start_daemon_direct();
    let cwd = inst.path("src/w");
    fs::create_dir_all(&cwd).unwrap();
    let cwd = cwd.to_string_lossy().into_owned();
    let r = inst
        .cli()
        .args(["agent", "spawn", "claude", "--cwd", &cwd])
        .run()
        .assert_ok()
        .clone();
    let t = r["terminal"]["id"].as_str().unwrap().to_owned();
    let u = r["session_id"].as_str().unwrap().to_owned();
    let first = wait_for("the first launch", PATIENCE, || launches(&inst, &t).first().cloned());
    let old = pid(&first);
    let old_start = procs::start_time(old).expect("the first claude.exe runs");

    let mut daemon = inst.daemon();
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
    let resumed = wait_for("the resume launch", PATIENCE, || launches(&inst, &t).get(1).cloned());
    let args: Vec<String> = serde_json::from_value(resumed["argv"].clone()).unwrap();
    assert_eq!(
        (resumed["name"].as_str(), args),
        (Some("claude"), vec!["--resume".to_owned(), u])
    );
    // The resumed process logged its start after the old one was gone: the job ended it with the daemon.
    assert!(
        !procs::alive(old, old_start),
        "the old claude.exe {old} survived the daemon"
    );
    let new = pid(&resumed);
    let new_start = procs::start_time(new).expect("the resumed claude.exe runs");
    assert!(procs::alive(new, new_start));
    assert_eq!(launches(&inst, &t).len(), 2, "exactly one resume");
}
