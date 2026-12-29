//! E2E-40 · One server in the list twice: the second entry says which one it is and opens nothing, its removal ends nothing,
//! and with the first one's removal nothing puts zookeepr back.

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::{Must as _, Sshd, skip_without, zk_journey};

use crate::app_steps::{connected, copy, shows};
use crate::env_steps::{echo_product, live_shell};
use crate::git_steps::until;
use crate::mouse_steps::{dialog, press};
use crate::server_steps::{SERVER, also_called, furnish, launch, running_from, tabs};

const AGAIN: &str = "ssh:again";

/// The environment `env`'s phase, as the app's facts have it.
fn phase(state: &Value, env: &str) -> Option<String> {
    let envs = state["facts"]["envs"].as_array()?;
    let env = envs.iter().find(|e| e["id"] == env)?;
    env["phase"].as_str().map(str::to_owned)
}

/// The dialog that asks whether to remove the shown server: its sentence and whether it has the tick.
fn question(app: &mut AppDriver) -> (String, bool) {
    app.action("server.remove");
    let state = dialog(app, &copy("confirm_title_remove_server"));
    let body = state["dialog"]["body"].as_str().must("the sentence").to_owned();
    (body, !state["dialog"]["option"].is_null())
}

zk_journey! {
    id = "E2E-40", milestone = "M5", platforms = "linux", tier = "fast",
    fn e2e_40_two_entries_for_one_server(j) {
        let sshd = match Sshd::start() {
            Ok(sshd) => sshd,
            Err(why) => return skip_without("sshd", &why),
        };
        let home = furnish(&sshd).0;
        also_called(&sshd, "again");
        let inst = j.instance(|b| b);
        let mut app = launch(&inst, &sshd);
        connected(&mut app);
        let add = |app: &mut AppDriver, address: &str| {
            app.click_shown("rail.add");
            app.type_text(address);
            app.keys("enter");
        };
        let file = inst.path("config/config.toml");

        let shell = j.step("the server, a project and a shell", &["AC-SSH-40"], || {
            add(&mut app, "box");
            dialog(&mut app, "Set up zookeepr on box?");
            press(&mut app, "action");
            until(&mut app, "the server", |s| {
                (s["facts"]["env"] == SERVER && s["phase"] == "connected" && !shows(s, "server")).then_some(())
            });
            app.click_shown("panel.tree.add_project");
            app.type_text("~/work");
            app.keys("enter");
            app.wait(json!({"path": "$.selected_worktree", "exists": true}));
            let shell = live_shell(&mut app);
            echo_product(&mut app, 6, 7);
            shell
        });
        j.step("added again by another name, nothing is asked and the dialog says which one it is", &["AC-SSH-73", "AC-SSH-104"], || {
            add(&mut app, "again");
            until(&mut app, "the reason", |s| {
                assert!(s["dialog"].is_null(), "zookeepr is there already: {s:#}");
                shows(s, "server.error").then_some(())
            });
            app.keys("escape");
            let config = std::fs::read_to_string(&file).must("config.toml");
            assert!(!config.contains("[servers.again]"), "{config}");
        });
        j.step("in the file it is an entry that opens nothing and leads to the first", &["AC-SSH-73"], || {
            let config = std::fs::read_to_string(&file).must("config.toml");
            std::fs::write(&file, format!("{config}[servers.again]\ndestination = \"again\"\n")).must("edit it");
            app.click_shown(&format!("rail.env:{AGAIN}"));
            let state = until(&mut app, "the banner", |s| {
                (s["facts"]["env"] == AGAIN && s["banners"] == json!(["server_same"])).then(|| s.clone())
            });
            assert!(tabs(&state).is_empty() && state["projects"] == json!([]), "{state:#}");
            let (body, tick) = question(&mut app);
            assert_eq!((body.as_str(), tick), ("again is the same server as box. What runs there goes on.", false));
            press(&mut app, "cancel");
            app.click_shown(&format!("rail.env:{SERVER}"));
            until(&mut app, "the shell of the first", |s| (tabs(s) == [shell.clone()]).then_some(()));
            echo_product(&mut app, 7, 8);
        });
        j.step("the first one's connection gone for good, the second has the server", &["AC-SSH-73"], || {
            app.action("server.disconnect");
            until(&mut app, "the second", |s| (phase(s, AGAIN).as_deref() == Some("connected")).then_some(()));
            app.click_shown(&format!("rail.env:{AGAIN}"));
            until(&mut app, "its shell", |s| (tabs(s) == [shell.clone()]).then_some(()));
            app.click_shown(&format!("rail.env:{SERVER}"));
            app.action("server.connect");
            until(&mut app, "the first is the second one", |s| {
                (s["facts"]["env"] == SERVER && s["banners"] == json!(["server_same"])).then_some(())
            });
        });
        j.step("removed with the tick, zookeepr stays away", &["AC-SSH-43", "AC-SSH-73"], || {
            app.click_shown(&format!("rail.env:{AGAIN}"));
            let (body, tick) = question(&mut app);
            assert!(tick && body.starts_with("1 terminal is still running on again and will go on."), "{body}");
            app.click_shown("dialog.option");
            let state = app.query();
            let body = state["dialog"]["body"].as_str().must("the sentence");
            assert!(body.starts_with("1 terminal is still running on again and will end."), "{body}");
            press(&mut app, "action");
            until(&mut app, "the entry gone", |s| (phase(s, AGAIN).is_none() || !shows(s, &format!("rail.env:{AGAIN}"))).then_some(()));
            let root = home.join(".zookeepr-home");
            zookeepr_testkit::eventually("nothing runs there", zookeepr_testkit::PATIENCE, || {
                running_from(&root).is_empty()
            });
            // The other entry's next attempt would come at once.
            for _ in 0..20 {
                app.idle();
            }
            let left: Vec<_> = std::fs::read_dir(&root).must("the test's root").flatten().collect();
            assert!(left.is_empty() && running_from(&root).is_empty(), "{left:?}");
        });
    }
}

