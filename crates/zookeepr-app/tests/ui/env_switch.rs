//! Environment switches through the root against two REAL cores: `native` and a second home's core shown as the
//! distro `wsl:Fake`. Each environment keeps its own attached tabs and their mirrors while another one is shown, so
//! switching back, or a notification click that switches, shows the tab live with its history (AC-RAIL-14,
//! AC-TRAY-18). Without a project no tab opens (DECISIONS 2026-12-14, AC-STATE-01, AC-STATE-02).
//!
//! Like `conn.rs` these wait on process start-up and shell output: plain tests outside the per-case budget.

use std::cell::RefCell;
use std::rc::Rc;

use zookeepr_app::ui::root::{RootEvent, Toasts};
use zookeepr_app::vm::attention::{Route, Toast};
use zookeepr_app::vm::palette::{Mode, Step};
use zookeepr_app::vm::rail::{Distro, EnvState};

use crate::conn::{App, Home};
use crate::env_snapshot::config;

const FAKE: &str = "wsl:Fake";

/// Both cores connected, `native` selected and in a project; the second home's core is the distro `Fake`.
fn two_envs() -> (App, Home, Home) {
    let mut native = Home::new();
    let mut fake = Home::beside(&native);
    let distros = vec![Distro {
        name: "Fake".into(),
        state: EnvState::Connected,
        guid: None,
    }];
    let specs = vec![native.spec(), fake.spec_as(FAKE, "Fake")];
    let mut app = App::open_envs(specs, Some(config(distros)));
    app.connected(&mut native);
    app.wait("the second core", |a| a.read(|r, _| r.bridge_pids().len()) == 2);
    switch(&mut app, FAKE);
    app.connected(&mut fake);
    switch(&mut app, "native");
    (app, native, fake)
}

fn switch(app: &mut App, env: &str) {
    app.driver.click(&format!("rail.env:{env}"));
    assert_eq!(
        app.read(|r, _| r.selected_env().map(str::to_owned)).as_deref(),
        Some(env)
    );
}

fn active(app: &mut App) -> Option<String> {
    app.read(|r, _| r.active_tab().map(str::to_owned))
}

/// The visible tab still shows `before` and runs what is typed now.
fn live_with_history(app: &mut App, before: &str, now: &str) {
    app.wait(&format!("{before:?} still on screen"), |a| {
        a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == before))
    });
    app.driver.type_text(&format!("echo {now}")).keys("enter");
    app.wait(&format!("{now:?} on screen"), |a| {
        a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == now))
    });
}

/// AC-RAIL-14: away to another environment and back, the tab that was shown is shown again, attached: its history
/// is there and what is typed reaches it.
#[test]
fn ac_rail_14_switching_back_shows_the_tab_live_with_its_history() {
    let (mut app, _native, _fake) = two_envs();
    app.new_tab_and_run("echo before-switch", "before-switch");
    let tab = active(&mut app);
    switch(&mut app, FAKE);
    switch(&mut app, "native");
    assert_eq!(active(&mut app), tab);
    live_with_history(&mut app, "before-switch", "after-switch");
}

/// AC-TRAY-18: a notification of a `native` tab clicked while `wsl:Fake` is shown selects `native` and shows that
/// tab live with its history.
#[test]
fn ac_tray_18_a_click_after_an_environment_switch_shows_the_live_tab() {
    let (mut app, native, _fake) = two_envs();
    let shown: Rc<RefCell<Vec<Toast>>> = Rc::default();
    let record = shown.clone();
    app.driver.cx.update(|cx| {
        Toasts::install(
            cx,
            Route::FdoAppIcon,
            Box::new(move |t: &Toast| record.borrow_mut().push(t.clone())),
        )
    });
    app.new_tab_and_run("echo before-toast", "before-toast");
    let tab = active(&mut app).expect("a tab");
    app.new_tab_and_run("echo other", "other");
    switch(&mut app, FAKE);
    native.cli(&["notify", "build done"], &[("ZOOKEEPR_TERMINAL_ID", &tab)]);
    app.wait("the toast", |_| !shown.borrow().is_empty());
    let id = shown.borrow()[0].id;
    let (root, window) = (app.root.clone(), app.driver.window);
    app.driver
        .cx
        .update_window(window, |_, window, cx| {
            root.update(cx, |r, cx| r.open_toast(id, window, cx))
        })
        .expect("window");
    assert_eq!(
        app.read(|r, _| r.selected_env().map(str::to_owned)).as_deref(),
        Some("native")
    );
    assert_eq!(active(&mut app).as_deref(), Some(tab.as_str()));
    let strip = app.read(|r, cx| r.tab_ids(cx));
    assert_eq!(strip.len(), 2, "only native's tabs: {strip:?}");
    live_with_history(&mut app, "before-toast", "after-toast");
}

