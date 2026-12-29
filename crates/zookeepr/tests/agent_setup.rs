//! The agents' setup against a real core (User decisions 2026-12-22, AC-SKILL-22 to AC-SKILL-26): skill and session
//! hook as one, over the wire and across restarts. The rules themselves are unit tests (`agent/setup_tests.rs`,
//! `agent/setup/sys_tests.rs`); here they run in `core serve`, with fake harnesses on its `PATH`. Helpers come from
//! `just e2e-build`.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};
use zookeepr::agent::harness::Harness;
use zookeepr::agent::hooks;
use zookeepr::skill::stub;
use zookeepr::term::spawn::Os;
use zookeepr_testkit::{FakeHarness, Instance, PATIENCE, TestApp, wait_for};

/// `[harness, state]` of every row.
fn states(status: &Value) -> Value {
    let rows = status["harnesses"].as_array().expect("harnesses");
    rows.iter().map(|row| json!([row["harness"], row["state"]])).collect()
}

fn offered(status: &Value) -> bool {
    let rows = status["harnesses"].as_array().expect("harnesses");
    rows.iter().any(|row| row["offer"] == true)
}

fn status(inst: &Instance) -> Value {
    TestApp::connect(inst).ok("setup.status", json!({}))
}

/// Another core takes over, as after an update or a reboot.
fn restart(inst: &Instance) {
    let before = inst.daemon();
    inst.cli().args(["core", "restart"]).run().assert_ok();
    wait_for("the next core", PATIENCE, || {
        inst.try_daemon().filter(|now| !now.same_process(&before)).map(drop)
    });
}

/// What the setup wrote: every file in the harness config dirs and the skill roots.
fn written(inst: &Instance) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut open = vec![inst.path("providers"), inst.path("skills")];
    while let Some(dir) = open.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                open.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

#[test]
fn nothing_is_written_before_the_user_agrees_and_removed_stays_removed() {
    // AC-SKILL-22, AC-SKILL-23, AC-SKILL-24
    let inst = Instance::builder().fake_harnesses(&["claude", "codex", "pi"]).build();
    inst.start_daemon_direct();
    let fresh = status(&inst);
    let none = json!([
        ["claude", "not_installed"],
        ["codex", "not_installed"],
        ["pi", "not_installed"]
    ]);
    assert_eq!(states(&fresh), none, "omp is not here, so it has no row");
    assert!(offered(&fresh) && fresh["answered"] == false, "{fresh}");
    restart(&inst);
    assert_eq!(status(&inst), fresh);
    assert_eq!(written(&inst), Vec::<PathBuf>::new());

    let mut app = TestApp::connect(&inst);
    let two = app.ok("setup.install", json!({"harnesses": ["codex", "pi"]}));
    let set_up = json!([["claude", "not_installed"], ["codex", "installed"], ["pi", "installed"]]);
    assert_eq!(states(&two), set_up);
    assert!(two["answered"] == true && !offered(&two), "{two}");
    // Codex goes; the skill it shares with Pi stays, and neither a restart nor the app's settings bring it back.
    let after = app.ok("setup.remove", json!({"harness": "codex"}));
    let left = json!([
        ["claude", "not_installed"],
        ["codex", "not_installed"],
        ["pi", "installed"]
    ]);
    assert_eq!(states(&after), left);
    assert!(inst.path("skills/agents/zookeepr/SKILL.md").is_file());
    drop(app);
    let files = written(&inst);
    restart(&inst);
    let mut app = TestApp::connect(&inst);
    app.ok("core.settings", json!({"resume": {"harness_hooks": true}}));
    assert_eq!(states(&app.ok("setup.status", json!({}))), left);
    assert_eq!(written(&inst), files);
    let last = app.ok("setup.remove", json!({"harness": "pi"}));
    assert_eq!(states(&last), none);
    assert!(!inst.path("skills/agents/zookeepr").exists());
    inst.assert_sentinels_untouched();
}

#[test]
fn an_alpha_2_install_keeps_its_hook_and_is_offered_the_rest_once() {
    // AC-SKILL-25: alpha 2 wrote the hook and kept no record; this core must not touch it before the answer.
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    let settings = inst.path("providers/claude/settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let group = hooks::group(&Harness::Claude.mark(), Os::HOST);
    let hook = hooks::install(Some("{\n  \"model\": \"opus\"\n}\n"), &group)
        .unwrap()
        .unwrap();
    fs::write(&settings, &hook).unwrap();
    inst.start_daemon_direct();
    let found = status(&inst);
    assert_eq!(states(&found), json!([["claude", "update_available"]]));
    assert!(offered(&found), "{found}");
    let declined = TestApp::connect(&inst).ok("setup.answer", json!({"answer": "not_now"}));
    assert!(declined["answered"] == true && !offered(&declined), "{declined}");
    restart(&inst);
    assert!(!offered(&status(&inst)));
    assert_eq!(fs::read_to_string(&settings).unwrap(), hook);
    assert_eq!(written(&inst), std::slice::from_ref(&settings));
    // From the page it is completed like any other.
    TestApp::connect(&inst).set_up_agents();
    assert_eq!(fs::read_to_string(&settings).unwrap(), hook);
    assert_eq!(
        fs::read_to_string(inst.path("skills/claude/zookeepr/SKILL.md")).unwrap(),
        stub()
    );
}

#[test]
fn a_harness_installed_while_the_core_runs_is_found_and_offered() {
    // AC-SKILL-25
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    app.set_up_agents();
    FakeHarness::install_at(inst.root(), &inst.helper("zk-fake-harness"), &["pi"]);
    let found = app.ok("setup.status", json!({}));
    assert_eq!(
        states(&found),
        json!([["claude", "installed"], ["pi", "not_installed"]])
    );
    assert!(offered(&found) && found["answered"] == true, "{found}");
    let declined = app.ok("setup.answer", json!({"answer": "not_now"}));
    assert!(!offered(&declined), "{declined}");
}

#[test]
fn without_harness_hooks_only_the_skill_is_set_up() {
    // AC-SKILL-26
    let inst = Instance::builder().fake_harnesses(&["claude", "codex"]).build();
    inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    app.set_up_agents();
    app.ok("setup.remove", json!({"harness": "codex"}));
    let hooked = |file: &str| {
        let text = fs::read_to_string(inst.path("providers").join(file)).unwrap_or_default();
        text.contains("SessionStart")
    };
    assert!(hooked("claude/settings.json") && !hooked("codex/hooks.json"));

    // The answer to a request comes after the switch pushed before it was applied.
    app.ok("core.settings", json!({"resume": {"harness_hooks": false}}));
    let off = app.ok("setup.status", json!({}));
    assert_eq!(off["hooks_off"], true);
    assert_eq!(off["harnesses"][0]["state"], "installed", "{off}");
    assert!(!hooked("claude/settings.json"));
    // On again: only what the user set up comes back.
    app.ok("core.settings", json!({"resume": {"harness_hooks": true}}));
    let on = app.ok("setup.status", json!({}));
    assert_eq!(
        states(&on),
        json!([["claude", "installed"], ["codex", "not_installed"]])
    );
    assert!(hooked("claude/settings.json") && !hooked("codex/hooks.json"));
}
