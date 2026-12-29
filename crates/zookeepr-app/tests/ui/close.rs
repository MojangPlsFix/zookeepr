//! M1.U14 close semantics through the harness (TEST-PLAN §3.4, §11): a host plays the root dispatcher over the
//! real tab strip, palette and confirmation dialog with a fake daemon that records `terminal.close` and
//! `core.stop` (`s-confirm-shell-child`, `s-confirm-quit-stop-all`).
//! AC-TABS-13, AC-TABS-20; AC-MODAL-26, 27, 28, 29, 30, 31; AC-KEY-08 (dialog part).
//! The pure rules (exit outcome AC-STATE-16, window close AC-TRAY-01/04, tray items AC-TRAY-02/03, the quit
//! progress) are unit tests in `src/vm/close.rs`.

use std::{cell::Cell, cell::RefCell, rc::Rc};

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, PlatformInput, Point, Render, Styled as _,
    Window, div, px,
};
use zookeepr_app::{
    ui::{
        actions::{self, chord_from_keystroke},
        close_confirm::{ConfirmEvent, ConfirmView},
        palette::PaletteView,
        tabs::{Tabs, TabsEvent},
        text_input::bind_keys,
        theme,
    },
    vm::{
        close::{self, Action, DialogKey, Resolution, TabClose, TabFacts},
        keymap::{Focus, Keymap, Route, dispatch},
        palette::{Mode, Outcome, Palette},
        quit_stop::{self, Stake},
        rail::{self, Distro, EnvButton, EnvState, RailInput, RailModel},
        remove::{self, HideWorktree, RemoveWorktree, WorktreeFacts},
        tabs::{Chrome, Harness, StripInput, TabInput, TabRequests, TabStatus},
    },
};

use crate::harness::{
    Backend, Spec, case,
    probe::Edge,
    render::{Driver, new_context},
    scenario::Fixture,
};

#[path = "close/confirm.rs"]
mod confirm;

#[path = "close/layout.rs"]
mod layout;

#[path = "close/worktree_ask.rs"]
mod worktree_ask;

#[path = "close/tabs.rs"]
mod tabs;

const WINDOW: (f32, f32) = (1280.0, 800.0);

/// What the fake daemon received.
#[derive(Clone, Debug, PartialEq)]
enum Request {
    TerminalClose(String),
    CoreStop(String),
    WorktreeRemove(RemoveWorktree),
    WorktreeHide(HideWorktree),
}

struct NoUpdates;

impl TabRequests for NoUpdates {
    fn update_order(&mut self, _: &str, _: usize) {}
    fn update_title(&mut self, _: &str, _: &str) {}
}

/// One tab of the fixture and the daemon facts the close rules need.
struct Tab {
    id: &'static str,
    harness: Harness,
    name: &'static str,
    status: Option<TabStatus>,
    foreground_child: Option<&'static str>,
}

/// c3-main's `ui-mockups` tabs plus a blocked agent: `t_zsh` idle, `t_nvim` with a foreground `nvim`.
const TABS: [Tab; 4] = [
    Tab {
        id: "t_update_ui_plan",
        harness: Harness::Claude,
        name: "Claude Code",
        status: Some(TabStatus::Blocked),
        foreground_child: None,
    },
    Tab {
        id: "t_zsh",
        harness: Harness::Shell,
        name: "zsh",
        status: None,
        foreground_child: None,
    },
    Tab {
        id: "t_nvim",
        harness: Harness::Shell,
        name: "nvim",
        status: None,
        foreground_child: Some("nvim"),
    },
    Tab {
        id: "t_login_codex",
        harness: Harness::Codex,
        name: "Codex",
        status: Some(TabStatus::Working),
        foreground_child: None,
    },
];

fn strip(active: &str) -> StripInput {
    StripInput {
        tabs: TABS
            .iter()
            .map(|t| TabInput {
                id: t.id.into(),
                harness: t.harness,
                name: t.name.into(),
                osc_title: None,
                user_title: None,
                status: t.status,
                msg: None,
                command: None,
                fresh: false,
                pinned: false,
            })
            .collect(),
        active: Some(active.into()),
        ..StripInput::new(Chrome::LinuxClient)
    }
}

