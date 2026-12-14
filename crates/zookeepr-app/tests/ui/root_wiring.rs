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
use zookeepr_app::vm::keymap::{Chord, Key};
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
    app.read(|r, cx| r.prompt().map(|p| p.read(cx).prompt().text().to_owned()))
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
        a.read(|r, cx| r.projects().read(cx).list().selected().is_some())
    });
    app.new_tab_and_run("echo in", "in");
    let id = active(&mut app);
    app.driver
        .type_text(r"cd /tmp && printf '\033]7;file://localhost/tmp\007'")
        .keys("enter");
    app.wait("the cwd report", |a| info(a, &id).is_some_and(|t| t.cwd == "/tmp"));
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
    let mut args = vec!["-c".into(), r#"[ -n "$0" ] && touch "$0"; exec cat >/dev/null"#.into()];
    args.push(marker.map_or_else(Default::default, |m| m.as_os_str().to_owned()));
    Launch {
        label: label.into(),
        program: "/bin/sh".into(),
        args,
        env: Vec::new(),
        clear_env: false,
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
            let dir = std::env::temp_dir().join(format!("zkroot-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("temp dir");
            let marker: PathBuf = dir.join("arch-started");
            let _ = std::fs::remove_file(&marker);
            let fs = MemFs::default();
            fs.put("");
            let distros = vec![
                Distro {
                    name: "Ubuntu".into(),
                    state: EnvState::Connected,
                },
                Distro {
                    name: "Arch".into(),
                    state: EnvState::Stopped,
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

/// AC-PAL-07, AC-STATE-26 through the root: `[keys]` binds `sidebar.toggle` to `Ctrl+Shift+Y` and unbinds
/// `tab.new`; the palette shows that, the chord runs the action, and `config.reload` applies a new binding.
#[test]
fn ac_pal_07_keys_bind_and_reload_through_the_root() {
    case(
        "ac_pal_07_keys_bind_and_reload_through_the_root",
        Some("AC-PAL-07"),
        "s-palette-empty",
        "interact",
        || {
            let fs = MemFs::default();
            fs.put("[keys]\n\"sidebar.toggle\" = \"Ctrl+Shift+Y\"\n\"tab.new\" = \"none\"\n");
            let (mut driver, root) = open_root("s-palette-empty", config(&fs, Vec::new()));
            driver.keys("ctrl-shift-p");
            assert_eq!(chord_of(&mut driver, &root, "Toggle panel"), Some(Some(chord("y"))));
            assert_eq!(chord_of(&mut driver, &root, "New tab…"), Some(None));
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
                chord_of(&mut driver, &root, "New tab…").is_some_and(|c| c.is_some()),
                "default again"
            );
        },
    );
}
