//! The root view's wiring (M1.U13, M1.U14, M1.U16, M1.U17, M1.U19, M1.U20, M1.U22) through the real `RootView`:
//! - against a REAL core (`conn.rs`'s home and app; plain tests outside the per-case budget): the palette's
//!   `tab.rename` step and `tab.move_left`/`tab.move_right` (AC-TABS-23, AC-TABS-24), the exited bar with Restart
//!   and Close tab (AC-STATE-16), and a tab that keeps its project after `cd /tmp`;
//! - with the [`AppConfig`] global and connect stand-ins that never answer: the `Environment:` palette rows, the
//!   stopped distro's notice and its start confirmation (AC-STATE-06), `Starting Arch` (AC-STATE-07), and `[keys]`
//!   applied and reloaded (AC-PAL-07, AC-STATE-26).

use std::cell::{Cell, RefCell};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use gpui::{AppContext as _, Entity};
use zookeepr_app::conn::Launch;
use zookeepr_app::conn::env::EnvSpec;
use zookeepr_app::ui::root::RootView;
use zookeepr_app::ui::window::AppConfig;
use zookeepr_app::vm::config::{ConfigFs, ConfigPaths, Stamp};
use zookeepr_app::vm::conn_state::Phase;
use zookeepr_app::vm::keymap::{Chord, Key, KeyLayout};
use zookeepr_app::vm::palette::Mode;
use zookeepr_app::vm::rail::{Distro, EnvState, NativeOs};
use zookeepr_app::vm::ui_state::UiState;
use zookeepr_proto::msg::{Settings, TerminalInfo};

use crate::conn::{App, Home};
use crate::harness::{
    Backend, case,
    render::{Driver, new_context},
    scenario::Fixture,
};

const WINDOW: (f32, f32) = (1280.0, 800.0);
/// Deadline for a stand-in's process start.
const PATIENCE: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(10);

/// Runs palette action `id` on the root; true when the root owns it.
fn run(driver: &mut Driver, root: &Entity<RootView>, id: &str) -> bool {
    let ran = driver
        .cx
        .update_window(driver.window, |_, window, cx| {
            root.update(cx, |r, cx| r.run_action(id, window, cx))
        })
        .unwrap_or_else(|e| panic!("run_action {id}: {e:#}"));
    driver.capture();
    ran
}

fn info(app: &mut App, id: &str) -> Option<TerminalInfo> {
    app.read(|r, _| r.terminals().iter().find(|t| t.id.as_str() == id).cloned())
}

fn active(app: &mut App) -> String {
    app.read(|r, _| r.active_tab().map(str::to_owned))
        .expect("a visible tab")
}

fn tabs(app: &mut App) -> Vec<String> {
    app.read(|r, cx| r.tab_ids(cx))
}

/// The open text step's field text.
fn prompt_text(app: &mut App) -> Option<String> {
    app.read(|r, cx| {
        r.palette()
            .map(|p| p.read(cx).palette())
            .filter(|p| p.mode().path().is_some())
            .map(|p| p.query().to_owned())
    })
}

/// AC-TABS-23 through the root: `tab.rename` opens the text step over the visible tab's title, selected; typing
/// replaces it and Enter sends the title the daemon then lists; an empty name keeps the step open.
#[test]
fn ac_tabs_23_rename_through_the_root() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo ready", "ready");
    let id = active(&mut app);
    let title = info(&mut app, &id).expect("listed").title;
    let root = app.root.clone();
    assert!(run(&mut app.driver, &root, "tab.rename"));
    assert_eq!(prompt_text(&mut app), Some(title), "the current title is the query");
    assert!(app.driver.capture().has_id("palette.query.path"));
    app.driver.type_text("build");
    assert_eq!(
        prompt_text(&mut app).as_deref(),
        Some("build"),
        "the query was selected"
    );
    app.driver.keys("enter");
    assert_eq!(prompt_text(&mut app), None, "Enter closes the step");
    app.wait("the daemon's renamed tab", |a| {
        info(a, &id).is_some_and(|t| t.title == "build")
    });
    assert_eq!(app.read(|r, cx| r.tab_ids(cx)), std::slice::from_ref(&id));

    assert!(run(&mut app.driver, &root, "tab.rename"));
    assert_eq!(
        prompt_text(&mut app).as_deref(),
        Some("build"),
        "the step reopens over the new title"
    );
    app.driver.keys("backspace");
    assert_eq!(
        prompt_text(&mut app).as_deref(),
        Some(""),
        "the selected title is deleted"
    );
    app.driver.keys("enter");
    assert_eq!(
        prompt_text(&mut app).as_deref(),
        Some(""),
        "an empty name sends nothing"
    );
    app.driver.keys("escape");
    assert_eq!(prompt_text(&mut app), None);
    assert_eq!(info(&mut app, &id).map(|t| t.title).as_deref(), Some("build"));
}

