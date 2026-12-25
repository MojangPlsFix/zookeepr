//! Two apps on one core, as two computers on one server have them (docs/acceptance/servers.md, I), through two whole roots
//! and one real core.

use gpui::Focusable as _;
use zookeepr_app::conn::Item;
use zookeepr_app::vm::close::QuitProgress;
use zookeepr_app::vm::conn_state::Phase;
use zookeepr_app::vm::server::End;

use crate::conn::{App, Home};
use crate::harness::config::MemConfig;
use crate::root_wiring::through_root::config;

/// An app connected to `home`'s core as its server `key`. Both apps run in this process, whose connections to one
/// environment replace each other, so each calls it something else. The program of its native environment, `native`'s,
/// is the one that asks.
fn open(home: &mut Home, key: &str, native: &Home) -> App {
    let text = format!("[servers.{key}]\ndestination = \"dev@{key}\"\nname = \"Build box\"\n");
    let mut config = config(&MemConfig::new(&text), Vec::new());
    let launch = home.spec().launch.expect("a launch");
    config.set_server_launch(Box::new(move |_, _| launch.clone()));
    let specs = vec![home.spec_as(&format!("ssh:{key}"), "Build box"), native.spec()];
    let mut app = App::open_envs(specs, Some(config));
    app.connected(home);
    app
}

/// The banner over the terminal. On Windows the runner's job makes the core say that its terminals end with it, which is
/// no matter here.
fn banner(app: &mut App) -> Option<&'static str> {
    let banner = app.banner().map(|banner| banner.key());
    banner.filter(|key| *key != "server_logout")
}

fn line(app: &mut App, text: &str) -> bool {
    app.screen()
        .is_some_and(|screen| screen.lines().any(|line| line.trim() == text))
}

/// Both apps take what the core sent.
fn settle(apps: [&mut App; 2]) {
    for app in apps {
        app.wait("nothing on its way", |a| {
            a.read(|r, _| !r.requests_pending() && !r.inbox_pending())
        });
    }
}

/// AC-SSH-75: a tab that another app shows says so; the window's focus does not take it back, Enter and the button do, and
/// nothing typed before that reaches the program later.
#[test]
fn a_tab_moves_between_two_apps_only_when_the_user_wants_it() {
    let mut home = Home::new();
    let native = Home::beside(&home);
    let mut desk = open(&mut home, "build", &native);
    desk.new_tab_and_run("echo from-desk", "from-desk");
    let mut laptop = open(&mut home, "work", &native);
    laptop.wait("the tab on the laptop", |a| line(a, "from-desk"));
    desk.wait("the desk's banner", |a| banner(a) == Some("taken"));
    assert_eq!(banner(&mut laptop), None);

    crate::stat::focus(&mut desk.driver);
    desk.driver.type_text("echo lost");
    settle([&mut desk, &mut laptop]);
    assert_eq!((banner(&mut desk), banner(&mut laptop)), (Some("taken"), None));

    desk.driver.keys("enter");
    desk.wait("the tab here again", |a| banner(a).is_none());
    laptop.wait("the laptop's banner", |a| banner(a) == Some("taken"));
    desk.driver.type_text("echo back-$((40+2))").keys("enter");
    desk.wait("its keys", |a| line(a, "back-42"));
    let screen = desk.screen().expect("a screen");
    assert!(!screen.contains("lost"), "{screen}");

    laptop.driver.click("term.banner.action:Show it here");
    laptop.wait("the tab on the laptop again", |a| line(a, "back-42"));
    desk.wait("the desk's banner again", |a| banner(a) == Some("taken"));
    laptop.driver.type_text("echo there-$((1+1))").keys("enter");
    laptop.wait("the keys", |a| line(a, "there-2"));

    // The core comes back, and with it both apps: neither takes the other's tab.
    home.restart_core();
    laptop.connected(&mut home);
    desk.connected(&mut home);
    laptop.wait("the tab after the restart", |a| line(a, "there-2"));
    settle([&mut desk, &mut laptop]);
    assert_eq!((banner(&mut desk), banner(&mut laptop)), (Some("taken"), None));
}

