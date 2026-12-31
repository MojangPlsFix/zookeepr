//! AC-KEY-17: the shortcuts work whatever became of the view that had the focus, over a real core. Like `conn.rs` these
//! wait on process start-up: plain tests outside the per-case budget.

use zookeepr_app::vm::rail::{Distro, EnvState};

use crate::conn::{App, Home};
use crate::harness::fake_core::config;
use crate::pal::{palette, palette_focused, terminal_focused, tree_focused};

fn projects(app: &mut App) -> usize {
    app.read(|r, cx| r.projects().read(cx).tree().projects().len())
}

/// The palette opens by its shortcut and closes again.
#[track_caller]
fn shortcuts_work(app: &mut App) {
    app.driver.capture();
    app.driver.keys("ctrl-shift-p");
    assert!(palette_focused(&mut app.driver), "no key arrives");
    app.driver.keys("escape");
    assert!(palette(&mut app.driver).is_none());
}

/// Ctrl+Shift+T opens a tab that takes the keys.
#[track_caller]
fn a_tab_opens(app: &mut App) {
    let before = app.read(|r, cx| r.tab_ids(cx)).len();
    app.driver.capture();
    app.driver.keys("ctrl-shift-t");
    app.wait("the new tab", |a| {
        a.read(|r, cx| r.tab_ids(cx).len() > before && r.active_tab().is_some_and(|id| !id.starts_with("pending:")))
    });
    assert!(terminal_focused(&mut app.driver));
}

/// `Add project…` in the empty tree goes with the first project, and the last tab's close button with the tab.
#[test]
fn after_the_first_project_and_after_the_last_tab_by_mouse() {
    let mut home = Home::new();
    let dir = home.root.join("fakehome").join("app");
    std::fs::create_dir_all(&dir).expect("project dir");
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.driver.click("panel.tree.add_project");
    app.driver.type_text(&dir.to_string_lossy()).keys("enter");
    // A folder without git is asked about.
    app.wait("the question or the project", |a| {
        a.read(|r, cx| r.dialog(cx).is_some()) || projects(a) == 1
    });
    if projects(&mut app) == 0 {
        app.driver.keys("enter");
    }
    app.wait("the project", |a| projects(a) == 1 && a.read(crate::conn::has_worktree));
    a_tab_opens(&mut app);

    let tab = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("a tab");
    app.driver.click(&format!("tabs.tab.close:{tab}"));
    // A shell that still runs a program of its start-up files is asked about.
    app.wait("the question or no tab", |a| {
        a.read(|r, cx| r.dialog(cx).is_some() || r.tab_ids(cx).is_empty())
    });
    if app.read(|r, cx| r.dialog(cx).is_some()) {
        app.driver.capture();
        app.driver.click("dialog.btn:action");
    }
    app.wait("no tab", |a| a.read(|r, cx| r.tab_ids(cx)).is_empty());
    a_tab_opens(&mut app);
}

/// The tree had the focus and goes: with the last project a dialog removed, whose invoker it is, and with the switch to an
/// environment without a project.
#[test]
fn after_the_tree_went() {
    let mut native = Home::new();
    let mut fake = Home::beside(&native);
    let distros = vec![Distro {
        name: "Fake".into(),
        state: EnvState::Connected,
        guid: None,
    }];
    let specs = vec![native.spec(), fake.spec_as("wsl:Fake", "Fake")];
    let mut app = App::open_envs(specs, Some(config(distros)));
    app.connected(&mut native);
    app.driver.click("rail.env:wsl:Fake");
    app.connected(&mut fake);
    app.driver.click("rail.env:native");
    app.in_project();

    let select = |app: &mut App, env: &str| {
        app.driver.keys("ctrl-shift-p");
        app.driver.type_text(&format!("Environment: {env}")).keys("enter");
        app.driver.capture();
    };
    app.driver.keys("ctrl-shift-e");
    assert!(tree_focused(&mut app.driver));
    select(&mut app, "Fake");
    assert_eq!(projects(&mut app), 0);
    shortcuts_work(&mut app);

    app.driver.click("rail.env:native");
    app.wait("the project", |a| projects(a) == 1);
    app.driver.keys("ctrl-shift-e left");
    app.driver.keys("delete");
    assert!(app.read(|r, cx| r.dialog(cx).is_some()), "the question");
    app.driver.click("dialog.btn:action");
    app.wait("no project", |a| projects(a) == 0);
    shortcuts_work(&mut app);
}

/// A tab that ends under the Agents page leaves the keys with the page, and so does a palette that was open over it.
#[test]
fn what_is_open_keeps_the_keys() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.in_project();
    a_tab_opens(&mut app);
    let first = app.read(|r, _| r.active_tab().map(str::to_owned));
    a_tab_opens(&mut app);
    let second = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("a tab");

    let (root, window) = (app.root.clone(), app.driver.window);
    let run = |app: &mut App, action: &str| {
        let ran = app.driver.cx.update_window(window, |_, window, cx| {
            root.update(cx, |r, cx| r.hand(cx).run_action(action, window, cx))
        });
        assert!(ran.expect("the window"), "{action}");
        app.driver.capture();
    };
    let focused = |app: &mut App| {
        let focused = app.driver.cx.update_window(window, |_, window, cx| window.focused(cx));
        focused.expect("the window")
    };
    run(&mut app, "skills.open");
    let page = focused(&mut app);
    assert!(page.is_some() && !terminal_focused(&mut app.driver));
    home.cli(&["terminal", "close", &second, "--force"], &[]);
    app.wait("the other tab", |a| {
        a.read(|r, _| r.active_tab().map(str::to_owned)) == first
    });
    assert!(focused(&mut app) == page, "the tab under the page took the keys");
    run(&mut app, "palette.open");
    assert!(palette_focused(&mut app.driver));
    app.driver.keys("escape");
    assert!(focused(&mut app) == page, "back on the page");
    app.driver.keys("escape");
    assert!(terminal_focused(&mut app.driver));
}
