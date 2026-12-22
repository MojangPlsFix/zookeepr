//! Attention from an agent's status against a real daemon with a fake harness (INT-10; M3.A11, D30): the
//! `attention` event reaches the attached app after the `status` event, for blocked, error and done while the
//! terminal is not watched, never for a watched terminal, a repeated report, BEL, or within 5 s of the last one
//! (virtual clock); and the daemon itself never calls `org.freedesktop.Notifications` (AC-NOTIF-16). The decisions
//! are unit-tested in `status::attention`. Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::bus::FakeSessionBus;
use zookeepr_testkit::{Instance, InstanceBuilder, PATIENCE, TestApp, wait_for};

/// Long enough for an event to arrive if one were sent.
const QUIET: Duration = Duration::from_millis(100);

fn instance(builder: InstanceBuilder) -> Instance {
    let inst = builder.fake_harnesses(&["claude"]).virtual_clock().build();
    inst.fake().plan("[default]\nscript = \"ctl.zkfake\"\n");
    inst.fake().script("ctl.zkfake", "wait ctl\n");
    inst.start_daemon_direct();
    inst
}

/// A fake `claude` waiting for control lines; returns its terminal id and control channel.
fn agent(inst: &Instance) -> (String, zookeepr_testkit::fake::Ctl) {
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let spawned = inst
        .cli()
        .args(["agent", "spawn", "claude", "--cwd", dir.to_str().unwrap()])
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

/// Sends `line` and waits for the `status` event it causes; returns that event's `status`.
fn report(app: &mut TestApp, ctl: &zookeepr_testkit::fake::Ctl, line: &str) -> Value {
    let before = events(app, "status").len();
    ctl.send(line);
    app.until(line, |a| events(a, "status").len() > before);
    events(app, "status")[before]["status"].clone()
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

fn view(app: &mut TestApp, focused: bool, t: &str) {
    app.ok(
        "app.view",
        json!({"visible": true, "focused": focused, "visible_terminal": t}),
    );
}

#[test]
fn attention_reaches_the_app_unless_watched() {
    // AC-NOTIF-01, AC-NOTIF-04, AC-TRAY-13 at the wire: the app shows another tab, unfocused.
    let inst = instance(Instance::builder());
    let clock = inst.clock();
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    let (t, ctl) = agent(&inst);
    view(&mut app, false, &t);
    let raised = |t: &str, reason: &str| (t.to_owned(), reason.to_owned());

    report(&mut app, &ctl, "emit 7501 state=working");
    assert_eq!(attention(&mut app), []);
    let blocked = report(&mut app, &ctl, "emit 7501 state=blocked kind=permission");
    assert_eq!(blocked["state"], "blocked");
    assert_eq!(attention(&mut app), [raised(&t, "blocked")]);
    let order: Vec<Value> = app
        .events
        .iter()
        .map(|e| serde_json::to_value(e).unwrap())
        .filter(|e| e["ev"] == "attention" || (e["ev"] == "status" && e["status"]["state"] == "blocked"))
        .map(|e| e["ev"].clone())
        .collect();
    assert_eq!(order, ["status", "attention"], "the status event comes first");

    // A repeated report and BEL raise nothing.
    report(&mut app, &ctl, "emit 7501 state=blocked kind=permission");
    ctl.send("emit raw \\x07");
    assert_eq!(attention(&mut app).len(), 1);

    // Within 5 s of the last attention (the clock has not moved): suppressed.
    report(&mut app, &ctl, "emit 7501 state=working");
    report(&mut app, &ctl, "emit 7501 state=blocked");
    assert_eq!(attention(&mut app).len(), 1);

    clock.advance(Duration::from_secs(5));
    report(&mut app, &ctl, "emit 7501 state=working");
    let done = report(&mut app, &ctl, "emit 7501 state=done");
    assert_eq!(done["state"], "done");
    assert_eq!(attention(&mut app)[1..], [raised(&t, "done")]);

    // Watched: the terminal in the focused window raises nothing and its result is seen at once.
    view(&mut app, true, &t);
    clock.advance(Duration::from_secs(10));
    for line in [
        "emit 7501 state=working",
        "emit 7501 state=blocked",
        "emit 7501 state=error",
    ] {
        report(&mut app, &ctl, line);
    }
    let seen = events(&app, "status").last().unwrap()["status"].clone();
    assert_eq!(
        (&seen["state"], &seen["seen"]),
        (&json!("idle"), &json!(true)),
        "{seen}"
    );
    assert_eq!(attention(&mut app).len(), 2);

    // The same window unfocused again: an error is raised.
    view(&mut app, false, &t);
    report(&mut app, &ctl, "emit 7501 state=working");
    report(&mut app, &ctl, "emit 7501 state=error");
    assert_eq!(attention(&mut app)[2..], [raised(&t, "error")]);
}

#[test]
fn daemon_never_calls_notifications() {
    // AC-NOTIF-16: no app, a private session bus with a fake notification server in the daemon's environment.
    let bus = match FakeSessionBus::start() {
        Ok(bus) => bus,
        Err(why) => return zookeepr_testkit::skip_without("dbus", &why),
    };
    let (key, address) = bus.env();
    let inst = instance(Instance::builder().bootstrap_env(&key, &address));
    let clock = inst.clock();
    // A CLI-role subscriber watches the status events; it is not an app, so no app is attached.
    let mut watcher = TestApp::connect_as(&inst, "cli");
    watcher.subscribe();
    let (_, ctl) = agent(&inst);
    for (line, want) in [
        ("emit 7501 state=working", "working"),
        ("emit 7501 state=blocked", "blocked"),
        ("emit 7501 state=done", "done"),
    ] {
        assert_eq!(report(&mut watcher, &ctl, line)["state"], want);
        clock.advance(Duration::from_secs(6));
    }
    assert_eq!(attention(&mut watcher), [], "attention is app-only");
    assert_eq!(bus.notify_calls(), []);
    // The bus goes before the instance's leaked-process check.
    drop(bus);
}

#[test]
fn probe_gated_harness_reports_headless() {
    // AC-AGENT-18: a `pi` that asks `OSC 7501;?` and reports working only once answered, with no app attached.
    let inst = Instance::builder().fake_harnesses(&["pi"]).build();
    inst.fake().plan("[default]\nscript = \"probe.zkfake\"\n");
    inst.fake()
        .script("probe.zkfake", "probe\nemit 7501 state=working app=pi\nwait ctl\n");
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let spawned = inst
        .cli()
        .args(["agent", "spawn", "pi", "--cwd", dir.to_str().unwrap()])
        .run()
        .assert_ok()
        .clone();
    let t = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    assert_eq!(inst.daemon().core_status()["app_attached"], false, "no app attached");
    let launch = wait_for("the fake launch", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t.as_str())
    });
    // The 1 s runs from the harness's start: its probe, the reply, then the report.
    let state = || -> Option<Value> {
        let list = inst.cli().args(["agent", "list"]).run().assert_ok().clone();
        list.as_array()?
            .iter()
            .find(|r| r["terminal"] == t.as_str())
            .map(|r| r["state"].clone())
    };
    wait_for("display working within 1 s", Duration::from_secs(1), || {
        (state() == Some(json!("working"))).then_some(())
    });
    let probes = inst.fake().probes(launch["pid"].as_u64().unwrap());
    assert_eq!(probes.len(), 1, "{probes:?}");
    assert_eq!(probes[0]["replied"], true, "the probe was answered: {probes:?}");
    assert!(
        probes[0]["reply"].as_str().is_some_and(|r| r.starts_with("\x1b]7501;")),
        "{probes:?}"
    );
}

