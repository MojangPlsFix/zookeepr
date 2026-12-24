//! E2E-39 · A Linux server over SSH that goes away and comes back: the real app and its `ssh`, the testkit's `sshd` behind a
//! relay that cuts and narrows the way, and the real core on it.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::fake_harness::claude_transcript;
use zookeepr_testkit::relay::Relay;
use zookeepr_testkit::{Instance, Journey, Must as _, Sshd, eventually, skip_without, wait_for, zk_journey};

use crate::app_steps::{connected, copy, shows};
use crate::env_steps::{echo_product, live_shell, screen_has, select_env};
use crate::git_steps::until;
use crate::life_steps::argv;
use crate::mouse_steps::{dialog, press};
use crate::server_steps::{SERVER, agent_tab, furnish, launch, running_from, tabs};

const PATIENCE: Duration = zookeepr_testkit::PATIENCE;

/// An instance whose `config.toml` has the server.
fn with_server(j: &mut Journey) -> Instance {
    let inst = j.instance(|b| b);
    let config = inst.path("config/config.toml");
    std::fs::create_dir_all(config.parent().must("its folder")).must("create the folder of config.toml");
    std::fs::write(&config, "[servers.box]\ndestination = \"box\"\nname = \"Build box\"\n").must("write config.toml");
    inst
}

/// The state of environment `env` on the rail.
fn rail(state: &Value, env: &str) -> Option<String> {
    let buttons = state["rail"].as_array()?;
    let button = buttons.iter().find(|b| b["id"] == env)?;
    button["state"].as_str().map(str::to_lowercase)
}

/// Shows the server once it is connected.
#[track_caller]
fn on_server(app: &mut AppDriver) {
    until(app, "the server on the rail", |state| rail(state, SERVER).map(|_| ()));
    select_env(app, SERVER);
    back(app);
}

/// Waits until the shown server is connected and nothing hangs over its terminal.
#[track_caller]
fn back(app: &mut AppDriver) {
    until(app, "the server connected", |state| {
        (rail(state, SERVER)? == "connected" && state["phase"] == "connected" && banner(state).is_none()).then_some(())
    });
}

fn banner(state: &Value) -> Option<String> {
    let key = state["banners"].as_array()?.first()?;
    key.as_str().map(str::to_owned)
}

/// Waits for the server's banner `key`.
#[track_caller]
fn told(app: &mut AppDriver, key: &str) {
    until(app, key, |state| (banner(state)? == key).then_some(()));
}

/// The project `~/work` of the server, and a shell in it.
fn work(app: &mut AppDriver) -> String {
    app.click_shown("panel.tree.add_project");
    app.wait(json!({"path": "$.palette.path", "eq": "Add project ›"}));
    app.type_text("~/work");
    app.keys("enter");
    app.wait(json!({"path": "$.projects", "len": 1}));
    app.ensure_project();
    live_shell(app)
}