/// Quick launch (AC-TABS-25, user decision 2026-12-14) against a real core: `Ctrl+Shift+1` opens a shell tab with
/// no palette step, as written and as it arrives on US (`Ctrl+!`) and French (`Ctrl+1`) layouts.
#[test]
fn ac_tabs_25_ctrl_shift_1_opens_a_shell() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_by_and_run("ctrl-shift-1", "echo one", "one");
    assert!(app.read(|r, _| r.palette().is_none()), "no palette step");
    let root = app.root.clone();
    for (key, run, marker) in [('!', "echo two", "two"), ('1', "echo three", "three")] {
        let layout = KeyLayout::new([('1', Chord::ctrl(Key::Char(key)))]);
        let set = |cx: &mut gpui::App| root.update(cx, |r, cx| r.set_key_layout(layout, cx));
        app.driver.cx.update(set);
        app.new_tab_by_and_run(&format!("ctrl-{key}"), run, marker);
    }
    assert_eq!(tabs(&mut app).len(), 3);
}

/// AC-TABS-24 through the root: Move tab right at the last tab does nothing; Move tab left moves the visible tab,
/// the order stays through later upserts and the daemon keeps it for the next app.
#[test]
fn ac_tabs_24_move_through_the_root() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    let first = active(&mut app);
    app.new_tab_and_run("echo two", "two");
    let second = active(&mut app);
    let root = app.root.clone();
    assert_eq!(tabs(&mut app), [first.clone(), second.clone()]);
    assert!(run(&mut app.driver, &root, "tab.move_right"));
    assert_eq!(tabs(&mut app), [first.clone(), second.clone()], "the last tab stays");
    assert!(run(&mut app.driver, &root, "tab.move_left"));
    let moved = [second.clone(), first];
    assert_eq!(tabs(&mut app), moved);
    let listed = |a: &mut App| -> Vec<String> {
        a.read(|r, _| r.terminals().iter().map(|t| t.id.as_str().to_owned()).collect())
    };
    assert_eq!(
        listed(&mut app),
        moved.to_vec(),
        "the environment's list follows the strip"
    );
    // An upsert rebuilds the strip from that list: the order holds.
    assert!(run(&mut app.driver, &root, "tab.rename"));
    app.driver.type_text("moved").keys("enter");
    app.wait("the renamed tab", |a| {
        info(a, &second).is_some_and(|t| t.title == "moved")
    });
    assert_eq!(tabs(&mut app), moved);
    // The order lives in the daemon.
    let mut next = App::open(&home);
    next.connected(&mut home);
    next.wait("both tabs", |a| tabs(a).len() == 2);
    assert_eq!(tabs(&mut next), moved);
}

/// What [`type_on_new_tab`] saw when it typed: the visible tab and whether it held input.
type Typed = Rc<RefCell<Option<(String, bool)>>>;

