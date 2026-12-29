//! E2E-43 · A distro is added by the user: the real app with two pseudo distros (`wsl:Fake`, `wsl:Other`, each a second
//! instance's daemon) that WSL has and nobody added. No core of theirs starts until one is chosen behind `+`; and after an
//! app that connected every distro, the one in use is still there with its terminal while the other is offered.

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::{AppDriver, offered_env, pseudo_env};
use zookeepr_testkit::{Instance, Must, PATIENCE, zk_journey};

use crate::app_steps::connected;
use crate::env_steps::{FAKE, echo_product, live_shell, main_worktree, open_worktree, select_env, two_envs};
use crate::envs2_steps::{rail, running};
use crate::git_steps::{ok, until};
use crate::mouse_steps::{dialog, press};

const OTHER: &str = "wsl:Other";

fn on_rail(state: &Value) -> Vec<&str> {
    let rail = state["rail"].as_array().must("the rail");
    rail.iter().filter_map(|env| env["id"].as_str()).collect()
}

/// The distros `ui.json` says the user added.
fn added(inst: &Instance) -> Value {
    let text = std::fs::read_to_string(inst.path("state/ui.json")).must("ui.json");
    let ui: Value = serde_json::from_str(&text).must("JSON");
    ui["distros"].clone()
}

/// Waits for `id`'s core and the app's list of `added` distros on disk.
fn joined(app: &mut AppDriver, inst: &Instance, id: &str, names: &[&str]) {
    until(app, "the distro's core", |state| {
        (rail(state, id)["state"] == "Connected").then_some(())
    });
    let want: Vec<Value> = names.iter().map(|name| json!({ "name": name })).collect();
    zookeepr_testkit::eventually("the added distros in ui.json", PATIENCE, || added(inst) == json!(want));
}

zk_journey! {
    id = "E2E-43", milestone = "M5", platforms = "linux,windows", tier = "fast",
    fn e2e_43_the_user_adds_a_distro(j) {
        let t = two_envs(j);
        let other = j.instance(|b| b);
        // `two_envs` gave this one's core a project.
        ok(&t.b, &["core", "stop"]);
        let env = offered_env(&[(FAKE, &t.b), (OTHER, &other)]);
        let mut app = AppDriver::launch_env(&t.a, &[], std::slice::from_ref(&env));
        connected(&mut app);
        j.step("the first start shows this computer alone and starts no core in a distro", &["AC-RAIL-30"], || {
            app.idle();
            let state = app.query();
            assert_eq!(on_rail(&state), ["native"]);
            assert_eq!(app.bridges().len(), 1, "one bridge, to this computer's core");
            for distro in [&t.b, &other] {
                assert!(distro.serve_processes().is_empty(), "a core in {:?}", distro.root());
            }
            assert_eq!(added(&t.a), json!([]));
        });
        j.step("chosen behind `+` it is connected and works; the other one is left alone", &["AC-RAIL-29"], || {
            app.click_shown("rail.add");
            app.type_text("fake");
            app.keys("enter");
            dialog(&mut app, "Set up zookeepr in Fake?");
            assert!(t.b.serve_processes().is_empty(), "nothing before the yes");
            press(&mut app, "action");
            joined(&mut app, &t.a, FAKE, &["Fake"]);
            app.wait(json!({"path": "$.facts.env", "eq": FAKE}));
            open_worktree(&mut app, &main_worktree(&t.b, "lib"));
            live_shell(&mut app);
            assert!(other.serve_processes().is_empty());
        });
        j.step("the next start has it without asking again", &["AC-RAIL-30"], || {
            app.leave();
            app = AppDriver::launch_env(&t.a, &[], std::slice::from_ref(&env));
            joined(&mut app, &t.a, FAKE, &["Fake"]);
            assert_eq!(on_rail(&app.query()), ["native", FAKE]);
            echo_product(&mut app, 6, 7);
        });
    }
}

zk_journey! {
    id = "E2E-43", milestone = "M5", platforms = "linux,windows", tier = "fast",
    fn e2e_43_an_update_keeps_the_distro_in_use(j) {
        let t = two_envs(j);
        let other = j.instance(|b| b);
        let distros = [(FAKE, &*t.b), (OTHER, &*other)];
        let mut app = AppDriver::launch_env(&t.a, &[], &[pseudo_env(&distros)]);
        let tab = j.step("an app from before connects both, and one is used", &[], || {
            for id in [FAKE, OTHER] {
                until(&mut app, id, |state| (rail(state, id)["state"] == "Connected").then_some(()));
            }
            select_env(&mut app, FAKE);
            open_worktree(&mut app, &main_worktree(&t.b, "lib"));
            let tab = live_shell(&mut app);
            // Back here, so that the selection alone does not name the distro.
            select_env(&mut app, "native");
            app.leave();
            let file = t.a.path("state/ui.json");
            let mut ui: Value = serde_json::from_slice(&std::fs::read(&file).must("ui.json")).must("JSON");
            assert!(ui.get("distros").is_none(), "nothing was decided: {ui:#}");
            ui["version"] = json!(3);
            std::fs::write(&file, ui.to_string()).must("ui.json as alpha 7 writes it");
            tab
        });
        j.step("after the update it is there with its terminal, and the unused one is behind `+`", &["AC-RAIL-30"], || {
            app = AppDriver::launch_env(&t.a, &[], &[offered_env(&distros)]);
            joined(&mut app, &t.a, FAKE, &["Fake"]);
            assert_eq!(on_rail(&app.query()), ["native", FAKE]);
            select_env(&mut app, FAKE);
            app.wait(json!({"path": "$.active_tab", "eq": tab}));
            echo_product(&mut app, 7, 8);
            assert!(running(&t.b, &tab), "the same shell");
            app.click_shown("rail.add");
            app.type_text("other");
            app.keys("enter");
            dialog(&mut app, "Set up zookeepr in Other?");
            press(&mut app, "action");
            joined(&mut app, &t.a, OTHER, &["Fake", "Other"]);
        });
    }
}
