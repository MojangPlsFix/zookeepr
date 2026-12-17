//! The `status` and `notify` verbs against a real daemon (M3.C1; D44, PLAN §Command table): the `status` shape
//! with the caller, the attached app's view and the ops (AC-CLI-16), from a real terminal reaching its own daemon
//! (AC-SHELL-20), the CLI-verb forms of the app-routing cases (AC-PROTO-43), and `notify` tagged with the caller
//! terminal, `shown:false` with no app (AC-CLI-32). Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::fs;
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::{Cli, Instance, PATIENCE, TestApp, wait_for};

/// Long enough for an event to arrive if one were sent.
const QUIET: Duration = Duration::from_millis(100);

/// Every key of `status.core` (AC-CLI-16).
const CORE_KEYS: [&str; 12] = [
    "running",
    "build",
    "proto",
    "pid",
    "env",
    "started_ms",
    "start_class",
    "safe_mode",
    "live_terminals",
    "persistence",
    "app_attached",
    "warnings",
];

fn instance() -> Instance {
    let inst = Instance::builder().build();
    inst.start_daemon_direct();
    inst.project();
    inst
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// A CLI run as from inside terminal `t`.
fn managed(inst: &Instance, t: &str) -> Cli {
    inst.cli()
        .env("ZOOKEEPR_SOCKET", inst.socket().to_str().unwrap())
        .env("ZOOKEEPR_TERMINAL_ID", t)
}

fn id_of(v: &Value) -> String {
    v["id"].as_str().unwrap().to_owned()
}

fn events(app: &TestApp, ev: &str) -> Vec<Value> {
    app.events
        .iter()
        .map(|e| serde_json::to_value(e).unwrap())
        .filter(|e| e["ev"] == ev)
        .collect()
}

#[test]
fn status_shape() {
    // AC-CLI-16.
    let inst = instance();
    let dir = inst.path("src/app");
    fs::create_dir_all(&dir).unwrap();
    let dir = dir.to_str().unwrap();
    let project = ok(&inst, &["project", "add", dir, "--folder"]);
    let worktree = ok(&inst, &["worktree", "list", "--project", &id_of(&project)])[0].clone();
    let t = id_of(&ok(&inst, &["terminal", "new", "--cwd", dir, "--", "/bin/cat"]));

    let status = managed(&inst, &t).arg("status").run().assert_ok().clone();
    let core = status["core"].as_object().unwrap();
    for key in CORE_KEYS {
        assert!(core.contains_key(key), "core.{key} missing: {}", status["core"]);
    }
    assert_eq!(status["core"]["running"], true);
    assert_eq!(status["core"]["pid"], inst.daemon().pid);
    assert_eq!(status["core"]["app_attached"], false);
    assert_eq!(
        status["caller"],
        json!({"terminal": t, "worktree": worktree["id"], "project": project["id"]})
    );
    assert_eq!(status["ops"], json!([]));
    assert!(status.get("app").is_none(), "no app attached: {status}");

    // An unmanaged caller outside every project has no caller fields.
    let outside = inst.cli().cwd(inst.root()).arg("status").run().assert_ok().clone();
    assert_eq!(outside["caller"], json!({}));

    let mut app = TestApp::connect(&inst);
    app.subscribe();
    let status = ok(&inst, &["status"]);
    assert_eq!(
        status["app"],
        json!({"focused": false}),
        "attached, before its first app.view"
    );
    assert_eq!(status["core"]["app_attached"], true);
    app.ok(
        "app.view",
        json!({"visible": true, "focused": true, "visible_terminal": t}),
    );
    assert_eq!(
        ok(&inst, &["status"])["app"],
        json!({"visible_terminal": t, "focused": true})
    );
}

#[test]
fn in_terminal_cli_hits_own_daemon() {
    // AC-SHELL-20: `zookeepr status` typed into a terminal of a daemon under a temp `ZOOKEEPR_HOME`.
    let inst = instance();
    let mut app = TestApp::connect(&inst);
    let t = app.shell("");
    let stream = app.attach(&t, 120, 32, true);
    app.until_painted(stream);
    let tenv = app.terminal_env(&t);
    assert_eq!(tenv.get("ZOOKEEPR_TERMINAL_ID"), Some(t.as_str()));
    let run = app.run_in_shell(stream, "zookeepr status");
    assert_eq!(run.exit, 0, "{run:?}");
    let envelope = run.json();
    assert_eq!(envelope["ok"], true, "{envelope}");
    assert_eq!(envelope["result"]["caller"]["terminal"], t.as_str());
    assert_eq!(envelope["result"]["core"]["pid"], inst.daemon().pid);
}

#[test]
fn cli_verbs_app_routing() {
    // AC-PROTO-43.
    let inst = instance();
    let mut app = TestApp::connect(&inst);
    app.subscribe();

    let quiet = ok(&inst, &["terminal", "new", "--", "/bin/cat"]);
    assert_eq!(quiet["focused"], false);
    let t = id_of(&quiet);
    app.until("the new terminal's upsert", |a| {
        events(a, "upsert").iter().any(|e| e["value"]["id"] == t.as_str())
    });
    app.drain_for(QUIET);
    assert_eq!(
        events(&app, "focus_requested"),
        Vec::<Value>::new(),
        "an upsert never implies focus"
    );

    app.ok(
        "app.view",
        json!({"visible": true, "focused": true, "visible_terminal": t}),
    );
    assert_eq!(
        ok(&inst, &["status"])["app"],
        json!({"focused": true, "visible_terminal": t})
    );

    let focused = ok(&inst, &["terminal", "new", "--focus", "--", "/bin/cat"]);
    assert_eq!(focused["focused"], true);
    let f = id_of(&focused);
    app.until("focus_requested", |a| !events(a, "focus_requested").is_empty());
    app.drain_for(QUIET);
    let requests = events(&app, "focus_requested");
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert_eq!(requests[0]["terminal"], f.as_str());

    app.close(PATIENCE);
    let detached = wait_for("the app's EOF", PATIENCE, || {
        let status = ok(&inst, &["status"]);
        (status["core"]["app_attached"] == false).then_some(status)
    });
    assert!(detached.get("app").is_none(), "{detached}");
    assert_eq!(
        ok(&inst, &["terminal", "new", "--focus", "--", "/bin/cat"])["focused"],
        false,
        "no app: dropped"
    );

    let mut later = TestApp::connect(&inst);
    later.subscribe();
    later.drain_for(QUIET);
    assert_eq!(events(&later, "focus_requested"), Vec::<Value>::new(), "never replayed");
}

#[test]
fn notify_tagged_with_caller() {
    // AC-CLI-32.
    let inst = instance();
    let t = id_of(&ok(&inst, &["terminal", "new", "--", "/bin/cat"]));
    let notify = |inst: &Instance| {
        managed(inst, &t)
            .args(["notify", "build done", "--title", "CI"])
            .run()
            .assert_ok()
            .clone()
    };
    assert_eq!(notify(&inst), json!({"shown": false}));

    let mut app = TestApp::connect(&inst);
    app.subscribe();
    assert_eq!(notify(&inst), json!({"shown": true}));
    app.until("the notify event", |a| !events(a, "notify").is_empty());
    app.drain_for(QUIET);
    let mut got = events(&app, "notify");
    assert_eq!(got.len(), 1, "{got:?}");
    got[0].as_object_mut().unwrap().remove("seq");
    assert_eq!(
        got[0],
        json!({"ev": "notify", "terminal": t, "title": "CI", "body": "build done"})
    );
}
