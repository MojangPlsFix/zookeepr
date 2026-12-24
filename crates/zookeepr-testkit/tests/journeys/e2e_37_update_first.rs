//! E2E-37 · Agents updated before their sessions come back (Alpha 4): the real app over a core whose `claude` has a newer
//! version, with a stand-in for its publisher and a fake updater.
//!
//! `e2e_37_update_before_the_restore`: after a loss the shell is back at once, the agents wait for the user's answer in the
//! app's dialog and for the updater, then resume in their tabs; the next loss asks nothing.
//!
//! `e2e_37_update_with_sessions_open`: on the Agents page the update waits for an agent that works, is called off, and
//! once both are idle ends them, updates and brings them back in the same tabs.

use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::usage::http_script;
use zookeepr_testkit::{Instance, Journey, PATIENCE, wait_for, zk_journey};

use crate::app_steps::{connected, copy, shows, wait_no_connection_banner};
use crate::env_steps::{echo_product, live_shell};
use crate::git_steps::{ok, s, until};
use crate::life_steps::{argv, ctl, kill9, launch, launches, reconnected, running, spawn_claude};

const PUBLISHED: &str = "https://downloads.claude.ai/claude-code-releases/latest";
const UPDATE: &str = "skills.row.update:native:claude";

/// Fake `claude`s of 2.1.356 that report idle, and 2.1.360 at their publisher; the updater waits for the journey.
fn outdated(j: &mut Journey) -> Instance {
    let inst = j.instance(|b| b.virtual_clock().fake_harnesses(&["claude"]));
    inst.fake().plan(
        "[[launch]]\nharness = \"claude\"\nargv = [\"update\"]\nscript = \"up.zkfake\"\n\
         [default]\nscript = \"agent.zkfake\"\n[claude]\nversion = \"2.1.356\"\n",
    );
    inst.fake().script("up.zkfake", "wait ctl\nversion 2.1.360\n");
    inst.fake()
        .script("agent.zkfake", "emit 7501 state=idle app=claude-code\nwait ctl\n");
    http_script(&inst, &json!({ "published": { PUBLISHED: [{"body": "2.1.360\n"}] } }));
    inst
}

/// A shell and two agents in the app, whose versions the core has read; the agents' terminals and sessions.
fn opened(app: &mut AppDriver, inst: &Instance) -> (String, Vec<(String, String)>) {
    connected(app);
    let dir = app.add_folder_project("app");
    let shell = live_shell(app);
    let agents: Vec<(String, String)> = (0..2).map(|_| spawn_claude(inst, s(&dir))).collect();
    until(app, "the agents' tabs in the strip", |state| {
        let strip = state["facts"]["strip"].as_array()?;
        agents.iter().all(|(t, _)| strip.contains(&json!(t))).then_some(())
    });
    for (t, _) in &agents {
        says(inst, t, "idle");
    }
    let row = version(inst);
    assert_eq!(
        (&row["installed"], &row["latest"]),
        (&json!("2.1.356"), &json!("2.1.360")),
        "{row}"
    );
    (shell, agents)
}

/// Waits until the core knows that the agent in `t` is `state`.
#[track_caller]
fn says(inst: &Instance, t: &str, state: &str) {
    wait_for(&format!("{t} {state}"), PATIENCE, || {
        let list = ok(inst, &["agent", "list"]);
        let mut rows = list.as_array()?.iter();
        rows.any(|row| row["terminal"] == t && row["state"] == state)
            .then_some(())
    });
}

fn version(inst: &Instance) -> Value {
    ok(inst, &["agent", "update"])["harnesses"][0].clone()
}

fn updaters(inst: &Instance) -> Vec<Value> {
    let launches = inst.fake().launches().into_iter();
    launches.filter(|launch| launch["argv"] == json!(["update"])).collect()
}

/// The updater `n`, once it runs, while each of `agents` has been started `before` times.
#[track_caller]
fn updating(inst: &Instance, n: usize, agents: &[(String, String)], before: usize) -> Value {
    let updater = wait_for("the updater", PATIENCE, || updaters(inst).get(n).cloned());
    for (t, _) in agents {
        assert_eq!(launches(inst, t).len(), before, "{t} was started beside the updater");
    }
    updater
}

/// The word beside the version of the Agents page's row.
fn label(state: &Value) -> Option<&str> {
    state["skills"][0]["rows"][0]["update"].as_str()
}

/// Each of `agents` runs again in its tab: start `n` is a resume of its own session, and there is no other.
#[track_caller]
fn back(app: &mut AppDriver, inst: &Instance, agents: &[(String, String)], n: usize) {
    // Two agents never start in the same moment: the core's clock goes on between them.
    wait_for("both agents' starts", PATIENCE, || {
        inst.clock().advance(Duration::from_millis(100));
        agents.iter().all(|(t, _)| launches(inst, t).len() > n).then_some(())
    });
    for (t, session) in agents {
        let resumed = launch(inst, t, n);
        assert_eq!(argv(&resumed), ["--resume", session.as_str()], "{resumed}");
        running(inst, t);
        app.click_shown(&format!("tabs.tab:{t}"));
        app.wait(json!({"path": "$.active_tab", "eq": t}));
        assert_eq!(launches(inst, t).len(), n + 1, "{t} was resumed twice");
    }
    app.check_invariants();
}

