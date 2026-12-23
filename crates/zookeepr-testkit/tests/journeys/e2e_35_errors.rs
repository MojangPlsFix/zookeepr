//! E2E-35 · Errors are seen and can be worked through: a core and an app that really meet damaged state files, an app
//! that is killed, and what the user (the count at the gear, the list) and an agent (`zookeepr errors`) find of it.
//! The damaged files hold a project's name, a prompt, a token and an account, which may turn up nowhere but in the
//! files themselves; the §2.14 invariants run after every step.

use std::fs;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::{AppDriver, shown};
use zookeepr_testkit::{Instance, Must, zk_journey};

use crate::app_steps::connected;
use crate::git_steps::{ok, until};

const PLANTED: [&str; 4] = [
    "acme-secret",
    "planted prompt words",
    "tok_9aF3kQ81LmZx77Pw20",
    "mira@example.com",
];

/// Damages `name` and its copy, so that its reader starts over and logs an error.
fn damage(inst: &Instance, name: &str) {
    let text = json!({"version": 1, "window": PLANTED, "projects": PLANTED, "zoom": PLANTED.join(" ")}).to_string();
    fs::create_dir_all(inst.state()).must("the state dir");
    for name in [name.to_owned(), format!("{name}.bak")] {
        fs::write(inst.state().join(name), &text).must("a damaged file");
    }
}

fn listed(inst: &Instance) -> Vec<Value> {
    let errors = ok(inst, &["errors", "--json"]);
    errors["errors"].as_array().must("a list").clone()
}

/// The error of `program` whose message starts with `start`.
fn find(errors: &[Value], program: &str, start: &str) -> Value {
    errors
        .iter()
        .find(|e| e["program"] == program && e["message"].as_str().is_some_and(|m| m.starts_with(start)))
        .must(format!("{program}: {start}: {errors:#?}"))
        .clone()
}

#[track_caller]
fn assert_clean(what: &str, text: &str) {
    for word in PLANTED {
        assert!(!text.contains(word), "{what} holds {word}: {text}");
    }
}

fn rows(state: &Value) -> Vec<Value> {
    state["errors"]["rows"].as_array().cloned().unwrap_or_default()
}

/// The app is up, and has read the core's errors and its own.
fn launched(app: &mut AppDriver, unseen: u64) -> Value {
    connected(app);
    until(app, &format!("{unseen} new errors"), |state| {
        (state["errors"]["unseen"] == unseen).then(|| state.clone())
    })
}

zk_journey! {
    id = "E2E-35", milestone = "M5", platforms = "linux,windows", tier = "fast",
    fn e2e_35_errors_seen_and_cleared(j) {
        let inst = j.instance(|b| b.home_name("acme-secret work"));
        const CORE: &str = "state file unusable; starting empty: <state>/workspace.json";
        const APP: &str = "the window state was not loaded whole: <state>/ui.json";
        damage(&inst, "workspace.json");
        damage(&inst, "ui.json");
        let mut app = AppDriver::launch(&inst);

        j.step("an error of the core and one of the app are in their logs and counted at the gear", &[
            "AC-ERR-01", "AC-ERR-05",
        ], || {
            // Each file and its copy: two errors of each program.
            let state = launched(&mut app, 4);
            assert!(shown(&state, "rail.errors.count"), "{:#}", state["ids"]);
            let app_log = fs::read_to_string(inst.state().join("app.log")).must("app.log");
            assert!(app_log.contains("the window state was not loaded whole"), "{app_log}");
            assert!(inst.core_log().contains("state file unusable; starting empty"));
            app.check_invariants();
        });
        j.step("the count opens the list; what it shows is seen, and a report names nothing of the user's", &[
            "AC-ERR-04", "AC-ERR-05", "AC-ERR-06",
        ], || {
            app.click("rail.errors");
            let state = until(&mut app, "the list", |state| (rows(state).len() == 4).then(|| state.clone()));
            assert_eq!(state["errors"]["unseen"], 0, "seen");
            assert!(!shown(&state, "rail.errors") && shown(&state, "errors.page"));
            for row in rows(&state) {
                let report = row["report"].as_str().must("an address");
                assert!(report.starts_with("https://github.com/MojangPlsFix/zookeepr/issues/new?"), "{report}");
                assert!(report.len() <= 2000, "{}", report.len());
                assert_clean("a row", &row.to_string());
            }
            app.keys("escape");
            until(&mut app, "the list closed", |state| state["errors"]["rows"].is_null().then_some(()));
            app.check_invariants();
        });
        j.step("the same errors again are counted, not repeated; a killed app is told at its next start", &[
            "AC-ERR-02", "AC-ERR-05",
        ], || {
            // The app first: it would start the stopped core again before the files are damaged.
            app.kill();
            ok(&inst, &["core", "stop"]);
            damage(&inst, "workspace.json");
            damage(&inst, "ui.json");
            app.relaunch();
            launched(&mut app, 5);
            let errors = listed(&inst);
            assert_eq!(errors.len(), 5, "{errors:#?}");
            assert_eq!(find(&errors, "core", CORE)["count"], 2);
            assert_eq!(find(&errors, "app", APP)["count"], 2);
            let crash = find(&errors, "app", "zookeepr-app did not close normally");
            assert_eq!((&crash["crash"], &crash["count"]), (&json!(true), &json!(1)));
            app.check_invariants();
        });
        j.step("`zookeepr errors` gives an agent each error with its log, and nothing of the user's", &[
            "AC-ERR-03", "AC-ERR-04",
        ], || {
            let errors = listed(&inst);
            for (program, start) in [("core", CORE), ("app", APP)] {
                let log = find(&errors, program, start)["log"].as_array().must("lines").clone();
                assert!(log.iter().any(|l| l.as_str().is_some_and(|l| l.contains(" ERROR "))), "{log:#?}");
            }
            let text = inst.cli().arg("errors").run();
            assert!(text.stdout.starts_with("5 errors, the latest first."), "{text:?}");
            assert_clean("the text", &text.stdout);
            assert_clean("the JSON", &json!(errors).to_string());
            for name in ["errors.json", "app-errors.json"] {
                assert_clean(name, &fs::read_to_string(inst.state().join(name)).must(name));
            }
        });
        j.step("`zookeepr errors --clear` empties the list and the open window's", &["AC-ERR-03", "AC-ERR-05"], || {
            // Also from the settings page, when nothing is new.
            app.click("rail.config");
            app.click("settings.category:Log");
            app.click("settings.control:errors.open");
            until(&mut app, "the list", |state| (rows(state).len() == 5).then_some(()));
            assert_eq!(ok(&inst, &["errors", "--clear", "--json"]), json!({"cleared": 5}));
            until(&mut app, "an empty list", |state| (state["errors"]["rows"] == json!([])).then_some(()));
            assert_eq!(listed(&inst), Vec::<Value>::new());
            app.keys("escape");
            app.check_invariants();
        });
    }
}