/// Types `command` and Enter from the root's notify that first shows a visible tab `shows` accepts (not one of
/// `before`) with its view: within the effect cycle that opened it, so the keys always precede whatever the core
/// answers next (the terminal, its attach, its paint).
fn type_on_new_tab(app: &mut App, command: &'static str, shows: fn(&str) -> bool) -> (Typed, gpui::Subscription) {
    let root = app.root.clone();
    let window = app.driver.window;
    let before = tabs(app);
    let typed: Typed = Rc::default();
    let seen = typed.clone();
    let subscription = app.driver.cx.update(|cx| {
        cx.observe(&root, move |root, cx| {
            if seen.borrow().is_some() {
                return;
            }
            let r = root.read(cx);
            let Some((id, view)) = r
                .active_tab()
                .filter(|id| shows(id) && !before.iter().any(|b| b == id))
                .and_then(|id| Some((id.to_owned(), r.terminal_view(id)?)))
            else {
                return;
            };
            *seen.borrow_mut() = Some((id, view.read(cx).input_held()));
            cx.defer(move |cx| {
                let keys = command.chars().map(|c| match c {
                    ' ' => "space".to_owned(),
                    c => format!("{c}->{c}"),
                });
                let _ = window.update(cx, |_, window, cx| {
                    for key in keys.chain(["enter".to_owned()]) {
                        let stroke = gpui::Keystroke::parse_with_os(&key, gpui::OperatingSystem::Linux)
                            .map_err(|e| e.to_string());
                        match stroke {
                            Ok(stroke) => {
                                window.dispatch_keystroke(stroke, cx);
                            }
                            Err(e) => panic!("{key}: {e}"),
                        }
                    }
                });
            });
        })
    });
    (typed, subscription)
}

/// The mirror text of tab `id`.
fn text_of(app: &mut App, id: &str) -> String {
    app.read(|r, cx| r.terminal_view(id).and_then(|v| v.read(cx).text(200).ok()))
        .unwrap_or_default()
}

/// AC-PROTO-23 for a new tab: keys typed the moment `tab.new`'s tab shows, while its attach is still on its way,
/// wait for the attach's paint and then all arrive, in order.
#[test]
fn keys_typed_before_a_new_tabs_attach_all_arrive() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.in_project();
    let root = app.root.clone();
    let (typed, _typist) = type_on_new_tab(&mut app, "echo early-bird", |_| true);
    assert!(run(&mut app.driver, &root, "tab.new"));
    app.wait("the new tab's output", |a| {
        a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == "early-bird"))
    });
    let typed = typed.borrow().clone();
    assert!(
        typed.is_some_and(|(_, held)| held),
        "the keys were typed before the paint"
    );
}

/// `Ctrl+Shift+T`, then `command` and Enter: each key one platform event (its effects applied, as between two key
/// presses), with no frame drawn and nothing from the core handled in between, so every key precedes
/// `terminal.new`'s answer.
fn chord_then_command(app: &mut App, command: &str) {
    let keys = std::iter::once("ctrl-shift-t".to_owned())
        .chain(command.chars().map(|c| match c {
            ' ' => "space".to_owned(),
            c => format!("{c}->{c}"),
        }))
        .chain(["enter".to_owned()]);
    let window = app.driver.window;
    for key in keys {
        let stroke =
            gpui::Keystroke::parse_with_os(&key, gpui::OperatingSystem::Linux).unwrap_or_else(|e| panic!("{key}: {e}"));
        app.driver
            .cx
            .update_window(window, |_, window, cx| {
                window.dispatch_keystroke(stroke, cx);
            })
            .unwrap_or_else(|e| panic!("dispatch {key}: {e:#}"));
    }
}

/// Runs `echo marker` in tab `id` (shown first) and returns its mirror text once `marker` shows: a shell takes its
/// input in order, so anything typed into it before shows above.
fn marker_text(app: &mut App, id: &str) -> String {
    let id = id.to_owned();
    app.wait("the tab", |a| a.read(|r, _| r.active_tab() == Some(id.as_str())));
    app.driver.type_text("echo marker").keys("enter");
    app.wait("the marker", |a| text_of(a, &id).lines().any(|l| l.trim() == "marker"));
    text_of(app, &id)
}

