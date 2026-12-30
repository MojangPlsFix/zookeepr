//! `agent.mark_unread` and `agent spawn --quiet` against a real daemon with a fake harness (D30, D39): the mark
//! holds until the tab is left and entered, across a core restart; a quiet agent's finished turn raises nothing,
//! across a restart and a resume; an unseen result outlives both and is told once. The decisions are unit-tested in `status`. Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::fake::Ctl;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

/// Long enough for an event to arrive if one were sent.
const QUIET: Duration = Duration::from_millis(100);
/// A tab the app shows that is not the agent's.
const OTHER: &str = "t_ffffffff";

fn instance() -> Instance {
    let inst = Instance::builder().fake_harnesses(&["claude"]).virtual_clock().build();
    inst.fake().plan("[default]\nscript = \"ctl.zkfake\"\n");
    inst.fake().script("ctl.zkfake", "wait ctl\n");
    inst.start_daemon_direct();
    inst
}

/// The control channel of the latest fake `claude` of terminal `t`, its `launch`-th.
fn ctl(inst: &Instance, t: &str, launch: usize) -> Ctl {
    let pid = wait_for("the fake launch", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t)
            .nth(launch)
            .and_then(|l| l["pid"].as_u64())
    });
    inst.fake().ctl(pid)
}

fn agent(inst: &Instance, extra: &[&str]) -> (String, Ctl) {
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let mut args = vec!["agent", "spawn", "claude", "--cwd", dir.to_str().unwrap()];
    args.extend_from_slice(extra);
    let spawned = inst.cli().args(args).run().assert_ok().clone();
    let t = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    let ctl = ctl(inst, &t, 0);
    (t, ctl)
}

fn app(inst: &Instance) -> TestApp {
    let mut app = TestApp::connect(inst);
    app.subscribe();
    app
}

fn view(app: &mut TestApp, visible: bool, focused: bool, t: &str) {
    app.ok(
        "app.view",
        json!({"visible": visible, "focused": focused, "visible_terminal": t}),
    );
}

fn show(app: &mut TestApp, t: &str) {
    view(app, true, true, t);
}

/// The one agent's `agent list` row.
fn row(inst: &Instance) -> Value {
    inst.cli().args(["agent", "list"]).run().assert_ok()[0].clone()
}

fn report(inst: &Instance, ctl: &Ctl, state: &str) {
    ctl.send(&format!("emit 7501 state={state}"));
    wait_for("the report", PATIENCE, || (row(inst)["word"] == state).then_some(()));
}

fn turn(inst: &Instance, ctl: &Ctl, result: &str) {
    report(inst, ctl, "working");
    report(inst, ctl, result);
}

fn mark(app: &mut TestApp, t: &str) -> Reply {
    app.call("agent.mark_unread", json!({"id": t}))
}

fn refused(app: &mut TestApp, t: &str) -> String {
    match mark(app, t) {
        Reply::Err(err) => serde_json::to_value(err).unwrap()["code"].as_str().unwrap().to_owned(),
        other => panic!("accepted: {other:?}"),
    }
}

fn marked(app: &mut TestApp, t: &str) {
    assert!(matches!(mark(app, t), Reply::Ok(_)));
}

fn seen(inst: &Instance) -> bool {
    row(inst)["seen"].as_bool().unwrap()
}

/// The reasons of the `attention` events so far, after a quiet spell.
fn attention(app: &mut TestApp) -> Vec<String> {
    app.drain_for(QUIET);
    app.events
        .iter()
        .map(|e| serde_json::to_value(e).unwrap())
        .filter(|e| e["ev"] == "attention")
        .map(|e| e["reason"].as_str().unwrap().to_owned())
        .collect()
}

fn restart(inst: &Instance) {
    inst.cli().args(["core", "restart"]).run().assert_ok();
}

