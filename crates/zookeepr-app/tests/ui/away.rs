//! He goes to a tab of a server that is away (AC-PAL-18): the app connects the server, asks what its `ssh` asks, and takes him
//! there, unless it does not come.

use zookeepr_app::conn::{Item, Launch};
use zookeepr_app::ui::root::RootView;
use zookeepr_app::vm::conn_state::Banner;
use zookeepr_app::vm::rail::EnvState;
use zookeepr_app::vm::server::{Destination, End, Server};
use zookeepr_app::vm::tray::menu::Action;

use zookeepr_proto::model::ServerKey;

use crate::conn::{App, Home};
use crate::env_switch::switch;
use crate::harness::fake_core::config_with;
use crate::pal::terminal_focused;
use crate::root_wiring::through_root::silent;
use crate::state::{Bridge, spec_through};
use crate::targets::{act, active, listed};

const BUILD: &str = "ssh:build";

struct Away {
    app: App,
    bridge: Bridge,
    /// The tab he saw last there, and the one he goes to.
    first: String,
    goal: String,
    _homes: (Home, Home),
}

/// How the server is signed in to where he connects it.
#[derive(Clone, Copy, PartialEq)]
enum SignIn {
    ByKey,
    /// The first time it only stands there, until the test ends it.
    Never,
    /// This computer has no `ssh`.
    NoSsh,
    #[cfg(unix)]
    ByPassword,
}

/// The app's own launch of the server, where its `ssh` is not there.
fn without_ssh() -> Launch {
    let server = Server {
        key: ServerKey::new("build").expect("a key"),
        destination: Destination::new("dev@build").expect("a destination"),
        name: Some("Build box".into()),
    };
    let mut launch = Launch::server(&server, true);
    launch.program = std::env::temp_dir().join("zookeepr-has-no-ssh");
    launch
}

/// A server with two tabs that is away, and he is on this computer.
fn away(sign_in: SignIn) -> Away {
    let mut native = Home::new();
    let mut server = Home::beside(&native);
    let bridge = Bridge::new();
    let mut spec = spec_through(&server, &bridge);
    (spec.id, spec.name) = (BUILD.into(), "Build box".into());
    let launch = spec.launch.clone().expect("a launch");
    let mut config = config_with(
        "[servers.build]\ndestination = \"dev@build\"\nname = \"Build box\"\n",
        Vec::new(),
    );
    let tries = std::cell::Cell::new(0);
    config.set_server_launch(Box::new(move |_, asking| {
        if asking && sign_in == SignIn::Never && tries.replace(1) == 0 {
            return silent("Build box", None);
        }
        if asking && sign_in == SignIn::NoSsh {
            return without_ssh();
        }
        #[cfg_attr(windows, expect(unused_mut))]
        let mut launch = launch.clone();
        #[cfg(unix)]
        if asking && sign_in == SignIn::ByPassword {
            // In place of `ssh`: it asks, and becomes the bridge.
            let script = r#""$SSH_ASKPASS" "dev@build's password: " > /dev/null || exit 1
unset SSH_ASKPASS SSH_ASKPASS_REQUIRE ZOOKEEPR_ASK_SOCKET ZOOKEEPR_ASK_TOKEN
exec "$0" "$@""#;
            let program = std::mem::replace(&mut launch.program, "/bin/sh".into());
            launch.args.splice(0..0, ["-c".into(), script.into(), program.into()]);
        }
        launch
    }));
    let mut app = App::open_envs(vec![native.spec(), spec], Some(config));
    app.connected(&mut native);
    switch(&mut app, BUILD);
    app.connected(&mut server);
    app.new_tab_and_run("echo first", "first");
    let first = active(&mut app).expect("a tab");
    app.new_tab_and_run("echo goal", "goal");
    let goal = active(&mut app).expect("a tab");
    assert_eq!(listed(&server), [first.clone(), goal.clone()]);
    app.driver.click(&format!("tabs.tab:{first}"));
    app.wait("nothing on its way", |a| a.read(|r, _| !r.requests_pending()));

    // None that is tried again starts.
    bridge.cut();
    ends(&mut app);
    app.wait("it to be away", is_off);
    switch(&mut app, "native");
    Away {
        app,
        bridge,
        first,
        goal,
        _homes: (native, server),
    }
}

fn is_off(app: &mut App) -> bool {
    state(app) != EnvState::Starting && state(app) != EnvState::Connected
}

fn state(app: &mut App) -> EnvState {
    let envs = app.read(|r, cx| r.rail_envs(cx));
    envs.iter().find(|env| env.id == BUILD).expect("the server").state
}

/// The key and the words of the banner that stands there.
fn why(app: &mut App) -> Option<(&'static str, String)> {
    let root = app.root.clone();
    match app.driver.cx.update(|cx| root.update(cx, |r, cx| r.banner(cx))) {
        Some(Banner::Server(banner)) => Some((banner.key, banner.text)),
        _ => None,
    }
}

/// Its `ssh` ends as with a network that is gone.
fn ends(app: &mut App) {
    let root = app.root.clone();
    let ends = |r: &mut RootView| [Item::Why(End::Lost), Item::Ended("gone".into())].map(|item| r.deliver(1, item));
    app.driver.cx.update(|cx| root.update(cx, |r, _| ends(r)));
}