/// Text the platform's input handler delivers right after a tab switch, before a frame draws the newly shown tab
/// (AltGr, compose and IME commits, pastes): the handler is still the previous tab's view, which passes the text to
/// the focused tab instead of typing it into the program left behind.
#[test]
fn text_from_the_previous_tabs_input_handler_reaches_the_switched_to_tab() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo first", "first");
    let first = active(&mut app);
    app.new_tab_and_run("echo second", "second");
    let second = active(&mut app);
    let stale = app
        .read(|r, _| r.terminal_view(&second))
        .expect("the second tab's view");
    let (root, window) = (app.root.clone(), app.driver.window);
    // The switch and the text in consecutive events, no frame in between: the last frame's input handler is the
    // second tab's.
    app.driver
        .cx
        .update_window(window, |_, window, cx| {
            root.update(cx, |r, cx| r.run_action("tab.prev", window, cx))
        })
        .unwrap_or_else(|e| panic!("tab.prev: {e:#}"));
    app.driver
        .cx
        .update_window(window, |_, window, cx| {
            stale.update(cx, |v, cx| {
                gpui::EntityInputHandler::replace_text_in_range(v, None, "echo via-ime", window, cx)
            })
        })
        .unwrap_or_else(|e| panic!("text input: {e:#}"));
    assert_eq!(active(&mut app), first);
    app.driver.keys("enter");
    app.wait("the text in the switched-to tab", |a| {
        text_of(a, &first).lines().any(|l| l.trim() == "via-ime")
    });
    let root = app.root.clone();
    assert!(run(&mut app.driver, &root, "tab.next"));
    let text = marker_text(&mut app, &second);
    assert!(!text.contains("via-ime"), "text reached the tab left behind: {text:?}");
}

/// A `terminal.new` the core refuses (the configured shell does not exist): the keys typed into the pending tab
/// are dropped with it, never sent to the tab shown before, which shows again.
#[test]
fn keys_held_for_a_tab_that_never_starts_are_dropped() {
    let mut home = Home::new();
    let fs = MemFs::default();
    fs.put("");
    let mut app = App::open_with_config(&home, Some(config(&fs, Vec::new())));
    app.connected(&mut home);
    app.new_tab_and_run("echo in", "in");
    let previous = active(&mut app);
    // From now on the core starts a shell that is not there: `core.settings` goes out before the `terminal.new`
    // on the same link, so the core refuses it.
    let missing = home.root.join("no-such-shell");
    let missing = missing.to_string_lossy().replace('\\', "\\\\");
    fs.put(&format!("[shell]\nunix = \"{missing}\"\nwindows = \"{missing}.exe\"\n"));
    let root = app.root.clone();
    assert!(run(&mut app.driver, &root, "config.reload"));
    chord_then_command(&mut app, "echo lost-keys");
    let typed_into = app.read(|r, _| r.active_tab().map(str::to_owned));
    assert!(
        typed_into.as_deref().is_some_and(|id| id.starts_with("pending:")),
        "the keys went to the pending tab: {typed_into:?}"
    );
    app.wait("the refused tab gone", |a| tabs(a) == [previous.clone()]);
    let text = marker_text(&mut app, &previous);
    assert!(
        !text.contains("lost-keys"),
        "held keys reached the previous tab: {text:?}"
    );
}

/// Keys typed right after `Ctrl+Shift+T`, before `terminal.new` answered, go to the new tab (shown and focused at
/// once as a pending tab) and never to the previous tab's program.
#[test]
fn keys_typed_right_after_the_new_tab_chord_reach_only_the_new_tab() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo first", "first");
    let previous = active(&mut app);
    chord_then_command(&mut app, "echo second-tab");
    let typed_into = app.read(|r, _| r.active_tab().map(str::to_owned));
    assert!(
        typed_into.as_deref().is_some_and(|id| id.starts_with("pending:")),
        "the keys went to the pending tab: {typed_into:?}"
    );
    app.wait("the new tab's output", |a| {
        a.read(|r, _| {
            r.active_tab()
                .is_some_and(|id| id != previous && !id.starts_with("pending:"))
        }) && a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == "second-tab"))
    });
    assert_eq!(tabs(&mut app).len(), 2);
    // The previous tab's shell takes input in order: once a later command's output shows, anything typed into it
    // before would show above it.
    let root = app.root.clone();
    assert!(run(&mut app.driver, &root, "tab.prev"));
    assert_eq!(active(&mut app), previous);
    app.driver.type_text("echo marker").keys("enter");
    app.wait("the previous tab's marker", |a| {
        text_of(a, &previous).lines().any(|l| l.trim() == "marker")
    });
    let text = text_of(&mut app, &previous);
    assert!(!text.contains("second-tab"), "keys reached the previous tab: {text:?}");
}