fn lines(file: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

zk_journey! {
    id = "E2E-39", milestone = "M5", platforms = "linux", tier = "full",
    fn e2e_39_a_server_goes_away_and_comes_back_full(j) {
        let mut sshd = match Sshd::start() {
            Ok(sshd) => sshd,
            Err(why) => return skip_without("sshd", &why),
        };
        let (home, fake) = furnish(&sshd);
        let relay = Relay::to(sshd.addr());
        sshd.via(relay.addr());
        let inst = with_server(j);
        let mut app = launch(&inst, &sshd);
        connected(&mut app);
        on_server(&mut app);
        let ran = home.join("ran");
        let shell = work(&mut app);
        app.type_text("echo before >> ~/ran\n");
        echo_product(&mut app, 6, 7);
        let agent = agent_tab(&mut app, &shell);
        let first = wait_for("the agent's start", PATIENCE, || fake.launches().first().cloned());
        let session = argv(&first).get(1).cloned().must("the session");
        // The fake keeps its transcripts beside itself; the core looks where its isolated instance has them.
        let roots = std::fs::read_dir(home.join(".zookeepr-home")).must("the core's root").flatten();
        for root in roots {
            let transcript = claude_transcript(&root.path().join("providers/claude"), &home.join("work"), &session);
            std::fs::create_dir_all(transcript.parent().must("its folder")).must("create the transcripts' folder");
            std::fs::write(transcript, "{}\n").must("write the transcript");
        }
        app.click_shown(&format!("tabs.tab:{shell}"));

        j.step("the tray and the closing dialog count what runs on the server", &["AC-SSH-56"], || {
            let stop = copy("tray_quit_stop_count").replace("{n}", "2");
            until(&mut app, "both terminals in the tray", |state| {
                state["tray_menu"].as_array()?.contains(&json!(stop)).then_some(())
            });
            app.tray("quit_and_stop");
            let state = dialog(&mut app, &copy("confirm_title_quit_stop"));
            let body = state["dialog"]["body"].as_str().must("the question");
            assert!(body.starts_with("1 agent and 1 other terminal"), "{body}");
            press(&mut app, "cancel");
        });
        j.step("the network is cut: the server is told to be away, its tree stays, and the others work", &[
            "AC-SSH-23", "AC-SSH-48", "AC-SSH-50", "AC-SSH-56",
        ], || {
            relay.cut();
            let since = Instant::now();
            told(&mut app, "server_lost");
            assert!(since.elapsed() < Duration::from_secs(25), "{:?}", since.elapsed());
            let state = app.query();
            assert_eq!(rail(&state, SERVER).as_deref(), Some("away"), "{state:#}");
            assert_eq!(state["projects"].as_array().map(Vec::len), Some(1), "{state:#}");
            app.type_text("echo during >> ~/ran\n");
            app.action("tab.new_shell");
            assert_eq!(tabs(&app.query()).len(), 2, "no terminal comes from there");
            assert_eq!(select_env(&mut app, "native")["phase"], "connected");
            app.add_folder_project("here");
            live_shell(&mut app);
            app.tray("quit_and_stop");
            let state = dialog(&mut app, &copy("confirm_title_quit_stop"));
            let body = state["dialog"]["body"].as_str().must("the question");
            assert!(body.starts_with("1 terminal"), "{body}");
            assert!(body.ends_with("Build box is not connected: what runs there goes on."), "{body}");
            press(&mut app, "cancel");
            select_env(&mut app, SERVER);
        });
        j.step("the network is back: the same terminals with their text, and nothing runs that was typed meanwhile", &[
            "AC-SSH-49", "AC-SSH-50", "AC-SSH-51",
        ], || {
            relay.heal();
            back(&mut app);
            let state = until(&mut app, "what the shell printed", |state| screen_has(state, "zk42").then(|| state.clone()));
            assert_eq!(tabs(&state), [shell.clone(), agent.clone()], "{state:#}");
            app.type_text("echo after >> ~/ran\n");
            echo_product(&mut app, 7, 8);
            assert_eq!(lines(&ran), ["before", "after"]);
            assert_eq!(fake.launches().len(), 1, "the agent ran on");
        });
        j.step("a PC that slept finds a dead connection and makes a new one", &["AC-SSH-23", "AC-SSH-51"], || {
            relay.cut_open();
            until(&mut app, "the dead connection noticed", |state| (rail(state, SERVER)? != "connected").then_some(()));
            back(&mut app);
            echo_product(&mut app, 8, 9);
            relay.heal();
            assert_eq!(lines(&ran), ["before", "after"]);
        });
        j.step("a laptop started without its network has the tree and native, and connects when the user is back", &[
            "AC-SSH-49", "AC-SSH-50", "AC-SSH-53",
        ], || {
            app.tray("quit");
            app.wait_exit(PATIENCE).must("the app quits");
            sshd.power_off();
            app = launch(&inst, &sshd);
            told(&mut app, "server_away");
            let state = app.query();
            assert_eq!(state["projects"].as_array().map(Vec::len), Some(1), "{state:#}");
            assert_eq!(select_env(&mut app, "native")["phase"], "connected");
            // So long that the next attempt is not soon.
            app.advance(Duration::from_secs(700));
            select_env(&mut app, SERVER);
            told(&mut app, "server_away");
        });
        j.step("a restarted server: its agent comes back with its conversation once zookeepr is connected", &[
            "AC-SSH-54",
        ], || {
            sshd.power_on();
            app.window_focus(false);
            app.window_focus(true);
            back(&mut app);
            let resumed = wait_for("the agent again", PATIENCE, || fake.launches().get(1).cloned());
            assert_eq!(argv(&resumed)[..2], ["--resume", session.as_str()], "{resumed}");
            let state = until(&mut app, "both tabs", |state| (tabs(state).len() == 2).then(|| state.clone()));
            assert!(!shows(&state, "term.banner:server_away"), "{state:#}");
            eventually("the shell is there again", PATIENCE, || tabs(&app.query()).contains(&shell));
            assert_eq!(lines(&ran), ["before", "after"]);
        });
        j.step("Quit and stop all terminals ends them on the server too", &["AC-SSH-56"], || {
            app.tray("quit_and_stop");
            dialog(&mut app, &copy("confirm_title_quit_stop"));
            // The app may be gone before it could be asked anything more.
            let clicked = app.try_request(json!({"cmd": "click", "ui_id": "dialog.btn:action"}), PATIENCE);
            assert!(clicked.is_ok(), "{clicked:?}");
            app.wait_exit(PATIENCE).must("the app quits");
            eventually("nothing runs on the server", PATIENCE, || running_from(&home.join(".zookeepr-home")).is_empty());
        });
    }
}

/// What the flood prints: 20 MB in lines.
const FLOOD: &str =
    "yes 0123456789012345678901234567890123456789012345678901234567890123456789012345678 | head -c 20000000";

zk_journey! {
    id = "E2E-39", milestone = "M5", platforms = "linux", tier = "full",
    fn e2e_39_a_slow_network_ends_in_the_last_screen_full(j) {
        let mut sshd = match Sshd::start() {
            Ok(sshd) => sshd,
            Err(why) => return skip_without("sshd", &why),
        };
        let (home, _fake) = furnish(&sshd);
        let relay = Relay::to(sshd.addr());
        sshd.via(relay.addr());
        let inst = with_server(j);
        let mut app = launch(&inst, &sshd);
        connected(&mut app);
        on_server(&mut app);
        work(&mut app);
        echo_product(&mut app, 6, 7);
        relay.delay(Duration::from_millis(75));
        relay.rate(Some(10_000_000 / 8));

        j.step("20 MB over 10 Mbit/s: the last screen comes instead of a backlog, and a request meanwhile is answered", &[
            "AC-SSH-52",
        ], || {
            app.type_text(&format!("{FLOOD}; touch ~/flooded; echo zk$((7*8))\n"));
            wait_for("the flood on the screen", PATIENCE, || {
                app.idle();
                screen_has(&app.query(), "01234567890123456789").then_some(())
            });
            let asked = Instant::now();
            app.action("tab.new_shell");
            until(&mut app, "a second shell", |state| {
                let active = state["active_tab"].as_str()?;
                (tabs(state).len() == 2 && !active.starts_with("pending:") && !state["screen"][0].is_null()).then_some(())
            });
            let answered = asked.elapsed();
            let first = tabs(&app.query())[0].clone();
            app.click_shown(&format!("tabs.tab:{first}"));
            eventually("the flood to end on the server", PATIENCE * 3, || home.join("flooded").exists());
            let ended = Instant::now();
            until(&mut app, "the last screen", |state| screen_has(state, "zk56").then_some(()));
            let shown = ended.elapsed();
            eprintln!("answered after {answered:?}, last screen {shown:?} after the end");
            // The whole output would take 16 s.
            assert!(answered < Duration::from_secs(5), "{answered:?}");
            assert!(shown < Duration::from_secs(5), "{shown:?}");
        });
    }
}