/// As a click on a notification or in the tray, which go the way of the search and the lists.
fn go(away: &mut Away) {
    let tab = Action::Tab {
        env: BUILD.to_owned(),
        tab: away.goal.clone(),
    };
    let errand = away
        .app
        .read(|r, cx| r.tray_errand(tab, cx))
        .expect("it is still listed");
    let (root, window) = (away.app.root.clone(), away.app.driver.window);
    let done = away.app.driver.cx.update_window(window, |_, window, cx| {
        root.update(cx, |r, cx| r.run_errand(errand, window, cx))
    });
    done.expect("the window");
    away.app.driver.cx.run_until_parked();
}

fn arrives(away: &mut Away) {
    let goal = away.goal.clone();
    away.app.wait("the tab he chose", |a| active(a).as_ref() == Some(&goal));
    assert!(terminal_focused(&mut away.app.driver));
    away.app.new_tab_and_run("echo there", "there");
}

/// AC-PAL-18
#[test]
fn a_tab_of_a_server_that_is_away_shows_once_it_is_connected() {
    let mut away = away(SignIn::ByKey);
    away.bridge.restore();
    go(&mut away);
    arrives(&mut away);
}

/// AC-PAL-18: the question of its `ssh` is part of the way.
#[cfg(unix)]
#[test]
fn a_sign_in_on_the_way_leads_to_the_tab() {
    let mut away = away(SignIn::ByPassword);
    away.bridge.restore();
    go(&mut away);
    away.app.wait("the question", |a| a.read(|r, _| r.ask_view().is_some()));
    assert_ne!(active(&mut away.app).as_ref(), Some(&away.goal));
    away.app.driver.type_text("hunter2").keys("enter");
    arrives(&mut away);
}

/// AC-PAL-18: one that does not come says so. Where it is connected later, nothing pulls him to the tab.
#[test]
fn a_server_that_fails_ends_the_way() {
    let mut away = away(SignIn::Never);
    go(&mut away);
    away.app.wait("the attempt", |a| {
        a.read(|r, _| r.bridge_pids().iter().any(|(id, _)| id == BUILD))
    });
    ends(&mut away.app);
    // A loss of a moment is not told.
    away.app.driver.advance(std::time::Duration::from_secs(5));
    away.app.wait("why", |a| why(a).is_some());
    away.app.wait("its state", is_off);
    away.bridge.restore();
    assert!(act(&mut away.app, "server.connect"));
    away.app.wait("the connection", |a| {
        a.read(|r, _| r.phase()) == Some(zookeepr_app::vm::conn_state::Phase::Connected)
    });
    away.app.wait("its lists", |a| {
        a.read(|r, _| !r.requests_pending() && !r.inbox_pending())
    });
    assert_eq!(active(&mut away.app).as_ref(), Some(&away.first));
}

/// AC-SSH-20, AC-PAL-18: an `ssh` that is not there is said, not waited for.
#[test]
fn a_computer_without_ssh_says_so() {
    let mut away = away(SignIn::NoSsh);
    go(&mut away);
    away.app
        .wait("why", |a| why(a).is_some_and(|(key, _)| key == "server_ssh"));
    let (_, text) = why(&mut away.app).expect("a banner");
    assert!(
        text.contains("This computer has no ssh. Install the OpenSSH client."),
        "{text}"
    );
    // Not "away", which is tried again by itself.
    assert_eq!(state(&mut away.app), EnvState::Stopped);
}

/// AC-SSH-22: neither a program that does not start nor a missing part of zookeepr leaves the server at "connecting", and
/// neither looks like a password that was refused.
#[test]
fn what_cannot_start_on_this_computer_is_said() {
    let home = Home::new();
    let missing = std::env::temp_dir().join("zookeepr-is-not-here");
    for (asker, key, words) in [
        (
            home.spec().launch.expect("a launch").program,
            "server_ssh",
            "cannot start",
        ),
        (missing.clone(), "server_cannot_ask", "cannot ask what ssh needs"),
    ] {
        let mut native = home.spec();
        native.launch.as_mut().expect("a launch").program = asker;
        let mut server = home.spec();
        (server.id, server.name) = (BUILD.into(), "Build box".into());
        let mut launch = Launch::native(missing.clone());
        launch.label = BUILD.into();
        server.launch = Some(launch.clone());
        let mut config = config_with(
            "[servers.build]\ndestination = \"dev@build\"\nname = \"Build box\"\n",
            Vec::new(),
        );
        config.set_server_launch(Box::new(move |_, _| launch.clone()));
        let mut app = App::open_envs(vec![native, server], Some(config));
        switch(&mut app, BUILD);
        assert!(act(&mut app, "server.connect"));
        app.driver.advance(std::time::Duration::from_secs(5));
        app.wait("why", |a| {
            why(a).is_some_and(|(is, text)| is == key && text.contains(words))
        });
        assert_eq!(state(&mut app), EnvState::Stopped);
    }
}

/// AC-SSH-91: the shown server, which has tabs, is removed on the settings page, and the page stays.
#[test]
fn removing_the_shown_server_leaves_the_settings_open() {
    let mut away = away(SignIn::ByKey);
    away.app.in_project();
    switch(&mut away.app, BUILD);
    assert!(act(&mut away.app, "settings.open"));
    away.app.driver.click("settings.category:Environments");
    away.app.driver.click(&format!("settings.server.remove:{BUILD}"));
    away.app.driver.click("dialog.btn:action");
    away.app
        .wait("this computer", |a| a.read(|r, _| r.selected_env() == Some("native")));
    assert!(away.app.read(|r, _| r.settings().is_some()));
}