/// AC-STATE-16 through the root: exit 1 keeps the tab with `Exited with code N`, Restart and Close tab; Restart
/// replaces it with a new shell, Close tab closes it, and exit 0 closes the tab by itself.
#[test]
fn ac_state_16_exited_tab_restart_and_close() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    let exit = |app: &mut App, command: &str, code: i32| {
        app.new_tab_and_run("echo up", "up");
        let id = active(app);
        app.driver.type_text(command).keys("enter");
        app.wait(&format!("exit {code}"), |a| {
            info(a, &id).is_some_and(|t| !t.running && t.exit_code == Some(code))
        });
        id
    };
    let exited = exit(&mut app, "exit 1", 1);
    let shot = app.driver.capture();
    assert!(shot.has_id("term.exited"));
    assert!(shot.has_id("term.exited.action:Restart") && shot.has_id("term.exited.action:Close tab"));
    shot.assert_vertical_order(&["term.exited", "term.exited.action:Restart"]);
    assert_eq!(tabs(&mut app), std::slice::from_ref(&exited), "the tab stays");

    app.driver.click("term.exited.action:Restart");
    app.wait("the restarted shell", |a| {
        let ids = tabs(a);
        ids.len() == 1 && ids[0] != exited && a.read(|r, _| r.active_tab() == Some(ids[0].as_str()))
    });
    let restarted = active(&mut app);
    assert!(info(&mut app, &restarted).is_some_and(|t| t.running));
    assert!(
        !app.driver.capture().has_id("term.exited"),
        "a running tab has no exited bar"
    );

    app.driver.type_text("exit 3").keys("enter");
    app.wait("exit 3", |a| {
        info(a, &restarted).is_some_and(|t| t.exit_code == Some(3))
    });
    app.driver.capture();
    app.driver.click("term.exited.action:Close tab");
    app.wait("the closed tab", |a| tabs(a).is_empty());

    app.new_tab_and_run("echo up", "up");
    let clean = active(&mut app);
    app.driver.type_text("exit").keys("enter");
    app.wait("exit 0 closing the tab", |a| {
        info(a, &clean).is_none() && tabs(a).is_empty()
    });
}

/// M1.U22 through the root: a tab started in a project stays in it after `cd /tmp` (OSC 7 moves its cwd only).
#[test]
fn m1_u22_tab_keeps_its_project_after_cd() {
    let mut home = Home::new();
    let project = home.root.join("fakehome").join("app");
    std::fs::create_dir_all(&project).expect("project dir");
    let mut app = App::open(&home);
    app.connected(&mut home);
    let root = app.root.clone();
    assert!(run(&mut app.driver, &root, "project.add"));
    app.driver.type_text(&project.to_string_lossy()).keys("enter");
    app.wait("the project", |a| {
        a.read(|r, cx| r.projects().read(cx).tree().selected().is_some())
    });
    app.new_tab_and_run("echo in", "in");
    let id = active(&mut app);
    // Unix: `/bin/sh` has no integration, so the report is printed by hand. Windows: PowerShell's integration
    // reports the new location itself (OSC 9;9).
    #[cfg(unix)]
    let (command, elsewhere) = (
        r"cd /tmp && printf '\033]7;file://localhost/tmp\007'".to_owned(),
        "/tmp".to_owned(),
    );
    #[cfg(windows)]
    let (command, elsewhere) = {
        let dir = home.root.join("elsewhere");
        std::fs::create_dir_all(&dir).expect("elsewhere");
        (format!("cd '{}'", dir.display()), dir.display().to_string())
    };
    app.driver.type_text(&command).keys("enter");
    app.wait("the cwd report", |a| info(a, &id).is_some_and(|t| t.cwd == elsewhere));
    app.driver.capture();
    assert_eq!(tabs(&mut app), [id], "the tab stays in its project");
}

/// `config.toml` in memory with a settable mtime.
#[derive(Clone, Default)]
struct MemFs(Rc<RefCell<(u64, String)>>);

impl MemFs {
    fn put(&self, text: &str) {
        let mut file = self.0.borrow_mut();
        file.0 += 1;
        file.1 = text.to_owned();
    }
}

impl ConfigFs for MemFs {
    fn mtime(&self, _: &Path) -> io::Result<Stamp> {
        Ok(Some(SystemTime::UNIX_EPOCH + Duration::from_secs(self.0.borrow().0)))
    }

