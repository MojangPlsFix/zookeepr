//! INT-14 · readings per environment (D49, D52; AC-USE-21): two daemons in separate isolated homes, each with its
//! own Claude credentials and fixture answers, serve only their own readings, read from their own
//! `<h>/providers/`, tagged with their own environment; and `usage.json` through the daemon (AC-USE-44): written by
//! the clean exit, loaded at start with no network call, quarantined when corrupt. The scripted flows of the usage
//! service (watch, throttles, holds, switches) are journey E2E-10. `sentinels` searches everything a daemon left
//! behind for the provider token, the screen content and a secret of its environment (AC-USE-22, AC-USE-23,
//! AC-PERSIST-18, AC-SHELL-22). Helpers come from `just e2e-build`.
#![cfg(feature = "test-hooks")]

#[cfg(unix)]
#[path = "usage_e2e/sentinels.rs"]
mod sentinels;

use std::fs;

use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::usage::{CLAUDE_URL, SENTINEL, claude_200, claude_credentials, http_calls, http_script};
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

/// An instance whose Claude answers `pct` %, refreshed once; returns it with its `events.subscribe` snapshot.
fn home(pct: f64, distro: &str) -> (Instance, Value, Value) {
    let inst = Instance::builder().bootstrap_env("WSL_DISTRO_NAME", distro).build();
    claude_credentials(&inst);
    http_script(&inst, &json!({"claude": [claude_200(pct, 1.0)]}));
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    refresh(&mut app);
    assert_eq!(http_calls(&inst, CLAUDE_URL), 1);
    let snapshot = TestApp::connect_as(&inst, "cli").subscribe();
    let env = inst.daemon().core_status()["env"]["id"].clone();
    (inst, snapshot, env)
}

fn refresh(app: &mut TestApp) {
    let (_, reply) = app.call_op("usage.refresh", json!({"provider": "claude"}));
    assert!(matches!(reply, Reply::Ok(_)), "{reply:?}");
}

fn claude_pct(snapshot: &Value) -> Vec<f64> {
    snapshot["usage"]
        .as_array()
        .expect("usage readings")
        .iter()
        .filter(|r| r["provider"] == "claude")
        .flat_map(|r| r["windows"].as_array().cloned().unwrap_or_default())
        .filter(|w| w["kind"] == "five_hour")
        .filter_map(|w| w["used_pct"].as_f64())
        .collect()
}

/// AC-USE-49: the installed Copilot is asked through the user's login shell, with no `gh` and no account named, and leaves
/// nothing behind; one that would show its token is not asked, and the reading says what is missing.
#[cfg(unix)]
#[test]
fn copilot_is_asked_with_its_own_sign_in() {
    use zookeepr_testkit::usage::fake_copilot;
    let inst = Instance::builder().virtual_clock().build();
    http_script(&inst, &json!({}));
    let user = json!({"login": "mona", "copilot_plan": "business", "quota_snapshots":
        {"premium_interactions": {"entitlement": 300, "percent_remaining": 25.0}}});
    let signed_in = json!({"authInfo": {"type": "env", "host": "https://github.com", "copilotUser": user}});
    let mut app = TestApp::connect(&inst);
    let mut read = |version: &str, result: &Value| {
        fake_copilot(&inst, version, result);
        // Past the 30 s between two reloads.
        inst.clock().advance(std::time::Duration::from_secs(31));
        let (_, reply) = app.call_op("usage.refresh", json!({"provider": "copilot"}));
        let Reply::Ok(value) = reply else { panic!("{reply:?}") };
        value["readings"][0].clone()
    };
    let old = read("1.0.80", &signed_in);
    assert_eq!(
        (&old["status"], &old["failure"]),
        (&json!("error"), &json!("cli_unavailable")),
        "{old}"
    );
    assert!(!inst.path("fake/copilot.log").exists());

    let reading = read("1.0.129", &signed_in);
    assert_eq!(
        (
            &reading["source"],
            &reading["account"],
            &reading["windows"][0]["used_pct"]
        ),
        (&json!("copilot_cli"), &json!("github.com:mona"), &json!(75.0)),
        "{reading}"
    );
    let log = fs::read_to_string(inst.path("fake/copilot.log")).expect("asked once");
    let lines: Vec<&str> = log.lines().collect();
    let scratch = lines[1];
    assert_eq!(
        lines[0],
        format!("--headless --stdio --no-auto-update --prefer-version 1.0.129 --log-dir {scratch}")
    );
    assert!(std::path::Path::new(scratch).starts_with(inst.path("")), "{scratch}");
    assert!(!std::path::Path::new(scratch).exists(), "its log is gone");
    assert_eq!(lines[2], inst.path("providers/copilot").to_str().expect("UTF-8"));

    let out = read("1.0.129", &json!({}));
    assert_eq!(
        (&out["failure"], &out["message"]),
        (
            &json!("missing_credentials"),
            &json!("not signed in here; run copilot login")
        ),
        "{out}"
    );
}

