//! M1.U17 environment chooser and stopped-distro row through the harness (TEST-PLAN §3.4, §11): a host plays the
//! root over the real palette and the notice row, with a fake platform that records everything the app would do
//! to an environment (`s-wsl-stopped`, `s-env-starting`).
//! AC-STATE-06, AC-STATE-07, AC-PAL-13 (start prompt is a palette step), AC-PAL-18 (start confirmation part).
//! The decisions and the gate are unit tests in `src/vm/env_chooser.rs`; the source audit is `fast_env_audit`.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div, px,
};
use zookeepr_app::{
    ui::{
        actions::{self, chord_from_keystroke},
        env_chooser::notice_row,
        palette::PaletteView,
        test_ids::ui_id,
        text_input::bind_keys,
        theme,
    },
    vm::{
        env_chooser::{self, Chooser, Command, EnvOp, StartPrompt},
        keymap::{Focus, Keymap, Route, dispatch},
        palette::{Mode, Outcome, Palette},
        rail::{Distro, EnvButton, EnvState, NativeOs, RailInput, RailModel},
    },
};

use crate::harness::{
    Backend, case,
    render::{Driver, new_context},
    scenario::Fixture,
};

const WINDOW: (f32, f32) = (1280.0, 800.0);

/// What the fake platform saw. For a stopped distro only a boot after its confirmation may ever be recorded: a
/// `wsl.exe` run or a UNC read would be a failure of the audit, so the log has no variant for them and a stopped
/// distro's log stays empty until the confirmation.
#[derive(Clone, Debug, PartialEq)]
enum Platform {
    StartDistro(String),
    CoreRequest(String),
}

struct Host {
    keymap: Keymap,
    envs: Vec<EnvButton>,
    selected: String,
    terminal: FocusHandle,
    notice_focus: FocusHandle,
    palette: Option<Entity<PaletteView>>,
    chooser: Option<Chooser>,
    prompt: Option<StartPrompt>,
    platform: Vec<Platform>,
}

fn rail(selected: &str, arch: EnvState) -> Vec<EnvButton> {
    RailModel::build(&RailInput {
        looks: Default::default(),
        native: Some(EnvState::Connected),
        host: NativeOs::Windows,
        distros: vec![
            Distro {
                name: "Ubuntu".into(),
                state: EnvState::Connected,
                guid: None,
            },
            Distro {
                name: "Arch".into(),
                state: arch,
                guid: None,
            },
            Distro {
                name: "docker-desktop".into(),
                state: EnvState::Stopped,
                guid: None,
            },
        ],
        servers: Vec::new(),
        add_server: false,
        hidden: Vec::new(),
        order: Vec::new(),
        selected: Some(selected.into()),
        blocked: Default::default(),
        done: Default::default(),
        notes: Default::default(),
        usage: Vec::new(),
        search: None,
        update: None,
        errors: 0,
    })
    .envs
}

impl Host {
    fn state_of(&self, env_id: &str) -> Option<EnvState> {
        self.envs.iter().find(|e| e.id == env_id).map(|e| e.state)
    }

