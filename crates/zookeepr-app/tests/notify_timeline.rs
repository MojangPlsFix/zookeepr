//! AC-TRAY-13 (M3.A11; D30): the `s-notify` timeline of docs/ui/FIXTURES.md §7.11, replayed from its fixture
//! against a real daemon with fake harnesses on the virtual clock. The app's view is the fixture's: the window
//! shows `t_update_ui_plan`'s tab, unfocused until the `window_focus` step. The daemon's `attention` events, which
//! the app turns into its notifications, are exactly toasts #1–#5: none for a rate-limited, repeated, watched or
//! non-trigger step. The notification click (the last step) is the app's (M3.U9) and raises nothing here.
//!
//! It drives `target/e2e/bin/` (`just e2e-build`), so it runs only with the `int-tests` feature (`just test-int`).
#![cfg(all(feature = "int-tests", target_os = "linux"))]

use std::collections::HashMap;
use std::fs;
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::fake::Ctl;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

/// Long enough for an event to arrive if one were sent.
const QUIET: Duration = Duration::from_millis(100);

/// The fixture's agent tabs and the harness each runs (base-c3).
const AGENTS: [(&str, &str); 3] = [
    ("t_update_ui_plan", "claude"),
    ("t_herdr_omp", "omp"),
    ("t_login_codex", "codex"),
];

fn fixture() -> toml::Table {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/ui/fixtures/scenarios/s-notify.toml");
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    toml::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// A fake `harness` waiting for control lines; returns its terminal id and control channel.
fn agent(inst: &Instance, harness: &str) -> (String, Ctl) {
    let dir = inst.path(&format!("src/{harness}"));
    fs::create_dir_all(&dir).unwrap();
    let spawned = inst
        .cli()
        .args(["agent", "spawn", harness, "--cwd", dir.to_str().unwrap()])
        .run()
        .assert_ok()
        .clone();
    let t = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    let launch = wait_for("the fake launch", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t.as_str())
    });
    (t, inst.fake().ctl(launch["pid"].as_u64().unwrap()))
}

fn events(app: &TestApp, ev: &str) -> Vec<Value> {
    app.events
        .iter()
        .map(|e| serde_json::to_value(e).unwrap())
        .filter(|e| e["ev"] == ev)
        .collect()
}

/// The `attention` events so far, as `(terminal, reason)`, after a quiet spell.
fn attention(app: &mut TestApp) -> Vec<(String, String)> {
    app.drain_for(QUIET);
    events(app, "attention")
        .iter()
        .map(|e| {
            (
                e["terminal"].as_str().unwrap().to_owned(),
                e["reason"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// The OSC 7501 report the agent's program prints: its status word and message. A new word is awaited as its
/// `status` event; a repeated report may send none, so a quiet spell lets it land.
fn emit(app: &mut TestApp, ctl: &Ctl, state: &str, msg: Option<&str>, repeat: bool) {
    let line = match msg {
        Some(msg) => format!("emit 7501 state={state} msg=\"{msg}\""),
        None => format!("emit 7501 state={state}"),
    };
    let before = events(app, "status").len();
    ctl.send(&line);
    if repeat {
        app.drain_for(QUIET);
    } else {
        app.until(&line, |a| events(a, "status").len() > before);
    }
}

#[test]
fn ac_tray_13_s_notify_timeline_raises_toasts_1_to_5() {
    let s = fixture();
    let inst = Instance::builder()
        .fake_harnesses(&AGENTS.map(|(_, h)| h))
        .virtual_clock()
        .build();
    inst.fake().plan("[default]\nscript = \"ctl.zkfake\"\n");
    inst.fake().script("ctl.zkfake", "wait ctl\n");
    inst.start_daemon_direct();
    let clock = inst.clock();
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    let agents: HashMap<&str, (String, Ctl)> = AGENTS.iter().map(|&(tab, h)| (tab, agent(&inst, h))).collect();
    let id = |tab: &str| agents[tab].0.clone();
    // Every agent works before the timeline starts (base-c3, and the fixture's delta for `t_update_ui_plan`).
    let mut word: HashMap<&str, String> = HashMap::new();
    for (tab, (_, ctl)) in &agents {
        emit(&mut app, ctl, "working", None, false);
        word.insert(*tab, "working".to_owned());
    }
    let focused = s
        .get("window")
        .and_then(|w| w.get("focused"))
        .and_then(toml::Value::as_bool);
    let view = |app: &mut TestApp, focused: bool| {
        app.ok(
            "app.view",
            json!({"visible": true, "focused": focused, "visible_terminal": id("t_update_ui_plan")}),
        );
    };
    view(&mut app, focused.unwrap_or(true));
    assert_eq!(attention(&mut app), []);

    let mut now = 0;
    let mut raised = 0;
    for step in s["timeline"].as_array().expect("[[timeline]]") {
        let t_ms = step["t_ms"].as_integer().expect("t_ms") as u64;
        clock.advance(Duration::from_millis(t_ms - now));
        now = t_ms;
        let mut want = None;
        if let Some(event) = step.get("event") {
            let tab = event["terminal"].as_str().expect("terminal");
            let state = event["status"].as_str().expect("status");
            let repeat = word.insert(tab, state.to_owned()).as_deref() == Some(state);
            let msg = event.get("msg").and_then(toml::Value::as_str);
            emit(&mut app, &agents[tab].1, state, msg, repeat);
            let toast = step
                .get("expect")
                .and_then(|e| e.get("toast"))
                .and_then(toml::Value::as_str);
            want = toast
                .filter(|t| t.starts_with('#'))
                .map(|_| (id(tab), state.to_owned()));
        }
        if let Some(platform) = step.get("platform")
            && platform["kind"].as_str() == Some("window_focus")
        {
            view(&mut app, platform["focused"].as_bool().expect("focused"));
        }
        let got = attention(&mut app);
        let new = &got[raised..];
        assert_eq!(new, want.as_slice(), "at +{t_ms} ms: {step}");
        raised = got.len();
    }
    let toasts = s["expect"]["toasts"].as_integer().expect("[expect] toasts") as usize;
    assert_eq!(raised, toasts);
}