#[test]
fn a_mark_holds_until_the_tab_is_left_and_entered() {
    // AC-AGENT-50.
    let inst = instance();
    let mut ui = app(&inst);
    assert!(
        ui.welcome["features"]
            .as_array()
            .unwrap()
            .contains(&json!("agent.mark_unread")),
        "the app offers it only then"
    );
    let (t, ctl) = agent(&inst, &[]);
    show(&mut ui, &t);
    assert_eq!(refused(&mut ui, &t), "conflict", "no turn yet");
    assert_eq!(refused(&mut ui, OTHER), "terminal_not_found");
    report(&inst, &ctl, "working");
    assert_eq!(refused(&mut ui, &t), "conflict", "working");
    report(&inst, &ctl, "blocked");
    assert_eq!(refused(&mut ui, &t), "conflict", "blocked");
    report(&inst, &ctl, "done");
    assert!(seen(&inst));

    // On the visible tab: it stays unread while the tab is looked at, and through a core restart.
    let before = attention(&mut ui);
    marked(&mut ui, &t);
    assert_eq!(attention(&mut ui), before, "marking raises nothing");
    view(&mut ui, true, false, &t);
    show(&mut ui, &t);
    assert_eq!((row(&inst)["state"].clone(), seen(&inst)), (json!("done"), false));
    drop(ui);
    restart(&inst);
    let mut ui = app(&inst);
    show(&mut ui, &t);
    assert!(!seen(&inst), "the hold survives the restart");
    show(&mut ui, OTHER);
    assert!(!seen(&inst));
    show(&mut ui, &t);
    assert!(seen(&inst), "left and entered");

    // From another tab (and an error): entering it is enough.
    show(&mut ui, OTHER);
    turn(&inst, &ctl, "error");
    assert!(!seen(&inst));
    show(&mut ui, &t);
    assert!(seen(&inst));
    show(&mut ui, OTHER);
    marked(&mut ui, &t);
    assert_eq!((row(&inst)["state"].clone(), seen(&inst)), (json!("blocked"), false));
    show(&mut ui, &t);
    assert!(seen(&inst));

    // A new turn ends the mark.
    marked(&mut ui, &t);
    report(&inst, &ctl, "working");
    assert!(seen(&inst));
    report(&inst, &ctl, "done");
    assert!(seen(&inst), "watched as any new result");

    // An explicit `seen` takes a held mark back.
    marked(&mut ui, &t);
    ui.ok("terminal.update", json!({"id": t, "seen": true}));
    assert!(seen(&inst));
}

#[test]
fn a_quiet_agent_stays_quiet_about_done_across_restart_and_resume() {
    // The terminals as the app lists them.
    let told = |inst: &Instance| TestApp::connect(inst).ok("terminal.list", json!({}))[0]["quiet"].clone();
    // AC-NOTIF-21, AC-CLI-45.
    let inst = instance();
    let clock = inst.clock();
    let mut ui = app(&inst);
    let (t, ctl) = agent(&inst, &["--quiet"]);
    show(&mut ui, OTHER);
    assert_eq!(row(&inst)["quiet"], true);
    assert_eq!(told(&inst), true, "the app too");
    turn(&inst, &ctl, "done");
    assert_eq!((attention(&mut ui), seen(&inst)), (Vec::<String>::new(), false));
    report(&inst, &ctl, "blocked");
    assert_eq!(attention(&mut ui), ["blocked"]);
    clock.advance(Duration::from_secs(6));
    report(&inst, &ctl, "error");
    assert_eq!(attention(&mut ui), ["blocked", "error"]);

    drop(ui);
    restart(&inst);
    let mut ui = app(&inst);
    show(&mut ui, OTHER);
    assert_eq!(row(&inst)["quiet"], true);
    assert_eq!(told(&inst), true, "the app too");
    clock.advance(Duration::from_secs(6));
    turn(&inst, &ctl, "done");
    assert_eq!(attention(&mut ui), Vec::<String>::new());

    ui.ok("terminal.kill", json!({"id": t}));
    wait_for("the stop", PATIENCE, || (row(&inst)["running"] == false).then_some(()));
    ui.ok("terminal.resume", json!({"id": t}));
    let resumed = self::ctl(&inst, &t, 1);
    assert_eq!(row(&inst)["quiet"], true);
    assert_eq!(told(&inst), true, "the app too");
    clock.advance(Duration::from_secs(6));
    turn(&inst, &resumed, "done");
    assert_eq!(attention(&mut ui), Vec::<String>::new());
}