    fn open_palette(&mut self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| PaletteView::new(palette, cx));
        window.focus(&view.focus_handle(cx), cx);
        self.palette = Some(view);
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.chooser = None;
        self.prompt = None;
        window.focus(&self.terminal, cx);
        cx.notify();
    }

    /// Selecting shows the cached tree and the notice; it asks the gate for nothing but the cache.
    fn select(&mut self, env_id: &str) {
        let Some(state) = self.state_of(env_id) else { return };
        match env_chooser::content(state) {
            env_chooser::Content::Live => {
                assert!(env_chooser::allows(state, EnvOp::Request, false));
                self.platform.push(Platform::CoreRequest(env_id.to_string()));
            }
            env_chooser::Content::Cached => assert!(env_chooser::allows(state, EnvOp::CachedTree, false)),
        }
        self.selected = env_id.to_string();
        for env in &mut self.envs {
            env.selected = env.id == env_id;
        }
    }

    /// The notice action: opens the palette confirmation, never the start itself.
    fn ask_to_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected.clone();
        if let Some((palette, prompt)) = env_chooser::start_confirmation(&self.envs, &selected) {
            self.prompt = Some(prompt);
            self.open_palette(palette, window, cx);
        }
    }

    fn start(&mut self, env_id: &str) {
        let Some(state) = self.state_of(env_id) else { return };
        if !env_chooser::allows(state, EnvOp::Start, true) {
            return;
        }
        self.platform.push(Platform::StartDistro(env_id.to_string()));
        for env in &mut self.envs {
            if env.id == env_id {
                env.state = EnvState::Starting;
            }
        }
    }

    fn run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let command = self
            .chooser
            .as_ref()
            .and_then(|c| c.resolve(id))
            .or_else(|| self.prompt.as_ref().and_then(|p| p.resolve(id)));
        match command {
            Some(Command::Select(env)) => self.select(&env),
            Some(Command::Start(env)) => self.start(&env),
            None if id == actions::PALETTE_OPEN => {
                let chooser = Chooser::new(&self.envs);
                let items = actions::command_items_with_envs(&self.keymap, &chooser, &|_| true);
                self.chooser = Some(chooser);
                self.open_palette(Palette::open(Mode::Commands, items), window, cx);
            }
            None => {}
        }
        cx.notify();
    }

    fn on_key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chord) = chord_from_keystroke(&event.keystroke) else {
            return;
        };
        match dispatch(&self.keymap, self.palette.is_some(), Focus::Terminal, chord) {
            Route::Palette(key) => {
                let Some(view) = self.palette.clone() else { return };
                match view.update(cx, |view, cx| view.handle_key(key, window, cx)) {
                    Outcome::Close => self.close_palette(window, cx),
                    Outcome::Run(id) => {
                        self.palette = None;
                        window.focus(&self.terminal, cx);
                        self.run(&id, window, cx);
                        self.chooser = None;
                        self.prompt = None;
                    }
                    _ => {}
                }
            }
            Route::Global(id) => self.run(id, window, cx),
            // The terminal and the notice action get their keys as in production.
            Route::Terminal | Route::PaletteQuery | Route::Field | Route::List(_) | Route::Ignore => return,
        }
        cx.stop_propagation();
    }
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let host = cx.entity().downgrade();
        let notice = env_chooser::notice(
            &self.selected,
            "",
            self.state_of(&self.selected).unwrap_or(EnvState::Connected),
        );
        let panel = div()
            .w(px(264.0))
            .h_full()
            .flex()
            .flex_col()
            .children(notice.map(|notice| {
                notice_row(&notice, &self.notice_focus, window, move |window, cx| {
                    let _ = host.update(cx, |host, cx| host.ask_to_start(window, cx));
                })
            }));
        div()
            .size_full()
            .bg(theme::BG)
            .capture_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_row()
            .child(ui_id(panel, "panel"))
            .child(div().flex_1().track_focus(&self.terminal))
            .children(self.palette.clone())
    }
}

struct Opened {
    driver: Driver,
    host: Entity<Host>,
}

fn open(scenario: &str) -> Opened {
    let backend = Backend::selected();
    let (mut cx, missing) = new_context(backend);
    cx.update(|cx| bind_keys(cx).unwrap_or_else(|e| panic!("bind_keys: {e:?}")));
    let notifies = Rc::new(Cell::new(0));
    let mut host = None;
    let window = Driver::open_view(&mut cx, WINDOW, notifies.clone(), |window, cx| {
        let terminal = cx.focus_handle();
        window.focus(&terminal, cx);
        let entity = cx.new(|cx| Host {
            keymap: Keymap::defaults(),
            envs: rail("native", EnvState::Stopped),
            selected: "native".into(),
            terminal,
            notice_focus: cx.focus_handle(),
            palette: None,
            chooser: None,
            prompt: None,
            platform: Vec::new(),
        });
        host = Some(entity.clone());
        entity
    });
    let host = host.unwrap_or_else(|| panic!("host view was not built"));
    let fixture = Fixture {
        id: scenario.into(),
        available: "M1".into(),
        base: None,
        scene: "env-chooser".into(),
        size: Some([WINDOW.0, WINDOW.1]),
        scales: vec![1.0],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    let mut driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, WINDOW, missing, notifies);
    driver.capture();
    Opened { driver, host }
}

