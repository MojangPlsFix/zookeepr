//! Each harness in turn as one zookeepr no longer supports (the `zk-add-harness` skill, "Retire a harness";
//! `ZOOKEEPR_TEST_RETIRED` stands for its entry's `retired`): the core starts, the others go on, nothing of it is
//! offered, started or resumed, its hook is taken out, its tabs say why, and the release before finds everything as it
//! left it. Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use serde_json::{Value, json};
use zookeepr::agent::harness::{Harness, supported};
use zookeepr_testkit::{DaemonHandle, Instance, PATIENCE, TestApp, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// How often the fake was launched in terminal `t`.
fn launches(inst: &Instance, t: &str) -> usize {
    let of = |l: &Value| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help";
    inst.fake().launches().iter().filter(|l| of(l)).count()
}

fn listed(inst: &Instance, t: &str) -> Value {
    let rows = ok(inst, &["terminal", "list"]);
    let found = rows.as_array().unwrap().iter().find(|row| row["id"] == t);
    found.cloned().unwrap_or_else(|| panic!("no terminal {t}: {rows}"))
}

/// The files below `dir` that name `harness` as our hooks do.
fn hooked(dir: &Path, harness: Harness) -> Vec<PathBuf> {
    let key = harness.key();
    let ours = |text: &str| {
        text.contains(&format!("agent report-session {key}"))
            || text
                .lines()
                .any(|line| line == format!("// ZOOKEEPR_INTEGRATION={key}"))
    };
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(hooked(&path, harness));
        } else if fs::read_to_string(&path).is_ok_and(|text| ours(&text)) {
            found.push(path);
        }
    }
    found
}

/// The core and its PTY holders are gone, as after a power cut.
fn lose(inst: &Instance) {
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
}

fn retired_beside(gone: Harness, stays: Harness) {
    let keys: Vec<&str> = supported().map(Harness::key).collect();
    let inst = Instance::builder().fake_harnesses(&keys).build();
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script("hold.zkfake", "wait ctl\n");
    inst.start_daemon_direct();
    TestApp::connect(&inst).set_up_agents();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let cwd = dir.to_string_lossy().into_owned();
    let [old, other] = [gone, stays].map(|harness| {
        let spawned = ok(&inst, &["agent", "spawn", harness.key(), "--cwd", &cwd]);
        let t = spawned["terminal"]["id"].as_str().unwrap().to_owned();
        wait_for("the launch", PATIENCE, || (launches(&inst, &t) == 1).then_some(()));
        t
    });
    let providers = inst.path("providers");
    let hooks = [gone, stays].map(|harness| hooked(&providers, harness));
    lose(&inst);

    // The release that no longer supports it.
    DaemonHandle::start_direct_with(&inst, &[("ZOOKEEPR_TEST_RETIRED", gone.key())]);
    wait_for("the other agent back", PATIENCE, || {
        (launches(&inst, &other) == 2).then_some(())
    });
    let offered: Vec<&str> = keys.iter().copied().filter(|key| *key != gone.key()).collect();
    assert_eq!(ok(&inst, &["core", "status"])["harnesses"], json!(offered));
    let words = format!("zookeepr no longer supports {}", gone.name());
    let refused = |args: &[&str]| {
        let error = inst
            .cli()
            .args(args.iter().copied())
            .run()
            .assert_err("bad_request")
            .clone();
        assert!(error["message"].as_str().unwrap().contains(&words), "{args:?}: {error}");
    };
    refused(&["agent", "spawn", gone.key(), "--cwd", &cwd]);
    refused(&["agent", "resume", &old]);
    let tab = listed(&inst, &old);
    assert_eq!(
        tab["state"],
        json!({"type": "stopped", "reason": "harness_unsupported"})
    );
    assert_eq!((&tab["running"], launches(&inst, &old)), (&json!(false), 1));
    // The row that tells of it goes with a Remove; a request waits for the start's own work.
    let mut app = TestApp::connect(&inst);
    let row = |status: &Value| {
        let rows = status["harnesses"].as_array().unwrap();
        rows.iter().find(|row| row["harness"] == gone.key()).cloned()
    };
    let told = row(&app.ok("setup.status", json!({}))).expect("a row");
    assert_eq!(told["action"], "remove");
    assert!(told["note"].as_str().unwrap().starts_with(&words), "{told}");
    assert_eq!(hooked(&providers, gone), Vec::<PathBuf>::new());
    assert_eq!(hooked(&providers, stays), hooks[1]);
    drop(app);
    lose(&inst);

    // Back to the release before: the tab and the hook are as they were.
    inst.start_daemon_direct();
    wait_for("the old agent back", PATIENCE, || {
        (launches(&inst, &old) == 2).then_some(())
    });
    TestApp::connect(&inst).ok("setup.status", json!({}));
    assert_eq!(hooked(&providers, gone), hooks[0]);
    lose(&inst);

    DaemonHandle::start_direct_with(&inst, &[("ZOOKEEPR_TEST_RETIRED", gone.key())]);
    let after = TestApp::connect(&inst).ok("setup.remove", json!({"harness": gone.key()}));
    assert_eq!(row(&after), None);
    ok(&inst, &["terminal", "close", &old]);
}

#[test]
fn each_harness_can_be_retired_and_the_others_go_on() {
    // AC-AGENT-57, AC-RESUME-46
    let every: Vec<Harness> = supported().collect();
    thread::scope(|scope| {
        for (at, gone) in every.iter().enumerate() {
            let stays = every[(at + 1) % every.len()];
            scope.spawn(move || retired_beside(*gone, stays));
        }
    });
}