/// c3-main's environments: Windows and Ubuntu connected, Arch stopped.
fn envs() -> Vec<EnvButton> {
    RailModel::build(&RailInput {
        looks: Default::default(),
        native: Some(EnvState::Connected),
        host: rail::NativeOs::Windows,
        distros: vec![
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
        ],
        servers: Vec::new(),
        add: None,
        hidden: Vec::new(),
        order: Vec::new(),
        selected: Some("native".into()),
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

struct Host {
    tabs: Entity<Tabs>,
    keymap: Keymap,
    terminal: FocusHandle,
    palette: Option<Entity<PaletteView>>,
    dialog: Option<Entity<ConfirmView>>,
    active: String,
    daemon: Rc<RefCell<Vec<Request>>>,
    quit: Option<close::QuitStop>,
}

impl Host {
    fn facts(&self, id: &str) -> Option<TabFacts<'static>> {
        let tab = TABS.iter().find(|t| t.id == id)?;
        Some(TabFacts {
            id: tab.id,
            harness: tab.harness,
            status: tab.status,
            running: true,
            foreground_child: tab.foreground_child,
            worktree: "ui-mockups",
        })
    }

    fn open_dialog(&mut self, dialog: close::Dialog, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| ConfirmView::new(dialog, cx));
        cx.subscribe_in(&view, window, |this, _, event: &ConfirmEvent, window, cx| {
            let ConfirmEvent::Resolved(resolution) = event;
            this.resolve_dialog(*resolution, window, cx);
        })
        .detach();
        window.focus(&view.focus_handle(cx), cx);
        self.dialog = Some(view);
        cx.notify();
    }

    fn resolve_dialog(&mut self, resolution: Resolution, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.dialog.take() else { return };
        let action = view
            .read(cx)
            .dialog()
            .action_for(resolution, view.read(cx).state().checked());
        // Cancelling restores the invoker (AC-KEY-07); the dialogs here are invoked from the terminal.
        window.focus(&self.terminal, cx);
        cx.notify();
        if let Some(action) = action {
            self.perform(action);
        }
    }

    fn perform(&mut self, action: Action) {
        match action {
            Action::CloseTab { id, .. } => self.daemon.borrow_mut().push(Request::TerminalClose(id)),
            Action::Quit => {
                let stop = close::QuitStop::start(&envs(), |env| {
                    self.daemon.borrow_mut().push(Request::CoreStop(env.to_string()));
                    true
                });
                self.quit = Some(stop);
            }
            Action::RemoveWorktree(request) => self.daemon.borrow_mut().push(Request::WorktreeRemove(request)),
            Action::HideWorktree(request) => self.daemon.borrow_mut().push(Request::WorktreeHide(request)),
            // This harness opens none of these.
            Action::RemoveProject { .. }
            | Action::RemoveServer { .. }
            | Action::RemoveDistro { .. }
            | Action::SetUp { .. }
            | Action::RestartHere
            | Action::Leave
            | Action::StayOpen
            | Action::Paste { .. }
            | Action::Agents(_)
            | Action::CloseOthers(_)
            | Action::RestartAgent { .. }
            | Action::UpdateFirst { .. } => {}
        }
    }

    fn close_tab(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(facts) = self.facts(id) else { return };
        match close::tab_close(&facts) {
            TabClose::Now(action) => self.perform(action),
            TabClose::Confirm(dialog) => self.open_dialog(dialog, window, cx),
        }
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        window.focus(&self.terminal, cx);
        cx.notify();
    }

    fn run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match id {
            actions::PALETTE_OPEN => {
                let view = cx.new(|cx| {
                    PaletteView::new(
                        Palette::open(Mode::Commands, actions::command_items(&self.keymap, &|_| true)),
                        cx,
                    )
                });
                window.focus(&view.focus_handle(cx), cx);
                self.palette = Some(view);
                cx.notify();
            }
            "tab.close" => {
                let active = self.active.clone();
                self.close_tab(&active, window, cx);
            }
            "core.stop" => self.open_dialog(quit_stop::dialog(&Stake::of([], true)), window, cx),
            // c3-main's `fix-pty` (no tabs), as the root builds it from the tree (`ui/root/flows.rs`).
            "worktree.remove" => {
                let facts = WorktreeFacts {
                    id: "w_fix_pty",
                    name: "fix-pty",
                    branch: Some("fix-pty"),
                    default_branch: Some("main"),
                    tabs: 0,
                };
                self.open_dialog(remove::worktree_dialog(&facts), window, cx);
            }
            _ => {}
        }
    }

    fn on_key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chord) = chord_from_keystroke(&event.keystroke) else {
            return;
        };
        // The dialog is modal: it takes its own keys and swallows the rest.
        if let Some(view) = self.dialog.clone() {
            if let Some(key) = DialogKey::from_chord(chord) {
                view.update(cx, |view, cx| view.handle_key(key, cx));
            }
            cx.stop_propagation();
            return;
        }
        match dispatch(&self.keymap, self.palette.is_some(), Focus::Terminal, chord) {
            Route::Palette(key) => {
                let Some(view) = self.palette.clone() else { return };
                match view.update(cx, |view, cx| view.handle_key(key, window, cx)) {
                    Outcome::Close => self.close_palette(window, cx),
                    Outcome::Run(id) => {
                        self.close_palette(window, cx);
                        self.run(&id, window, cx);
                    }
                    _ => {}
                }
            }
            Route::Global(id) => self.run(id, window, cx),
            Route::Terminal => {}
            Route::PaletteQuery | Route::Field | Route::List(_) | Route::Ignore => return,
        }
        cx.stop_propagation();
    }
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(theme::BG)
            .capture_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_col()
            .child(self.tabs.clone())
            .child(div().flex_1().track_focus(&self.terminal))
            .children(self.palette.clone())
            .children(self.dialog.clone())
    }
}