impl Opened {
    fn read<R>(&mut self, f: impl FnOnce(&Host, &gpui::App) -> R) -> R {
        let host = self.host.clone();
        self.driver.cx.update(|cx| f(host.read(cx), cx))
    }

    fn platform(&mut self) -> Vec<Platform> {
        self.read(|h, _| h.platform.clone())
    }

    fn selected(&mut self) -> String {
        self.read(|h, _| h.selected.clone())
    }

    fn palette(&mut self) -> Option<Palette> {
        self.read(|h, cx| h.palette.as_ref().map(|p| p.read(cx).palette().clone()))
    }

    fn titles(&mut self) -> Vec<String> {
        self.palette()
            .map(|p| {
                p.results()
                    .iter()
                    .map(|r| p.items()[r.index].title.to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn terminal_focused(&mut self) -> bool {
        let host = self.host.clone();
        let window = self.driver.window;
        self.driver
            .cx
            .update_window(window, |_, window, cx| host.read(cx).terminal.is_focused(window))
            .unwrap_or(false)
    }

    /// The chooser: `Ctrl+Shift+P`, the query, Enter on the first match.
    fn choose(&mut self, query: &str) {
        self.driver.keys("ctrl-shift-p");
        self.driver.type_text(query);
        self.driver.keys("enter");
    }

    /// FakeCore: `welcome` arrived for `env_id`.
    fn connected(&mut self, env_id: &str) {
        let host = self.host.clone();
        let env_id = env_id.to_string();
        self.driver.cx.update(|cx| {
            host.update(cx, |h, cx| {
                for env in &mut h.envs {
                    if env.id == env_id {
                        env.state = EnvState::Connected;
                    }
                }
                cx.notify();
            })
        });
        self.driver.cx.run_until_parked();
    }
}

#[test]
fn ac_pal_chooser_lists_environments_and_selects_one() {
    case(
        "ac_pal_chooser_lists_environments_and_selects_one",
        Some("AC-PAL-13"),
        "s-wsl-stopped",
        "interact",
        || {
            let mut t = open("s-wsl-stopped");
            t.driver.keys("ctrl-shift-p");
            t.driver.type_text("Environment");
            // Visible environments only: no docker-desktop row (AC-RAIL-22), in rail order.
            assert_eq!(
                t.titles(),
                [
                    "Environment: Windows",
                    "Environment: Ubuntu",
                    "Environment: Arch",
                    "Edit environment…",
                    "Hide environment",
                    "Move environment up",
                    "Move environment down"
                ]
            );
            let shot = t.driver.capture();
            for key in ["env.select.0", "env.select.1", "env.select.2"] {
                assert!(shot.has_id(&format!("palette.row:{key}")), "{key}");
            }
            // The action rows are still there under another query.
            t.driver.keys("escape");
            assert!(t.terminal_focused());
            t.driver.keys("ctrl-shift-p");
            assert_eq!(t.titles().first().map(String::as_str), Some("New tab…"));
            assert!(
                t.titles()
                    .iter()
                    .any(|title| title == "Quit zookeepr (stops terminals)")
            );
            t.driver.keys("escape");
            // Choosing a running environment selects it and asks its core; it shows no notice.
            t.choose("Environment: Ubuntu");
            assert_eq!(t.selected(), "wsl:Ubuntu");
            assert!(t.terminal_focused());
            assert_eq!(t.platform(), [Platform::CoreRequest("wsl:Ubuntu".into())]);
            assert!(!t.driver.capture().has_id("panel.notice:stopped"));
        },
    );
}

#[test]
fn ac_state_06_stopped_distro_notice_and_confirmation() {
    case(
        "ac_state_06_stopped_distro_notice_and_confirmation",
        Some("AC-STATE-06"),
        "s-wsl-stopped",
        "interact",
        || {
            let mut t = open("s-wsl-stopped");
            // Choosing the stopped distro selects it; nothing starts and nothing touches it.
            t.choose("Environment: Arch");
            assert_eq!(t.selected(), "wsl:Arch");
            assert!(
                t.platform().is_empty(),
                "no wsl.exe, UNC or core request: {:?}",
                t.platform()
            );
            let shot = t.driver.capture();
            assert!(shot.has_id("panel.notice:stopped"));
            assert!(shot.has_id("panel.notice.line:stopped"));
            assert!(shot.has_id("panel.notice.action:stopped"));
            assert!(!shot.has_id("panel.notice:starting"));
            shot.assert_inside("panel.notice.line:stopped", "panel.notice:stopped");
            shot.assert_vertical_order(&["panel.notice.line:stopped", "panel.notice.action:stopped"]);
            let spec_row = 24.0;
            shot.assert_height("panel.notice.line:stopped", spec_row);
            shot.assert_height("panel.notice.action:stopped", spec_row);

            // The action opens a palette confirmation: no start yet.
            t.driver.click("panel.notice.action:stopped");
            let confirm = t.palette().expect("the confirmation is open");
            assert!(matches!(confirm.mode(), Mode::Confirm { .. }));
            assert_eq!(
                confirm.items().iter().map(|i| i.title.to_string()).collect::<Vec<_>>(),
                ["Start Arch", "Cancel"]
            );
            assert!(t.platform().is_empty());
            // Escape and Cancel both leave it stopped and return focus to the terminal (AC-KEY-07).
            t.driver.keys("escape");
            assert!(t.palette().is_none() && t.terminal_focused());
            assert!(t.platform().is_empty());
            t.driver.click("panel.notice.action:stopped");
            t.driver.keys("down enter");
            assert!(t.palette().is_none());
            assert!(t.platform().is_empty());
            assert!(t.driver.capture().has_id("panel.notice:stopped"));

            // Enter on the focused action (keyboard) opens the same confirmation; its accept row starts Arch.
            let host = t.host.clone();
            let window = t.driver.window;
            t.driver
                .cx
                .update_window(window, |_, window, cx| {
                    let focus = host.read(cx).notice_focus.clone();
                    window.focus(&focus, cx);
                })
                .unwrap_or_else(|e| panic!("focus: {e:#}"));
            t.driver.keys("enter");
            assert!(t.palette().is_some());
            assert!(t.platform().is_empty());
            t.driver.keys("enter");
            assert_eq!(t.platform(), [Platform::StartDistro("wsl:Arch".into())]);
            assert!(t.palette().is_none());
        },
    );
}

#[test]
fn ac_state_07_starting_then_connected() {
    case(
        "ac_state_07_starting_then_connected",
        Some("AC-STATE-07"),
        "s-env-starting",
        "unit, interact",
        || {
            let mut t = open("s-env-starting");
            t.choose("Environment: Arch");
            t.driver.click("panel.notice.action:stopped");
            t.driver.keys("enter");
            assert_eq!(t.platform(), [Platform::StartDistro("wsl:Arch".into())]);
            // No `welcome` yet: `Starting Arch`, no action, nothing asked of the environment, and a second
            // confirmation cannot open (a start never repeats).
            let shot = t.driver.capture();
            assert!(shot.has_id("panel.notice:starting"));
            assert!(shot.has_id("panel.notice.line:starting"));
            assert!(!shot.has_id("panel.notice.action:starting"));
            assert!(!shot.has_id("panel.notice:stopped"));
            let host = t.host.clone();
            let window = t.driver.window;
            t.driver
                .cx
                .update_window(window, |_, window, cx| {
                    host.update(cx, |h, cx| h.ask_to_start(window, cx))
                })
                .unwrap_or_else(|e| panic!("ask: {e:#}"));
            t.driver.cx.run_until_parked();
            assert!(t.palette().is_none());
            assert_eq!(t.platform().len(), 1);
            // Connected: the notice goes.
            t.connected("wsl:Arch");
            let shot = t.driver.capture();
            assert!(!shot.has_id("panel.notice:starting") && !shot.has_id("panel.notice:stopped"));
        },
    );
}