    fn read(&self, _: &Path) -> io::Result<Option<String>> {
        Ok(Some(self.0.borrow().1.clone()))
    }

    fn create_new(&self, _: &Path, _: &str) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::AlreadyExists))
    }
}

/// A root in a headless window with `config` as the app's [`AppConfig`].
fn open_root(scenario: &str, config: AppConfig) -> (Driver, Entity<RootView>) {
    let backend = Backend::selected();
    let (mut cx, missing) = new_context(backend);
    let notifies = Rc::new(Cell::new(0));
    let slot = Rc::new(RefCell::new(None));
    let built = slot.clone();
    let window = Driver::open_view(&mut cx, WINDOW, notifies.clone(), move |window, cx| {
        cx.set_global(config);
        let root = cx.new(|cx| {
            let mut root = RootView::new(UiState::default(), None, window, cx);
            root.show_layout(cx);
            root
        });
        *built.borrow_mut() = Some(root.clone());
        root
    });
    let root = slot.borrow_mut().take().expect("root view built");
    let fixture = Fixture {
        id: scenario.into(),
        available: "M1".into(),
        base: None,
        scene: "app-root".into(),
        size: Some([WINDOW.0, WINDOW.1]),
        scales: vec![1.0],
        clock: String::new(),
        step: Vec::new(),
    };
    let driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, WINDOW, missing, notifies);
    (driver, root)
}

fn config(fs: &MemFs, distros: Vec<Distro>) -> AppConfig {
    AppConfig::new(
        Box::new(fs.clone()),
        ConfigPaths::new(Path::new("/cfg"), Path::new("/state")),
        distros,
    )
}