struct Opened {
    driver: Driver,
    host: Entity<Host>,
    daemon: Rc<RefCell<Vec<Request>>>,
}

fn open(scenario: &str, active: &str) -> Opened {
    let backend = Backend::selected();
    let (mut cx, missing) = new_context(backend);
    cx.update(|cx| bind_keys(cx).unwrap_or_else(|e| panic!("bind_keys: {e:?}")));
    let notifies = Rc::new(Cell::new(0));
    let daemon: Rc<RefCell<Vec<Request>>> = Rc::default();
    let mut host = None;
    let sink = daemon.clone();
    let window = Driver::open_view(&mut cx, WINDOW, notifies.clone(), |window, cx| {
        let terminal = cx.focus_handle();
        window.focus(&terminal, cx);
        let tabs = cx.new(|cx| Tabs::new(strip(active), Box::new(NoUpdates), cx));
        let entity = cx.new(|cx: &mut Context<Host>| {
            // `×` and middle-click reach the host as events (D12, M1.U14); a click activates.
            cx.subscribe_in(&tabs, window, |this, tabs, event: &TabsEvent, window, cx| match event {
                TabsEvent::Close(id) => this.close_tab(id, window, cx),
                TabsEvent::Activate(id) => {
                    this.active = id.clone();
                    tabs.update(cx, |tabs, cx| tabs.set_input(strip(id), cx));
                }
                _ => {}
            })
            .detach();
            Host {
                tabs: tabs.clone(),
                keymap: Keymap::defaults(),
                terminal,
                palette: None,
                dialog: None,
                active: active.to_string(),
                daemon: sink,
                quit: None,
            }
        });
        host = Some(entity.clone());
        entity
    });
    let host = host.unwrap_or_else(|| panic!("host view was not built"));
    let fixture = Fixture {
        id: scenario.into(),
        available: "M1".into(),
        base: None,
        scene: "close".into(),
        size: Some([WINDOW.0, WINDOW.1]),
        scales: vec![1.0],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    let mut driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, WINDOW, missing, notifies);
    driver.capture();
    Opened { driver, host, daemon }
}

impl Opened {
    fn read<R>(&mut self, f: impl FnOnce(&Host, &gpui::App) -> R) -> R {
        let host = self.host.clone();
        self.driver.cx.update(|cx| f(host.read(cx), cx))
    }

    fn requests(&self) -> Vec<Request> {
        self.daemon.borrow().clone()
    }

    fn dialog_open(&mut self) -> bool {
        self.read(|h, _| h.dialog.is_some())
    }

    fn dispatch(&mut self, event: PlatformInput) {
        self.driver
            .cx
            .update_window(self.driver.window, |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .unwrap_or_else(|e| panic!("dispatch: {e:#}"));
        self.driver.cx.run_until_parked();
    }

    fn middle_click(&mut self, id: &str) {
        let (x, y) = self.driver.bounds_now(id).center();
        let position = Point { x: px(x), y: px(y) };
        self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            ..Default::default()
        }));
        self.dispatch(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Middle,
            position,
            click_count: 1,
            ..Default::default()
        }));
        self.dispatch(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Middle,
            position,
            click_count: 1,
            ..Default::default()
        }));
    }
}

fn metric(name: &str) -> f32 {
    metric_of("dialog", name)
}

fn button_metric(name: &str) -> f32 {
    metric_of("button", name)
}

fn metric_of(table: &str, name: &str) -> f32 {
    let value = &Spec::get().raw["metrics"][table][name];
    value
        .as_float()
        .or_else(|| value.as_integer().map(|i| i as f64))
        .expect(name) as f32
}
