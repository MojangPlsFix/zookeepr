//! `zookeepr errors` against a real daemon (AC-ERR-01 to AC-ERR-04): errors a daemon really logs, once with a count,
//! with nothing of what a user or an agent wrote, and the app told when they change.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use std::fs;
use std::path::Path;

use serde_json::{Value, json};
use zookeepr_testkit::{Instance, TestApp};

/// Every place a user's own words reach the state files from: a file name, a prompt, a token, an account.
const PLANTED: [&str; 4] = [
    "acme-secret",
    "planted prompt words",
    "tok_9aF3kQ81LmZx77Pw20",
    "mira@example.com",
];

/// A daemon start with both state files of the workspace unusable, which it logs as errors.
fn start_with_a_broken_workspace(inst: &Instance) {
    let broken = json!({"version": 3, "env": "native", "projects": PLANTED}).to_string();
    for name in ["workspace.json", "workspace.json.bak"] {
        fs::write(inst.state().join(name), &broken).unwrap();
    }
    inst.cli().arg("status").run().assert_ok();
    inst.cli().args(["core", "stop"]).run().assert_ok();
}

fn errors(inst: &Instance) -> Vec<Value> {
    let out = inst.cli().args(["errors", "--json"]).run();
    out.assert_ok()["errors"].as_array().unwrap().clone()
}

/// The planted words in the kept files and in `printed`.
fn assert_clean(state: &Path, printed: &str) {
    let kept = fs::read_to_string(state.join("errors.json")).expect("errors.json");
    let before = fs::read_to_string(state.join("errors.json.bak")).ok();
    for text in [Some(kept.as_str()), before.as_deref(), Some(printed)]
        .into_iter()
        .flatten()
    {
        for word in PLANTED {
            assert!(!text.contains(word), "{word} is in: {text}");
        }
    }
}

#[test]
fn a_repeated_core_error_is_listed_once_and_cleared() {
    let inst = Instance::builder().home_name("acme-secret home").build();
    let out = inst.cli().arg("errors").run();
    assert_eq!((out.exit, out.stdout.as_str()), (0, "No errors.\n"), "{out:?}");
    assert!(
        !inst.daemon_lock_held() && !inst.socket().exists(),
        "listing starts no core"
    );

    fs::create_dir_all(inst.state()).unwrap();
    start_with_a_broken_workspace(&inst);
    let first = errors(&inst);
    assert!(!first.is_empty(), "the start's errors: {}", inst.core_log());
    start_with_a_broken_workspace(&inst);
    let again = errors(&inst);
    assert_eq!(again.len(), first.len(), "{again:?}");
    for error in &again {
        assert_eq!(error["program"], "core");
        assert_eq!(error["count"], 2, "{error}");
        let message = error["message"].as_str().unwrap();
        assert!(
            message.starts_with("state file unusable; starting empty: <state>/"),
            "{message}"
        );
        assert!(inst.core_log().contains("state file unusable; starting empty"));
        let log = error["log"].as_array().unwrap();
        assert!(
            log.iter().any(|line| line.as_str().unwrap().contains(" ERROR ")),
            "the log around it: {error}"
        );
    }
    let text = inst.cli().arg("errors").run().stdout;
    assert!(text.contains("core, 2 times: "), "{text}");
    assert_clean(inst.state(), &(text + &json!(again).to_string()));

    let cleared = inst.cli().args(["errors", "--clear", "--json"]).run();
    assert_eq!(cleared.assert_ok(), &json!({"cleared": first.len()}));
    assert_eq!(errors(&inst), Vec::<Value>::new());
}

#[test]
fn the_app_hears_of_errors_and_of_clearing() {
    let inst = Instance::builder().build();
    fs::create_dir_all(inst.state()).unwrap();
    start_with_a_broken_workspace(&inst);
    let kept = errors(&inst).len();
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    let listed = app.ok("errors.list", json!({}));
    assert_eq!(listed["errors"].as_array().unwrap().len(), kept);
    // A Windows app hands its own to the distros' cores.
    app.ok("errors.app", json!({"errors": [listed["errors"][0]]}));
    let programs = errors(&inst).iter().map(|e| e["program"].clone()).collect::<Vec<_>>();
    assert!(
        programs.contains(&json!("app")) && programs.len() == kept + 1,
        "{programs:?}"
    );

    inst.cli().args(["errors", "--clear"]).run();
    app.until("the errors event", |app| {
        app.events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .any(|event| event["ev"] == "errors" && event["cleared"] == true)
    });
    assert_eq!(app.ok("errors.list", json!({})), json!({"errors": []}));
    assert_eq!(errors(&inst), Vec::<Value>::new());
}