#[test]
fn hand_typed_agent_in_shell_tab() {
    // AC-AGENT-21: the fake `claude` typed into a `terminal new` shell tab.
    let inst = instance(Instance::builder());
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let new = inst
        .cli()
        .args(["terminal", "new", "--cwd", dir.to_str().unwrap()])
        .run()
        .assert_ok()
        .clone();
    let t = new["id"].as_str().unwrap().to_owned();
    assert_eq!(
        (&new["kind"], &new["harness"]),
        (&json!("shell"), &Value::Null),
        "{new}"
    );
    let claude = inst.path("fakebin/claude");
    inst.cli()
        .args(["terminal", "send", &t, claude.to_str().unwrap()])
        .run()
        .assert_ok();
    let launch = wait_for("the typed claude", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t.as_str())
    });
    let ctl = inst.fake().ctl(launch["pid"].as_u64().unwrap());
    let status = report(&mut app, &ctl, "emit 7501 state=working app=claude-code");
    assert_eq!(status["state"], "working");
    let list = inst.cli().args(["terminal", "list"]).run().assert_ok().clone();
    let tab = list
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == t.as_str())
        .unwrap()
        .clone();
    assert_eq!(
        (&tab["kind"], &tab["harness"]),
        (&json!("shell"), &json!("claude")),
        "{tab}"
    );
    // Published too, after the status event.
    app.until("the upsert with the harness", |a| {
        a.events
            .iter()
            .map(|e| serde_json::to_value(e).unwrap())
            .any(|e| e["ev"] == "upsert" && e["value"]["id"] == t.as_str() && e["value"]["harness"] == "claude")
    });
    // The record stays a shell's: it resumes as a shell.
    let ws = inst.workspace_json().unwrap();
    let rec = ws["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == t.as_str())
        .unwrap()
        .clone();
    assert_eq!(rec["kind"]["type"], "shell", "{rec}");
}