/// AC-KEY-12: `terminal new --focus` in the environment that is not shown selects that environment and shows the new
/// tab; tray-only, the same happens once the window is bound again, in a worktree other than the one the environment
/// had current, and it stays so once the window's events are delivered.
#[test]
fn ac_key_12_focus_requested_from_the_other_environment_selects_it() {
    let (mut app, _native, fake) = two_envs();
    let work = crate::conn::add_work_project(&fake.env());
    let other = format!("{work}-other");
    std::fs::create_dir_all(&other).expect("the other folder");
    fake.cli(&["project", "add", "--folder", &other], &[]);
    let id = |made: serde_json::Value| made["id"].as_str().expect("terminal id").to_owned();
    let made = id(fake.cli(&["terminal", "new", "--focus", "--cwd", &work], &[]));
    app.wait("the focused tab", |a| {
        a.read(|r, _| r.active_tab().map(str::to_owned)).as_deref() == Some(made.as_str())
    });
    assert_eq!(
        app.read(|r, _| r.selected_env().map(str::to_owned)).as_deref(),
        Some(FAKE)
    );
    app.wait("its paint", |a| a.screen().is_some_and(|s| !s.trim().is_empty()));

    switch(&mut app, "native");
    let (root, window) = (app.root.clone(), app.driver.window);
    let shown = Rc::new(std::cell::Cell::new(false));
    let asked = shown.clone();
    app.driver.cx.update(|cx| {
        root.update(cx, |r, cx| r.detach_window(cx));
        cx.subscribe(&root, move |_, event: &RootEvent, _| {
            if matches!(event, RootEvent::ShowWindow) {
                asked.set(true);
            }
        })
        .detach();
    });
    let later = id(fake.cli(&["terminal", "new", "--focus", "--cwd", &other], &[]));
    let start = std::time::Instant::now();
    while !shown.get() {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(20),
            "no ShowWindow for the focus request"
        );
        app.driver.cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.driver
        .cx
        .update_window(window, |_, window, cx| {
            root.update(cx, |r, cx| r.attach_window(window, cx))
        })
        .expect("window");
    app.driver.cx.run_until_parked();
    assert_eq!(
        app.read(|r, _| r.selected_env().map(str::to_owned)).as_deref(),
        Some(FAKE)
    );
    let current = app.read(|r, cx| {
        r.projects()
            .read(cx)
            .tree()
            .selected()
            .map(|w| w.path.as_str().to_owned())
    });
    assert_eq!(current.as_deref(), Some(other.as_str()), "the request's worktree");
    assert_eq!(active(&mut app).as_deref(), Some(later.as_str()));
}

/// AC-STATE-01, AC-STATE-02: connected without a project, the strip has no `+`, and `tab.new`, a quick-launch chord
/// and the new-tab chooser open no tab: they open the add-project prompt instead.
#[test]
fn ac_state_01_02_without_a_project_no_tab_opens() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.driver.capture().assert_absent("tabs.add");
    for keys in ["ctrl-shift-t", "ctrl-shift-1"] {
        app.driver.keys(keys);
        let mode = app.read(|r, cx| r.palette().map(|p| p.read(cx).palette().mode().clone()));
        assert_eq!(
            mode,
            Some(Mode::Text(Step::AddProject)),
            "{keys}: the add-project prompt"
        );
        assert_eq!(app.read(|r, cx| r.tab_ids(cx)), Vec::<String>::new(), "{keys}: no tab");
        app.driver.keys("escape");
    }
    assert_eq!(
        home.cli(&["terminal", "list"], &[]),
        serde_json::json!([]),
        "no terminal"
    );
}