/// A `core connect` stand-in that never answers (the attempt stays `Starting`); with `marker`, it creates that
/// file first, so a test sees whether the app ever started it.
fn silent(label: &str, marker: Option<&Path>) -> Launch {
    #[cfg(unix)]
    let (program, args) = {
        let mut args = vec!["-c".into(), r#"[ -n "$0" ] && touch "$0"; exec cat >/dev/null"#.into()];
        args.push(marker.map_or_else(Default::default, |m| m.as_os_str().to_owned()));
        ("/bin/sh", args)
    };
    // `cmd /c` takes the rest of its line as one command; `more > nul` swallows stdin until EOF.
    #[cfg(windows)]
    let (program, args) = {
        let touch = marker
            .map(|m| format!("type nul > {} & ", m.display()))
            .unwrap_or_default();
        (
            "cmd",
            vec!["/d".into(), "/c".into(), format!("{touch}more > nul").into()],
        )
    };
    Launch {
        label: label.into(),
        program: program.into(),
        args,
        env: Vec::new(),
        clear_env: false,
        deploy: None,
    }
}

fn palette_titles(driver: &mut Driver, root: &Entity<RootView>) -> Vec<String> {
    driver.cx.update(|cx| {
        root.read(cx)
            .palette()
            .map(|view| {
                let p = view.read(cx).palette();
                p.results()
                    .iter()
                    .map(|r| p.items()[r.index].title.to_string())
                    .collect()
            })
            .unwrap_or_default()
    })
}

fn selected_env(driver: &mut Driver, root: &Entity<RootView>) -> Option<(String, EnvState)> {
    driver.cx.update(|cx| {
        root.read(cx)
            .rail_envs(cx)
            .into_iter()
            .find(|e| e.selected)
            .map(|e| (e.id, e.state))
    })
}

/// AC-STATE-06, AC-STATE-07 and the chooser through the root: the palette lists the rail's environments (the
/// discovered distros); choosing the stopped Arch selects it without starting it and the panel shows its notice;
/// the notice's action asks first, and only the confirmation starts Arch's core, which shows `Starting Arch`.
#[test]
fn ac_state_06_07_stopped_distro_notice_through_the_root() {
    case(
        "ac_state_06_07_stopped_distro_notice_through_the_root",
        Some("AC-STATE-06"),
        "s-wsl-stopped",
        "interact",
        || {
            let dir = crate::harness::test_home(true);
            let marker: PathBuf = dir.join("arch-started");
            let fs = MemFs::default();
            fs.put("");
            let distros = vec![
                Distro {
                    name: "Ubuntu".into(),
                    state: EnvState::Connected,
                    guid: None,
                },
                Distro {
                    name: "Arch".into(),
                    state: EnvState::Stopped,
                    guid: None,
                },
            ];
            let (mut driver, root) = open_root("s-wsl-stopped", config(&fs, distros));
            let envs = vec![
                EnvSpec {
                    id: "native".into(),
                    name: NativeOs::CURRENT.name().into(),
                    launch: Some(silent("native", None)),
                },
                EnvSpec {
                    id: "wsl:Arch".into(),
                    name: "Arch".into(),
                    launch: Some(silent("Arch", Some(&marker))),
                },
            ];
            driver
                .cx
                .update_window(driver.window, |_, window, cx| {
                    root.update(cx, |r, cx| r.connect(envs, Settings::default(), window, cx))
                })
                .unwrap_or_else(|e| panic!("connect: {e:#}"));
            driver.capture();

            driver.keys("ctrl-shift-p");
            driver.type_text("Environment");
            let native = format!("Environment: {}", NativeOs::CURRENT.name());
            assert_eq!(
                palette_titles(&mut driver, &root),
                [native.as_str(), "Environment: Ubuntu", "Environment: Arch"]
            );
            driver.keys("escape");
            driver.keys("ctrl-shift-p");
            driver.type_text("Environment: Arch");
            driver.keys("enter");
            assert_eq!(
                selected_env(&mut driver, &root),
                Some(("wsl:Arch".into(), EnvState::Stopped))
            );
            let shot = driver.capture();
            assert!(shot.has_id("panel.notice:stopped") && shot.has_id("panel.notice.action:stopped"));
            assert!(!marker.exists(), "selecting a stopped distro never starts it");

            driver.click("panel.notice.action:stopped");
            let mode = driver
                .cx
                .update(|cx| root.read(cx).palette().map(|p| p.read(cx).palette().mode().clone()));
            assert!(matches!(mode, Some(Mode::Confirm { .. })), "{mode:?}");
            assert_eq!(palette_titles(&mut driver, &root), ["Start Arch", "Cancel"]);
            assert!(!marker.exists(), "the action only asks");
            driver.keys("escape");
            assert!(driver.cx.update(|cx| root.read(cx).palette().is_none()));
            assert!(!marker.exists(), "Escape starts nothing");

            driver.click("panel.notice.action:stopped");
            driver.keys("enter");
            let start = Instant::now();
            while !marker.exists() {
                assert!(start.elapsed() < PATIENCE, "the confirmed start never connected Arch");
                std::thread::sleep(POLL);
            }
            assert_eq!(driver.cx.update(|cx| root.read(cx).phase()), Some(Phase::Starting));
            assert_eq!(
                selected_env(&mut driver, &root),
                Some(("wsl:Arch".into(), EnvState::Starting))
            );
            let shot = driver.capture();
            assert!(shot.has_id("panel.notice:starting") && shot.has_id("panel.notice.line:starting"));
            assert!(!shot.has_id("panel.notice.action:starting") && !shot.has_id("panel.notice:stopped"));
            let _ = std::fs::remove_dir_all(&dir);
        },
    );
}

/// `Ctrl+Shift+<key>`.
fn chord(key: &str) -> Chord {
    let key = Key::parse(key).expect("key");
    Chord {
        ctrl: true,
        shift: true,
        alt: false,
        key,
    }
}

fn chord_of(driver: &mut Driver, root: &Entity<RootView>, title: &str) -> Option<Option<Chord>> {
    driver.cx.update(|cx| {
        let view = root.read(cx).palette()?;
        let p = view.read(cx).palette();
        p.items().iter().find(|i| i.title == title).map(|i| i.chord)
    })
}

fn panel_visible(driver: &mut Driver, root: &Entity<RootView>) -> bool {
    driver.cx.update(|cx| root.read(cx).ui_state().panel.visible)
}

/// AC-TYPE-10, AC-STATE-26 through the root: `[terminal] font_size` and `line_height` set the terminal cell at
/// start (8 × 17 at the defaults) and a reload applies new values without a restart (`s-line-height`: 1.2 → 20 px).
#[test]
fn ac_type_10_terminal_font_follows_config_and_reload() {
    case(
        "ac_type_10_terminal_font_follows_config_and_reload",
        Some("AC-TYPE-10"),
        "s-line-height",
        "interact",
        || {
            let fs = MemFs::default();
            fs.put("");
            let (mut driver, root) = open_root("s-line-height", config(&fs, Vec::new()));
            let cell = |driver: &mut Driver| driver.cx.update(|cx| root.read(cx).terminal_cell());
            assert_eq!(cell(&mut driver), Some((8, 17)));
            fs.put("[terminal]\nline_height = 1.2\n");
            assert!(run(&mut driver, &root, "config.reload"));
            assert_eq!(cell(&mut driver), Some((8, 20)));
            fs.put("[terminal]\nfont_size = 16\nline_height = 9.0\n");
            assert!(run(&mut driver, &root, "config.reload"));
            assert_eq!(
                cell(&mut driver),
                Some((10, 42)),
                "16 px: 21 px natural, × 2.0 (clamped)"
            );
            fs.put("[terminal]\nline_height = nan\n");
            assert!(run(&mut driver, &root, "config.reload"));
            assert_eq!(
                cell(&mut driver),
                Some((10, 42)),
                "an invalid file keeps the previous font"
            );
        },
    );
}

/// AC-PAL-07, AC-STATE-26 through the root: `[keys]` binds `sidebar.toggle` to `Ctrl+Shift+Y` and unbinds
/// `worktree.next`; the palette shows that, the chord runs the action, and `config.reload` applies a new binding.
#[test]
fn ac_pal_07_keys_bind_and_reload_through_the_root() {
    case(
        "ac_pal_07_keys_bind_and_reload_through_the_root",
        Some("AC-PAL-07"),
        "s-palette-empty",
        "interact",
        || {
            let fs = MemFs::default();
            fs.put("[keys]\n\"sidebar.toggle\" = \"Ctrl+Shift+Y\"\n\"worktree.next\" = \"none\"\n");
            let (mut driver, root) = open_root("s-palette-empty", config(&fs, Vec::new()));
            driver.keys("ctrl-shift-p");
            assert_eq!(chord_of(&mut driver, &root, "Toggle panel"), Some(Some(chord("y"))));
            assert_eq!(chord_of(&mut driver, &root, "Next worktree"), Some(None));
            driver.keys("escape");
            let shown = panel_visible(&mut driver, &root);
            driver.keys("ctrl-shift-y");
            assert_eq!(
                panel_visible(&mut driver, &root),
                !shown,
                "the bound chord runs the action"
            );

            fs.put("[keys]\n\"sidebar.toggle\" = \"Ctrl+Shift+U\"\n");
            assert!(run(&mut driver, &root, "config.reload"));
            driver.keys("ctrl-shift-y");
            assert_eq!(panel_visible(&mut driver, &root), !shown, "the old chord is gone");
            driver.keys("ctrl-shift-u");
            assert_eq!(panel_visible(&mut driver, &root), shown, "the reloaded chord runs it");
            driver.keys("ctrl-shift-p");
            assert_eq!(chord_of(&mut driver, &root, "Toggle panel"), Some(Some(chord("u"))));
            assert!(
                chord_of(&mut driver, &root, "Next worktree").is_some_and(|c| c.is_some()),
                "default again"
            );
        },
    );
}

/// Closing the visible tab shows the tab that took its place (its right neighbour), else the left one, not the
/// first tab.
#[test]
fn closing_a_tab_selects_its_neighbour_through_the_root() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    for (command, marker) in [("echo one", "one"), ("echo two", "two"), ("echo three", "three")] {
        app.new_tab_and_run(command, marker);
    }
    let ids = tabs(&mut app);
    assert_eq!(ids.len(), 3);
    app.driver.click(&format!("tabs.tab:{}", ids[1]));
    app.wait("the middle tab visible", |a| active(a) == ids[1]);
    app.driver.keys("ctrl-shift-w");
    app.wait("the middle tab closed", |a| tabs(a).len() == 2);
    assert_eq!(active(&mut app), ids[2], "the right neighbour takes its place");
    app.driver.keys("ctrl-shift-w");
    app.wait("the last tab closed", |a| tabs(a).len() == 1);
    assert_eq!(active(&mut app), ids[0], "no right neighbour: the left one");
}
