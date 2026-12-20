//! One session hook, two instances (dogfooding, DECISIONS "Agent decisions (2026-12-20): dogfooding", AC-RESUME-31):
//! the daily driver and a dev build run with `ZOOKEEPR_ALLOW_REAL_HOME=1` keep the same hook entry in the same
//! Claude Code config. Each terminal's agent reports to its own instance, one instance's opt-out leaves the entry the
//! other still keeps, and the last opt-out removes it. Real daemons; helpers from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::path::Path;

use serde_json::{Value, json};
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

const U: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";
const V: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";
const W: &str = "9b2e4f1a-3c5d-4e6f-8a7b-1c2d3e4f5a6b";

/// An instance using the "real" home `shared`: its Claude Code config and its user state dir are the shared ones.
fn instance(shared: &Path, session: &str) -> Instance {
    let inst = Instance::builder()
        .fake_harnesses(&["claude"])
        .bootstrap_env("ZOOKEEPR_ALLOW_REAL_HOME", "1")
        .bootstrap_env("CLAUDE_CONFIG_DIR", shared.join("claude").to_str().unwrap())
        .bootstrap_env("XDG_STATE_HOME", shared.join("state").to_str().unwrap())
        .build();
    inst.fake().plan(
        "[default]\nscript = \"hold.zkfake\"\n[[launch]]\nharness = \"claude\"\nargv = []\nscript = \"typed.zkfake\"\n",
    );
    inst.fake()
        .script("hold.zkfake", "session hook\nprint ready\nwait ctl\n");
    inst.fake().script(
        "typed.zkfake",
        &format!("session hook {session}\nemit 7501 state=working app=claude-code\nwait ctl\n"),
    );
    inst
}

fn record(inst: &Instance, t: &str) -> Value {
    inst.workspace_json().unwrap()["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == t)
        .cloned()
        .unwrap_or_else(|| panic!("no record {t}"))
}

/// A shell tab of `inst` running the fake `claude` typed by hand; returns the tab and the agent's pid.
fn typed_agent(inst: &Instance) -> (String, u64) {
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let cwd = dir.to_string_lossy().into_owned();
    let new = inst.cli().args(["terminal", "new", "--cwd", &cwd]).run();
    let t = new.assert_ok()["id"].as_str().unwrap().to_owned();
    let program = inst.path("fakebin/claude");
    inst.cli()
        .args(["terminal", "send", &t, program.to_str().unwrap()])
        .run()
        .assert_ok();
    let launch = wait_for("the typed agent", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t.as_str() && l["mode"] != "help")
    });
    (t, launch["pid"].as_u64().unwrap())
}

/// Waits until the record of tab `t` names session `id`.
#[track_caller]
fn session_reaches(inst: &Instance, t: &str, id: &str) {
    wait_for(&format!("session {id} on {t}"), PATIENCE, || {
        (record(inst, t)["typed_agent"]["session_id"] == id).then_some(())
    });
}

/// `harness_hooks` off for `inst`, as its app pushes it; returns once its hook worker applied it.
fn opt_out(inst: &Instance, registry: &Path) {
    let mut app = TestApp::connect(inst);
    app.ok("core.settings", json!({"resume": {"harness_hooks": false}}));
    let mine = registry.join(format!("{}.json", inst.layout().instance8));
    wait_for("the opt-out applied", PATIENCE, || {
        (!mine.exists() && inst.core_log().contains("on=false")).then_some(())
    });
}

fn hooked(settings: &Path) -> bool {
    std::fs::read_to_string(settings).is_ok_and(|text| text.contains("agent report-session claude"))
}

#[test]
fn one_instances_opt_out_keeps_the_others_capture() {
    // AC-RESUME-31
    // The "real home" both instances share: a test root of its own, outside either instance.
    let shared = zookeepr_testkit::instance::unique_base(None);
    let alpha = instance(&shared, U);
    let dev = instance(&shared, V);
    std::fs::create_dir_all(shared.join("claude")).unwrap();
    let settings = shared.join("claude").join("settings.json");
    let registry = shared.join("state").join("zookeepr").join("hooks");
    alpha.start_daemon_direct();
    dev.start_daemon_direct();
    wait_for("both instances keep the hook", PATIENCE, || {
        // The records, not the lock file beside them.
        let records = std::fs::read_dir(&registry).map_or(0, |dir| {
            dir.flatten()
                .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
                .count()
        });
        (hooked(&settings) && records == 2).then_some(())
    });

    // The same entry routes each terminal's report to its own instance.
    let (a, _) = typed_agent(&alpha);
    let (d, dev_agent) = typed_agent(&dev);
    session_reaches(&alpha, &a, U);
    session_reaches(&dev, &d, V);
    assert_ne!(record(&alpha, &a)["typed_agent"]["session_id"], V);

    // The daily driver opts out: the dev instance still keeps the entry, and its agent still reports.
    opt_out(&alpha, &registry);
    assert!(hooked(&settings), "the opt-out removed the hook the dev instance keeps");
    dev.fake().ctl(dev_agent).send(&format!("session hook {W} clear"));
    session_reaches(&dev, &d, W);

    // The last instance that kept it opts out: the entry goes.
    opt_out(&dev, &registry);
    assert!(!hooked(&settings), "the last opt-out left the hook");
    drop((alpha, dev));
    zookeepr_testkit::instance::remove_tree(&shared);
}