/// AC-USE-49, AC-AGENT-58: AWS's `copilot` is no Copilot CLI: nothing of it shows, and one of GitHub's in its place does.
#[cfg(unix)]
#[test]
fn another_program_named_copilot_shows_nothing() {
    use zookeepr_testkit::usage::{another_copilot, fake_copilot};
    let inst = Instance::builder().virtual_clock().build();
    http_script(&inst, &json!({}));
    another_copilot(&inst);
    let mut app = TestApp::connect(&inst);
    let mut read = || {
        inst.clock().advance(std::time::Duration::from_secs(31));
        let (_, reply) = app.call_op("usage.refresh", json!({"provider": "copilot"}));
        let Reply::Ok(value) = reply else { panic!("{reply:?}") };
        value["readings"][0].clone()
    };
    let offered = || {
        let harnesses = inst.daemon().core_status()["harnesses"].clone();
        harnesses.as_array().expect("a list").contains(&json!("copilot"))
    };
    let none = read();
    assert_eq!(
        (&none["status"], &none["message"]),
        (&json!("unavailable"), &Value::Null),
        "{none}"
    );
    assert!(!offered());
    let agent = |args: &[&str]| inst.cli().args(args.iter().copied()).run();
    assert!(
        !agent(&["agent", "update", "--check"])
            .assert_ok()
            .to_string()
            .contains("copilot")
    );
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let cwd = dir.to_str().expect("UTF-8");
    agent(&["agent", "spawn", "copilot", "--cwd", cwd]).assert_err("harness_not_found");

    fake_copilot(&inst, "1.0.129", &json!({}));
    assert_eq!(read()["message"], "not signed in here; run copilot login");
    assert!(offered());
}

#[test]
fn two_envs_never_substitute() {
    let (a, snap_a, env_a) = home(11.0, "zk-a");
    let (b, snap_b, env_b) = home(77.0, "zk-b");
    // A Linux daemon is its distro's environment; a Windows one is always `native`.
    if cfg!(unix) {
        assert_ne!(env_a, env_b);
    }
    assert_eq!(claude_pct(&snap_a), [11.0], "{snap_a}");
    assert_eq!(claude_pct(&snap_b), [77.0], "{snap_b}");
    for (snapshot, env) in [(&snap_a, &env_a), (&snap_b, &env_b)] {
        for reading in snapshot["usage"].as_array().expect("readings") {
            assert_eq!(&reading["env"], env, "a reading of another environment: {reading}");
        }
    }
    // Each daemon's credential roots are its own home's.
    for inst in [&a, &b] {
        let roots = &inst.layout().providers;
        for root in [&roots.claude, &roots.codex, &roots.copilot] {
            assert!(root.starts_with(inst.root()), "{} is outside <h>", root.display());
        }
    }
}

#[test]
fn a_reading_is_saved_at_the_clean_exit_and_shown_after_a_start_with_no_call() {
    // AC-USE-44. The virtual clock never passes the 5 min debounce: only the clean exit can write the file.
    let inst = Instance::builder().virtual_clock().build();
    claude_credentials(&inst);
    http_script(&inst, &json!({"claude": [claude_200(42.0, 1.0)]}));
    let mut app = TestApp::connect(&inst);
    refresh(&mut app);
    let file = inst.layout().state.join("usage.json");
    assert!(!file.exists(), "debounced");
    inst.cli().args(["core", "stop"]).run().assert_ok();
    wait_for("the core's exit", PATIENCE, || (!inst.daemon_lock_held()).then_some(()));
    let saved = fs::read_to_string(&file).expect("usage.json");
    for secret in [SENTINEL, "Bearer", "Authorization"] {
        assert!(!saved.contains(secret), "{secret} in {saved}");
    }

    let snapshot = TestApp::connect(&inst).subscribe();
    assert_eq!(claude_pct(&snapshot), [42.0], "{snapshot}");
    assert_eq!(http_calls(&inst, CLAUDE_URL), 1, "the start fetches nothing");
}

#[test]
fn a_corrupt_usage_file_is_set_aside_with_its_bytes() {
    // AC-USE-44.
    let inst = Instance::builder().build();
    let state = &inst.layout().state;
    fs::create_dir_all(state).unwrap();
    let garbage = "{\"version\":1,\"providers\":[tr";
    fs::write(state.join("usage.json"), garbage).unwrap();
    let snapshot = TestApp::connect(&inst).subscribe();
    assert_eq!(claude_pct(&snapshot), Vec::<f64>::new(), "{snapshot}");
    let aside: Vec<String> = fs::read_dir(state)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("usage.json.corrupt-")
        })
        .map(|p| fs::read_to_string(p).unwrap())
        .collect();
    assert_eq!(aside, [garbage]);
    assert!(!state.join("usage.json").exists(), "nothing was written over it");
}