/// AC-SSH-77: what one app stopped for good the other does not start again, before its user does.
#[test]
fn a_stop_for_good_is_not_undone_by_the_other_app() {
    let mut home = Home::new();
    let native = Home::beside(&home);
    let mut desk = open(&mut home, "build", &native);
    desk.new_tab_and_run("echo from-desk", "from-desk");
    let mut laptop = open(&mut home, "work", &native);
    laptop.wait("the tab on the laptop", |a| line(a, "from-desk"));
    let (root, window) = (laptop.root.clone(), laptop.driver.window);
    let ran = laptop.driver.cx.update_window(window, |_, window, cx| {
        root.update(cx, |r, cx| r.run_action("core.stop", window, cx))
    });
    assert!(ran.expect("the window"));
    laptop.driver.capture();
    laptop.driver.click("dialog.btn:action");
    laptop.wait("the stop", |a| {
        a.read(|r, _| r.quit_progress() == Some(QuitProgress::Exit))
    });
    desk.wait("the desk's banner", |a| banner(a) == Some("server_stopped"));
    desk.driver.advance(std::time::Duration::from_secs(120));
    assert_eq!(banner(&mut desk), Some("server_stopped"));
    let tries = |a: &mut App| a.read(|r, _| r.bridge_pids().iter().any(|(id, _)| id == "ssh:build"));
    assert!(!tries(&mut desk), "nothing connects");
    let status = std::process::Command::new(crate::harness::zookeepr_bin())
        .args(["core", "status"])
        .env_clear()
        .envs(home.env())
        .output()
        .expect("core status");
    assert!(
        String::from_utf8_lossy(&status.stdout).contains("\"running\":false"),
        "{status:?}"
    );
    desk.driver.click("term.banner.action:Start again");
    desk.wait("the core and its tab", |a| {
        a.phase() == Some(Phase::Connected)
            && banner(a).is_none()
            && a.read(|r, _| r.terminals().iter().any(|t| t.running))
    });
}

/// AC-SSH-83: a server from which one app removes zookeepr is not connected again by the other, until its user says so.
#[test]
fn a_removal_is_not_undone_by_the_other_app() {
    let mut home = Home::new();
    let native = Home::beside(&home);
    let mut desk = open(&mut home, "build", &native);
    desk.new_tab_and_run("echo from-desk", "from-desk");
    // What the script of the removal runs there.
    let stopped = std::process::Command::new(crate::harness::zookeepr_bin())
        .args(["core", "stop", "--removed"])
        .env_clear()
        .envs(home.env())
        .output()
        .expect("core stop");
    assert!(stopped.status.success(), "{stopped:?}");
    desk.wait("the banner", |a| banner(a) == Some("server_gone"));
    desk.driver.advance(std::time::Duration::from_secs(120));
    assert_eq!(banner(&mut desk), Some("server_gone"));
    assert!(!desk.read(|r, _| r.bridge_pids().iter().any(|(id, _)| id == "ssh:build")));
    desk.driver.click("term.banner.action:Install again");
    desk.wait("the core", |a| {
        a.phase() == Some(Phase::Connected) && banner(a).is_none()
    });
}

/// After a click on the banner of a server that is away, the keys are in its terminal again once it is connected.
#[test]
fn the_keys_come_back_with_the_server() {
    let mut home = Home::new();
    let native = Home::beside(&home);
    let mut app = open(&mut home, "build", &native);
    app.new_tab_and_run("echo ready", "ready");
    let root = app.root.clone();
    app.driver.cx.update(|cx| {
        root.read(cx).deliver(0, Item::Why(End::SignIn));
        root.read(cx).deliver(0, Item::Ended("it ended".into()));
    });
    app.wait("the banner", |a| banner(a) == Some("server_sign_in"));
    assert_ne!(app.phase(), Some(Phase::Connected));
    app.driver.click("term.banner.action:Connect");
    let root = app.root.clone();
    let keys = app.driver.cx.update_window(app.driver.window, |_, window, cx| {
        let root = root.read(cx);
        let view = root
            .active_tab()
            .and_then(|tab| root.terminal_view(tab))
            .expect("its view");
        view.read(cx).focus_handle(cx).is_focused(window)
    });
    assert!(keys.expect("the window"), "the click leaves them to the terminal");
    app.wait("the terminal", |a| {
        a.phase() == Some(Phase::Connected) && banner(a).is_none() && line(a, "ready")
    });
    app.driver.type_text("echo typed-$((40+2))").keys("enter");
    app.wait("the keys", |a| line(a, "typed-42"));
}