zk_journey! {
    id = "E2E-40", milestone = "M5", platforms = "linux", tier = "fast",
    fn e2e_40_the_linux_packages_own_program_goes_to_the_server(j) {
        let sshd = match Sshd::start() {
            Ok(sshd) => sshd,
            Err(why) => return skip_without("sshd", &why),
        };
        let inst = j.instance(|b| b);
        // `bin/` of the Linux package: the app and `zookeepr`, no `linux/`. The one of a test run is a development build.
        let path = format!("{}:/usr/bin:/bin", sshd.client_dir().display());
        let env = [("PATH".to_owned(), path)];
        let mut app = AppDriver::launch_env(&inst, &[], &env);
        connected(&mut app);
        let root = sshd.home().join(".zookeepr-home");
        j.step("a development build says so and puts nothing on the server", &["AC-SSH-72"], || {
            app.click_shown("rail.add");
            app.type_text("box");
            app.keys("enter");
            let state = until(&mut app, "the reason", |s| shows(s, "server.error").then(|| s.clone()));
            assert_ne!(state["phase"], "connected", "{state:#}");
            assert!(!root.exists(), "something was put on the server");
        });
        let program = zookeepr_testkit::bin_dir().join("linux/zookeepr");
        if !program.is_file() {
            return skip_without("static-core", "no static zookeepr: just e2e-build-wsl");
        }
        j.step("the package's static one is installed there and connects", &["AC-SSH-72"], || {
            let own = inst.path("install/zookeepr");
            std::fs::remove_file(&own).must("the development build goes");
            std::fs::copy(&program, &own).must("the package's program");
            app.keys("enter");
            dialog(&mut app, "Set up zookeepr on box?");
            press(&mut app, "action");
            until(&mut app, "the server's core", |s| {
                (s["facts"]["env"] == SERVER && s["phase"] == "connected" && !shows(s, "server")).then_some(())
            });
            assert!(!running_from(&root).is_empty(), "the core runs there");
        });
    }
}