#[test]
fn an_unseen_result_outlives_a_restart_and_a_loss_and_is_told_once() {
    // AC-AGENT-55.
    for (result, state) in [("done", "done"), ("error", "blocked")] {
        let inst = instance();
        let mut ui = app(&inst);
        let (t, ctl) = agent(&inst, &[]);
        show(&mut ui, OTHER);
        turn(&inst, &ctl, result);
        assert_eq!(attention(&mut ui), [result]);
        drop(ui);

        // The core alone: the agent runs on.
        restart(&inst);
        assert_eq!((row(&inst)["state"].clone(), seen(&inst)), (json!(state), false));

        // The PC: the agent comes back in its tab and says that it is idle.
        let mut daemon = inst.daemon();
        daemon.kill9_with_holders();
        daemon.wait_exit(PATIENCE);
        inst.start_daemon_direct();
        let mut ui = app(&inst);
        show(&mut ui, OTHER);
        let resumed = self::ctl(&inst, &t, 1);
        report(&inst, &resumed, "idle");
        let now = row(&inst);
        assert_eq!((&now["state"], &now["seen"]), (&json!(state), &json!(false)), "{now}");
        assert_eq!(attention(&mut ui), Vec::<String>::new(), "told before");
        show(&mut ui, &t);
        assert_eq!((row(&inst)["state"].clone(), seen(&inst)), (json!("idle"), true));
    }
}

/// AC-SSH-90: a result the user reads on one computer is seen on both. A mark holds against the other's window, which goes
/// its own ways, and ends when the user goes to the tab there.
#[test]
fn what_was_read_on_one_computer_is_seen_on_both() {
    let inst = instance();
    let (t, ctl) = agent(&inst, &[]);
    let (mut desk, mut laptop) = (app(&inst), app(&inst));
    show(&mut desk, OTHER);
    show(&mut laptop, OTHER);
    turn(&inst, &ctl, "done");
    assert!(!seen(&inst));
    show(&mut laptop, &t);
    assert!(seen(&inst));
    let told = |e: &zookeepr_proto::msg::Event| {
        let e = serde_json::to_value(e).unwrap();
        e["ev"] == "status" && e["status"]["completion"] == "done" && e["status"]["seen"] == true
    };
    desk.until("the desk is told", |app| app.events.iter().any(told));

    marked(&mut laptop, &t);
    view(&mut desk, true, false, OTHER);
    show(&mut desk, OTHER);
    show(&mut laptop, &t);
    assert!(!seen(&inst), "the desk's window says nothing about the laptop's tab");
    show(&mut desk, &t);
    assert!(seen(&inst), "the user goes to it on the desk");

    // A client without a window says it itself.
    show(&mut desk, OTHER);
    show(&mut laptop, OTHER);
    marked(&mut laptop, &t);
    assert!(!seen(&inst));
    let mut bare = app(&inst);
    bare.ok("terminal.update", json!({"id": t, "seen": true}));
    assert!(seen(&inst));
}

/// AC-SSH-81: two computers on one core. The one that sleeps, its app connected and its last view focused on the agent's
/// tab, keeps nobody from being told: not once the other took the tab, and not when it left the agent's output
/// unanswered. Awake again, it looks at its tab.
#[test]
fn a_sleeping_computer_does_not_see_the_result() {
    let inst = instance();
    let clock = inst.clock();
    let (t, ctl) = agent(&inst, &[]);
    let mut laptop = app(&inst);
    laptop.attach(&t, 80, 24, true);
    show(&mut laptop, &t);
    turn(&inst, &ctl, "done");
    assert!(seen(&inst), "both are awake");

    let mut desk = app(&inst);
    show(&mut desk, OTHER);
    report(&inst, &ctl, "working");
    clock.advance(Duration::from_secs(11));
    report(&inst, &ctl, "done");
    assert!(!seen(&inst), "the laptop sleeps");
    assert_eq!(attention(&mut desk), ["done"]);
    assert_eq!(attention(&mut laptop), ["done"], "it wakes and takes what waited");
    wait_for("its window is looked at again", PATIENCE, || seen(&inst).then_some(()));

    // The desk opens the tab, goes elsewhere, and the laptop never says that it lost it.
    desk.attach(&t, 80, 24, true);
    show(&mut desk, &t);
    show(&mut desk, OTHER);
    clock.advance(Duration::from_secs(6));
    turn(&inst, &ctl, "done");
    assert!(!seen(&inst));
    assert_eq!(attention(&mut desk), ["done", "done"]);
}