zk_journey! {
    id = "E2E-37", milestone = "M5", platforms = "linux,windows", tier = "fast",
    fn e2e_37_update_before_the_restore(j) {
        let inst = outdated(j);
        let mut app = AppDriver::launch(&inst);
        let (shell, agents) = opened(&mut app, &inst);

        j.step("after a loss the shell is back, and one question names the agents that wait", &[
            "AC-RESUME-37", "AC-MODAL-39",
        ], || {
            let old = kill9(&inst);
            reconnected(&mut app, &inst, &old);
            let state = app.wait(json!({"path": "$.dialog.title", "eq": copy("update_first_title")}));
            let body = state["dialog"]["body"].as_str().expect("a body");
            assert!(body.starts_with(&copy("update_first_body")), "{body}");
            assert!(body.ends_with("Claude Code: 2.1.356 → 2.1.360, 2 sessions"), "{body}");
            running(&inst, &shell);
            for (t, _) in &agents {
                assert_eq!(launches(&inst, t).len(), 1, "{t} came back unasked");
            }
        });
        j.step("the harness is updated first, then both sessions resume in their tabs", &[
            "AC-RESUME-37", "AC-MODAL-39",
        ], || {
            app.click("dialog.btn:action");
            until(&mut app, "the dialog's end", |state| state["dialog"].is_null().then_some(()));
            let updater = updating(&inst, 0, &agents, 1);
            inst.fake().ctl(updater["pid"].as_u64().expect("pid")).next();
            back(&mut app, &inst, &agents, 1);
            assert_eq!(version(&inst)["installed"], "2.1.360");
            wait_no_connection_banner(&mut app);
            app.click_shown(&format!("tabs.tab:{shell}"));
            app.wait(json!({"path": "$.active_tab", "eq": shell}));
            echo_product(&mut app, 6, 7);
        });
        j.step("the next loss asks nothing: they are current", &["AC-RESUME-37"], || {
            let old = kill9(&inst);
            reconnected(&mut app, &inst, &old);
            back(&mut app, &inst, &agents, 2);
            let state = app.query();
            assert_eq!((&state["dialog"], &state["notice"]), (&Value::Null, &Value::Null), "{state:#}");
            assert_eq!(updaters(&inst).len(), 1);
        });
        drop(app);
        inst.assert_sentinels_untouched();
    }
}

zk_journey! {
    id = "E2E-37", milestone = "M5", platforms = "linux,windows", tier = "fast",
    fn e2e_37_update_with_sessions_open(j) {
        let inst = outdated(j);
        let mut app = AppDriver::launch(&inst);
        let (shell, agents) = opened(&mut app, &inst);
        let busy = &agents[1].0;

        j.step("the update waits for the agent that works, ends none meanwhile, and is called off", &[
            "AC-AGENT-54", "AC-PANEL-57",
        ], || {
            ctl(&inst, busy, "emit 7501 state=working app=claude-code");
            says(&inst, busy, "working");
            app.action("skills.open");
            app.click_shown(UPDATE);
            until(&mut app, "the word that calls it off", |state| (label(state) == Some("Cancel")).then_some(()));
            assert!(updaters(&inst).is_empty());
            for (t, _) in &agents {
                running(&inst, t);
                assert_eq!(launches(&inst, t).len(), 1);
            }
            app.click_shown(UPDATE);
            until(&mut app, "the offer again", |state| (label(state) == Some("Update and resume")).then_some(()));
        });
        j.step("once both are idle they end, the harness is updated, and both are back in the same tabs", &[
            "AC-AGENT-54", "AC-PANEL-57",
        ], || {
            ctl(&inst, busy, "emit 7501 state=idle app=claude-code");
            says(&inst, busy, "idle");
            // Nobody is ended who was done a moment ago.
            inst.clock().advance(Duration::from_secs(5));
            app.click_shown(UPDATE);
            let updater = updating(&inst, 0, &agents, 1);
            let state = until(&mut app, "the row's progress", |state| {
                (label(state) == Some("Updating…")).then(|| state.clone())
            });
            assert!(shows(&state, UPDATE));
            inst.fake().ctl(updater["pid"].as_u64().expect("pid")).next();
            until(&mut app, "the row without an offer", |state| label(state).is_none().then_some(()));
            app.keys("escape");
            until(&mut app, "the page's end", |state| state["skills"].is_null().then_some(()));
            back(&mut app, &inst, &agents, 1);
            assert_eq!(version(&inst)["installed"], "2.1.360");
            app.click_shown(&format!("tabs.tab:{shell}"));
            app.wait(json!({"path": "$.active_tab", "eq": shell}));
            echo_product(&mut app, 6, 7);
        });
        drop(app);
        inst.assert_sentinels_untouched();
    }
}
