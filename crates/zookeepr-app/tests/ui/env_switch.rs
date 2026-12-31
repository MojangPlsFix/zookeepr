//! Environment switches through the root against two REAL cores: `native` and a second home's core shown as the
//! distro `wsl:Fake`. Each environment keeps its own attached tabs and their mirrors while another one is shown, so
//! switching back, or a notification click that switches, shows the tab live with its history (AC-RAIL-14,
//! AC-TRAY-18). Without a project no tab opens (DECISIONS 2026-12-14, AC-STATE-01, AC-STATE-02).
//!
//! Like `conn.rs` these wait on process start-up and shell output: plain tests outside the per-case budget.

use std::cell::RefCell;
use std::rc::Rc;

use zookeepr_app::ui::root::{RootEvent, Toasts};
use zookeepr_app::vm::attention::{Order, Route, Toast};
use zookeepr_app::vm::palette::{Mode, Step};
use zookeepr_app::vm::rail::{Distro, EnvState};

use crate::conn::{App, Home};
use crate::harness::fake_core::config;
use crate::harness::{scenario::Fixture, test_bin};
use crate::pal::terminal_focused;

pub(crate) const FAKE: &str = "wsl:Fake";

/// Both cores connected, `native` selected and in a project; the second home's core is the distro `Fake`.
pub(crate) fn two_envs() -> (App, Home, Home) {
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

pub(crate) fn switch(app: &mut App, env: &str) {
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

/// The toasts raised from now on.
fn record_toasts(app: &mut App) -> Rc<RefCell<Vec<Toast>>> {
    let shown: Rc<RefCell<Vec<Toast>>> = Rc::default();
    let record = shown.clone();
    app.driver.cx.update(|cx| {
        Toasts::install(
            cx,
            Route::FdoAppIcon,
            Box::new(move |order| {
                if let Order::Show(toast) = order {
                    record.borrow_mut().push(*toast);
                }
            }),
        )
    });
    shown
}

/// AC-STAT-10, AC-NOTIF-04: the selected tab of the focused window notifies while a page covers it, not while the
/// user sees it, the palette over it or not; a click on the notification shows the tab.
#[test]
fn ac_stat_10_a_tab_under_a_page_notifies() {
    let (mut app, native, _fake) = two_envs();
    let shown = record_toasts(&mut app);
    app.new_tab_and_run("echo ready", "ready");
    let tab = active(&mut app).expect("a tab");
    crate::stat::focus(&mut app.driver);
    for over in ["", "palette.open"] {
        if !over.is_empty() {
            run(&mut app, over);
        }
        native.cli(&["notify", "seen"], &[("ZOOKEEPR_TERMINAL_ID", &tab)]);
        // Time to arrive: it must not find the first page below. Arriving late fails the test, never passes it.
        for _ in 0..10 {
            app.driver.capture();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    app.driver.keys("escape");
    for page in ["settings.open", "skills.open", "errors.open"] {
        run(&mut app, page);
        native.cli(&["notify", page], &[("ZOOKEEPR_TERMINAL_ID", &tab)]);
        app.wait(&format!("the toast under {page}"), |_| !shown.borrow().is_empty());
        let toasts = std::mem::take(&mut *shown.borrow_mut());
        let bodies: Vec<_> = toasts.iter().map(|toast| toast.body.as_str()).collect();
        assert_eq!(bodies, [page]);
        let (root, window) = (app.root.clone(), app.driver.window);
        app.driver
            .cx
            .update_window(window, |_, window, cx| {
                root.update(cx, |r, cx| r.open_toast(toasts[0].id, window, cx))
            })
            .expect("window");
        app.driver.cx.run_until_parked();
        assert!(terminal_focused(&mut app.driver), "{page}");
        let shot = app.driver.capture();
        for id in ["settings.page", "skills.page", "errors.page"] {
            shot.assert_absent(id);
        }
        // Past the limit of one notification per tab in 5 s.
        app.driver.advance(std::time::Duration::from_secs(6));
    }
}

fn run(app: &mut App, action: &str) {
    let (root, window) = (app.root.clone(), app.driver.window);
    app.driver
        .cx
        .update_window(window, |_, window, cx| {
            root.update(cx, |r, cx| {
                assert!(r.hand(cx).run_action(action, window, cx), "{action}")
            })
        })
        .expect("window");
    app.driver.cx.run_until_parked();
}

/// AC-TRAY-18: a notification of a `native` tab clicked while `wsl:Fake` is shown selects `native` and shows that
/// tab live with its history.
#[test]
fn ac_tray_18_a_click_after_an_environment_switch_shows_the_live_tab() {
    let (mut app, native, _fake) = two_envs();
    let shown = record_toasts(&mut app);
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
    // The core asked the app to show the tab (`focused`, D44): the app was attached and subscribed.
    let id = |made: serde_json::Value| {
        assert_eq!(made["focused"], true, "the focus request reached the app: {made}");
        made["id"].as_str().expect("terminal id").to_owned()
    };
    let made = id(app.cli(&fake, &["terminal", "new", "--focus", "--cwd", &work]));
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
    let later = id(app.cli(&fake, &["terminal", "new", "--focus", "--cwd", &other]));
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

/// What a CLI spawn must leave alone, and what it may add (AC-KEY-11, AC-KEY-12).
#[derive(Debug, PartialEq)]
struct Shown {
    env: Option<String>,
    worktree: Option<String>,
    active: Option<String>,
    strip: Vec<String>,
    terminal_focused: bool,
    activations: u64,
}

fn shown(app: &mut App) -> Shown {
    let (env, worktree, active, strip, activations) = app.read(|r, cx| {
        (
            r.selected_env().map(str::to_owned),
            r.selected_worktree(cx),
            r.active_tab().map(str::to_owned),
            r.tab_ids(cx),
            r.activations(),
        )
    });
    Shown {
        env,
        worktree,
        active,
        strip,
        terminal_focused: terminal_focused(&mut app.driver),
        activations,
    }
}

fn agents(app: &mut App) -> usize {
    app.read(|r, _| r.terminals().iter().filter(|t| t.status.is_some()).count())
}

/// A native app in the home's `work` project with one shell tab running, and `<work>-other` as a second project:
/// the worktree where `s-cli-spawn`'s `t_cli_codex` opens while `work` stays current.
fn spawn_setup(native: &Home, app: &mut App) -> (String, String) {
    app.new_tab_and_run("echo first", "first");
    let home = native.env().into_iter().find(|(k, _)| k == "HOME").expect("HOME").1;
    // Native separators: the worktree paths the app lists are compared with `other` (`C:\…` on Windows).
    let path = |name: &str| {
        std::path::Path::new(&home)
            .join(name)
            .to_str()
            .expect("UTF-8")
            .to_owned()
    };
    let (work, other) = (path("work"), path("work-other"));
    std::fs::create_dir_all(&other).expect("the other folder");
    native.cli(&["project", "add", "--folder", &other], &[]);
    app.wait("both projects listed", |a| {
        a.read(|r, cx| r.projects().read(cx).tree().worktrees().len() == 2)
    });
    (work, other)
}

/// The `[[spawn]]` of fixture `scenario` run through the CLI of `home`'s core in `cwd`: a program that reports the
/// fixture's status for its harness (OSC 7501, as an agent's program does) and holds its screen. Returns the new
/// terminal's id.
fn spawn(app: &mut App, home: &Home, scenario: &str, cwd: &str) -> String {
    let fixture = Fixture::raw(scenario);
    let spawn = &fixture["spawn"][0];
    let text = |key: &str| {
        spawn[key]
            .as_str()
            .unwrap_or_else(|| panic!("{scenario}: spawn.{key}"))
            .to_owned()
    };
    let pairs = [
        ("state".to_owned(), text("status")),
        ("app".to_owned(), text("harness")),
    ];
    let screen = home.root.join(format!("{scenario}.vt"));
    std::fs::write(&screen, zookeepr_testkit::script::status_report(&pairs)).expect("screen file");
    let emit = test_bin("zk-emit");
    let (emit, screen) = (emit.to_str().expect("UTF-8"), screen.to_str().expect("UTF-8"));
    let title = text("title");
    let mut args = vec!["terminal", "new", "--cwd", cwd, "--title", title.as_str()];
    if spawn["focus"].as_bool() == Some(true) {
        args.push("--focus");
    }
    args.extend(["--", emit, "--screen", screen]);
    app.cli(home, &args)["id"].as_str().expect("terminal id").to_owned()
}

/// AC-KEY-11 (`s-cli-spawn`): an agent opened through the CLI without `--focus`, in another worktree and then in the
/// current one, while keys are typed, changes neither the environment, the current worktree, the visible tab nor
/// keyboard focus and does not raise the window; every key reaches the tab that was visible. The Agents list gains
/// the agent, and the current worktree's strip gains the shell tab beside the visible one.
#[test]
fn ac_key_11_a_cli_tab_without_focus_steals_nothing() {
    let expect = Fixture::raw("s-cli-spawn")["expect"].clone();
    let mut native = Home::new();
    let mut app = App::open(&native);
    app.connected(&mut native);
    let (work, other) = spawn_setup(&native, &mut app);
    let before = shown(&mut app);
    assert!(before.terminal_focused && before.active.is_some(), "{before:?}");
    assert_eq!(
        before.activations,
        expect["activations"].as_integer().unwrap_or(-1) as u64
    );
    let agents_before = agents(&mut app);

    app.driver.type_text("k");
    spawn(&mut app, &native, "s-cli-spawn", &other);
    let added = expect["agents_added"].as_integer().expect("agents_added") as usize;
    app.wait("the agent listed", |a| agents(a) == agents_before + added);
    assert_eq!(shown(&mut app), before, "an agent in another worktree");

    app.driver.type_text("q");
    let strip = before.strip.len();
    native.cli(&["terminal", "new", "--cwd", &work, "--title", "second"], &[]);
    app.wait("the new tab in the strip", |a| {
        a.read(|r, cx| r.tab_ids(cx).len()) == strip + 1
    });
    let after = shown(&mut app);
    assert_eq!(after.strip[..strip], before.strip[..], "the strip keeps its tabs");
    assert_eq!(
        Shown {
            strip: before.strip.clone(),
            ..after
        },
        before,
        "a tab in the current worktree"
    );

    app.driver.type_text("z");
    app.wait("every key on the visible tab", |a| {
        a.screen()
            .is_some_and(|s| s.lines().any(|l| l.trim_end().ends_with("kqz")))
    });
    let last = shown(&mut app);
    assert_eq!(last.active, before.active);
    assert!(last.terminal_focused);
    assert_eq!(last.activations, 0, "the window was not raised");
}

/// AC-KEY-12 (`s-focus-requested`): the same agent opened with `--focus` selects its worktree and tab and raises the
/// window once; keyboard focus is in the new tab's terminal.
#[test]
fn ac_key_12_a_focus_flag_selects_the_new_tab_and_raises_the_window() {
    let expect = Fixture::raw("s-focus-requested")["expect"].clone();
    let mut native = Home::new();
    let mut app = App::open(&native);
    app.connected(&mut native);
    let (_, other) = spawn_setup(&native, &mut app);
    let before = shown(&mut app);
    assert_eq!(before.activations, 0);
    let other_worktree = app
        .read(|r, cx| {
            r.projects()
                .read(cx)
                .tree()
                .worktrees()
                .iter()
                .find(|w| w.path.as_str() == other)
                .map(|w| w.id.as_str().to_owned())
        })
        .expect("the other worktree is listed");
    // He typed the last command a while ago.
    app.driver.advance(std::time::Duration::from_secs(2));
    let made = spawn(&mut app, &native, "s-focus-requested", &other);
    app.wait("the requested tab shown", |a| {
        a.read(|r, _| r.active_tab().map(str::to_owned)).as_deref() == Some(made.as_str())
    });
    let now = shown(&mut app);
    assert_eq!(
        now.worktree.as_deref(),
        Some(other_worktree.as_str()),
        "the request's worktree"
    );
    assert_eq!(now.activations, expect["activations"].as_integer().unwrap_or(-1) as u64);
    assert_eq!(now.terminal_focused, expect["focus"].as_str() == Some("term"));
    assert_eq!(now.env, before.env);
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
