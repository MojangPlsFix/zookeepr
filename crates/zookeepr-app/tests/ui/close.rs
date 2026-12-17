//! M1.U14 close semantics through the harness (TEST-PLAN §3.4, §11): a host plays the root dispatcher over the
//! real tab strip, palette and confirmation dialog with a fake daemon that records `terminal.close` and
//! `core.stop` (`s-confirm-shell-child`, `s-confirm-quit-stop-all`).
//! AC-TABS-13, AC-TABS-20; AC-MODAL-26, 27, 28, 29, 30, 31; AC-KEY-07, AC-KEY-08 (dialog part); AC-TERM-08.
//! The pure rules (exit outcome AC-STATE-16, window close AC-TRAY-01/04, tray items AC-TRAY-02/03, quit-and-stop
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
            })
            .collect(),
        active: Some(active.into()),
        ..StripInput::new(Chrome::LinuxClient)
    }
}

/// c3-main's environments: Windows and Ubuntu connected, Arch stopped.
fn envs() -> Vec<EnvButton> {
    RailModel::build(&RailInput {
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
        hidden: Vec::new(),
        order: Vec::new(),
        selected: Some("native".into()),
        blocked: Default::default(),
        notes: Default::default(),
        usage: Vec::new(),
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
    /// Keys that reached the fake PTY.
    pty: usize,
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
            Action::CloseTab { id } => self.daemon.borrow_mut().push(Request::TerminalClose(id)),
            Action::QuitAndStop => {
                let stop = close::QuitStop::new(&envs());
                for env in stop.targets() {
                    self.daemon.borrow_mut().push(Request::CoreStop(env.to_string()));
                }
                self.quit = Some(stop);
            }
            Action::RemoveWorktree(request) => self.daemon.borrow_mut().push(Request::WorktreeRemove(request)),
            Action::HideWorktree(request) => self.daemon.borrow_mut().push(Request::WorktreeHide(request)),
            Action::RemoveProject { .. } => {}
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
            "core.stop" => self.open_dialog(close::quit_stop_dialog(), window, cx),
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
            Route::Terminal => self.pty += 1,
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
                pty: 0,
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

    fn terminal_focused(&mut self) -> bool {
        let host = self.host.clone();
        let window = self.driver.window;
        self.driver
            .cx
            .update_window(window, |_, window, cx| host.read(cx).terminal.is_focused(window))
            .unwrap_or(false)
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
    let dialog = Spec::get().raw["metrics"]["dialog"]
        .as_table()
        .expect("[metrics.dialog]");
    dialog[name]
        .as_float()
        .or_else(|| dialog[name].as_integer().map(|i| i as f64))
        .expect(name) as f32
}

#[test]
fn ac_tabs_13_close_through_the_fake_daemon() {
    case(
        "ac_tabs_13_close_through_the_fake_daemon",
        Some("AC-TABS-13"),
        "s-confirm-shell-child",
        "interact",
        || {
            let mut t = open("s-confirm-shell-child", "t_zsh");
            assert!(t.terminal_focused(), "AC-TERM-08: the terminal has focus at launch");
            // An idle shell closes at once with `×` (the active tab shows it) ...
            t.driver.click("tabs.tab.close:t_zsh");
            assert_eq!(t.requests(), [Request::TerminalClose("t_zsh".into())]);
            assert!(!t.dialog_open());
            // ... and with Ctrl+Shift+W.
            t.driver.keys("ctrl-shift-w");
            assert_eq!(t.requests().len(), 2);
            assert!(!t.dialog_open());

            // A shell with a foreground child asks first: nothing reaches the daemon until `Close tab`.
            t.driver.click("tabs.tab:t_nvim");
            t.driver.keys("ctrl-shift-w");
            assert!(t.dialog_open());
            assert_eq!(t.requests().len(), 2);
            t.driver.keys("escape");
            assert!(!t.dialog_open());
            assert!(t.terminal_focused(), "AC-KEY-07: cancelling restores the invoker");
            assert_eq!(t.requests().len(), 2);

            // The same for `×` and for middle-click.
            t.driver.click("tabs.tab.close:t_nvim");
            assert!(t.dialog_open());
            t.driver.keys("escape");
            t.middle_click("tabs.tab:t_nvim");
            assert!(t.dialog_open());
            assert_eq!(t.requests().len(), 2);
            t.driver.keys("tab enter");
            assert!(!t.dialog_open());
            assert_eq!(
                t.requests().last(),
                Some(&Request::TerminalClose("t_nvim".into())),
                "AC-MODAL-28: Tab then Enter closes"
            );
            assert!(t.terminal_focused());
            assert_eq!(t.read(|h, _| h.pty), 0, "no key leaked to the PTY");
        },
    );
}

#[test]
fn ac_tabs_20_working_and_blocked_agents_ask_first() {
    case(
        "ac_tabs_20_working_and_blocked_agents_ask_first",
        Some("AC-TABS-20"),
        "f3-confirm",
        "interact",
        || {
            let mut t = open("f3-confirm", "t_login_codex");
            t.driver.keys("ctrl-shift-w");
            assert!(t.dialog_open());
            // The f3-confirm render for the report's side-by-side (AC-MODAL-37).
            let shot = t.driver.capture();
            crate::harness::report::shot_rendered(&shot);
            crate::harness::report::attach_shot(&shot);
            let (title, body, confirm) = t.read(|h, cx| {
                let d = h.dialog.as_ref().map(|v| v.read(cx).dialog().clone());
                d.map(|d| (d.title, d.body, d.confirm)).unwrap_or_default()
            });
            // AC-MODAL-31: the f3-confirm copy with this host's worktree.
            let copy = &Spec::get().raw["copy"];
            assert_eq!(title, copy["confirm_title_working"].as_str().unwrap_or_default());
            assert_eq!(confirm, copy["confirm_action_close_tab"].as_str().unwrap_or_default());
            assert_eq!(
                body,
                copy["confirm_body_working"]
                    .as_str()
                    .unwrap_or_default()
                    .replace("{harness}", "Codex")
                    .replace("{worktree}", "ui-mockups")
            );
            assert!(t.requests().is_empty());
            t.driver.keys("escape");
            // A blocked agent asks too; Enter on the default keeps the tab (AC-KEY-08).
            t.driver.click("tabs.tab:t_update_ui_plan");
            t.driver.keys("ctrl-shift-w");
            assert!(t.dialog_open());
            t.driver.keys("enter");
            assert!(!t.dialog_open());
            assert!(t.requests().is_empty());
        },
    );
}

#[test]
fn ac_modal_38_remove_worktree_asks_first() {
    case(
        "ac_modal_38_remove_worktree_asks_first",
        Some("AC-MODAL-38"),
        "s-confirm-remove-worktree",
        "interact",
        || {
            let request = |delete_branch| {
                Request::WorktreeRemove(RemoveWorktree {
                    id: "w_fix_pty".into(),
                    name: "fix-pty".into(),
                    delete_branch,
                    ..RemoveWorktree::default()
                })
            };
            let mut t = open("s-confirm-remove-worktree", "t_zsh");
            let run = |t: &mut Opened| {
                let host = t.host.clone();
                t.driver
                    .cx
                    .update_window(t.driver.window, |_, window, cx| {
                        host.update(cx, |h, cx| h.run("worktree.remove", window, cx));
                    })
                    .unwrap_or_else(|e| panic!("dispatch worktree.remove: {e:#}"));
                t.driver.cx.run_until_parked();
            };
            run(&mut t);
            assert!(t.dialog_open());
            let shot = t.driver.capture();
            crate::harness::report::shot_rendered(&shot);
            crate::harness::report::attach_shot(&shot);
            // AC-MODAL-27 structure (user 2026-12-15): title, sentence, the branch checkbox, then Cancel,
            // `Remove from list` and the red `Delete worktree`.
            let mut buttons: Vec<_> = shot
                .ids_matching("dialog.btn")
                .into_iter()
                .map(|b| (b.bounds.x, b.id.clone()))
                .collect();
            buttons.sort_by(|a, b| a.0.total_cmp(&b.0));
            let order: Vec<&str> = buttons.iter().map(|(_, id)| id.as_str()).collect();
            assert_eq!(
                order,
                ["dialog.btn:cancel", "dialog.btn:alternate", "dialog.btn:action"]
            );
            let dialog = shot.bounds_of("dialog");
            let alternate = shot.bounds_of("dialog.btn:alternate");
            let action = shot.bounds_of("dialog.btn:action");
            let pad = metric("padding") + 1.0;
            assert!((action.right() + pad - dialog.right()).abs() < 1.0, "right-aligned");
            assert!((action.x - alternate.right() - metric("buttons_gap")).abs() < 1.0);
            shot.assert_height("dialog.btn:alternate", metric("button_height"));
            shot.assert_vertical_order(&["dialog.body", "dialog.option", "dialog.btn:cancel"]);
            let option = shot.bounds_of("dialog.option");
            assert!((option.y - shot.bounds_of("dialog.body").bottom() - metric("option_margin_top")).abs() < 1.0);
            assert!(
                (shot.bounds_of("dialog.btn:cancel").y - option.bottom() - metric("buttons_margin_top")).abs() < 1.0
            );
            if shot.backend.has_pixels() {
                let spec = Spec::get();
                shot.probe_hairline("dialog.btn:alternate", Edge::Left, spec.color("line_strong"));
                // `Remove from list` deletes nothing: neutral grey ink; only `Delete worktree` is red.
                let hued = |id: &str| {
                    let b = shot.bounds_of(id);
                    let (x0, y0) = shot.device_point((b.x + 2.0, b.y + 2.0));
                    let (x1, y1) = shot.device_point((b.right() - 2.0, b.bottom() - 2.0));
                    (x0..x1).flat_map(|x| (y0..y1).map(move |y| (x, y))).any(|(x, y)| {
                        let p = shot.pixel(x, y);
                        let [r, g, b] = p.0;
                        let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
                        hi - lo > 40
                    })
                };
                assert!(!hued("dialog.btn:alternate"), "Remove from list is neutral");
                assert!(hued("dialog.btn:action"), "Delete worktree is destructive");
                shot.probe_hairline("dialog.btn:cancel", Edge::Left, spec.color("fg_strong"));
            }
            // Cancel has focus; nothing is sent until an action button runs (AC-MODAL-38).
            t.driver.keys("enter");
            assert!(!t.dialog_open());
            assert!(t.requests().is_empty());
            run(&mut t);
            t.driver.keys("escape");
            assert!(t.requests().is_empty());
            run(&mut t);
            t.driver.click("dialog.btn:action");
            assert_eq!(t.requests(), [request(false)], "Delete keeps the branch by default");
            // The checkbox (Tab past the buttons, Space) adds --delete-branch to Delete.
            run(&mut t);
            t.driver.keys("tab tab tab space shift-tab enter");
            assert_eq!(
                t.requests().last(),
                Some(&request(true)),
                "Delete worktree and its branch"
            );
            run(&mut t);
            t.driver.click("dialog.option");
            t.driver.click("dialog.btn:alternate");
            assert_eq!(
                t.requests().last(),
                Some(&Request::WorktreeHide(HideWorktree {
                    id: "w_fix_pty".into(),
                    name: "fix-pty".into(),
                    ..HideWorktree::default()
                })),
                "Remove from list ignores the checkbox"
            );
            assert!(t.terminal_focused());
        },
    );
}

#[test]
fn ac_modal_26_27_28_dialog_layout_paint_and_focus() {
    case(
        "ac_modal_26_27_28_dialog_layout_paint_and_focus",
        Some("AC-MODAL-26"),
        "s-confirm-shell-child",
        "layout, probe",
        || {
            let spec = Spec::get();
            let mut t = open("s-confirm-shell-child", "t_nvim");
            t.driver.keys("ctrl-shift-w");
            let shot = t.driver.capture();
            // AC-MODAL-26: width, top, centred.
            let dialog = shot.bounds_of("dialog");
            assert_eq!(dialog.w, metric("width"));
            assert_eq!(dialog.y, metric("top"));
            assert_eq!(dialog.x, (WINDOW.0 - dialog.w) / 2.0);
            // AC-MODAL-27: exactly a title, a sentence and two buttons; nothing else is tracked inside it.
            let inside: Vec<_> = shot
                .ids_matching("dialog")
                .into_iter()
                .map(|b| b.id.clone())
                .filter(|id| id != "dialog" && id != "dialog.scrim")
                .collect();
            assert_eq!(
                inside,
                ["dialog.title", "dialog.body", "dialog.btn:cancel", "dialog.btn:action"]
            );
            shot.assert_inside("dialog.title", "dialog");
            shot.assert_vertical_order(&["dialog.title", "dialog.body", "dialog.btn:cancel"]);
            let pad = metric("padding") + 1.0;
            assert_eq!(shot.bounds_of("dialog.title").x, dialog.x + pad);
            assert_eq!(shot.bounds_of("dialog.title").y, dialog.y + pad);
            shot.assert_height("dialog.btn:cancel", metric("button_height"));
            shot.assert_height("dialog.btn:action", metric("button_height"));
            // Right-aligned `Cancel` then the action, `buttons_gap` apart.
            let cancel = shot.bounds_of("dialog.btn:cancel");
            let action = shot.bounds_of("dialog.btn:action");
            assert!(
                (action.right() + pad - dialog.right()).abs() < 1.0,
                "{action:?} {dialog:?}"
            );
            assert!((action.x - cancel.right() - metric("buttons_gap")).abs() < 1.0);
            assert!(cancel.x < action.x);
            // The body sits `body_margin_top` under the title (both 20 px lines); buttons `buttons_margin_top` under the body.
            let title = shot.bounds_of("dialog.title");
            let body = shot.bounds_of("dialog.body");
            assert!((body.y - title.bottom() - metric("body_margin_top")).abs() < 1.0);
            assert!((cancel.y - body.bottom() - metric("buttons_margin_top")).abs() < 1.0);
            if shot.backend.has_pixels() {
                // AC-TOK-03 / AC-TOK-08 / AC-MODAL-28: bg interior, line_strong edge, fg_strong border on Cancel.
                shot.probe_px((dialog.x + 8.0, dialog.y + 8.0), spec.color("bg"));
                shot.probe_hairline("dialog", Edge::Left, spec.color("line_strong"));
                shot.probe_hairline("dialog", Edge::Top, spec.color("line_strong"));
                shot.probe_hairline("dialog.btn:cancel", Edge::Left, spec.color("fg_strong"));
                shot.probe_hairline("dialog.btn:action", Edge::Left, spec.color("line_strong"));
            }
            // Tab moves the focus ring to the action.
            t.driver.keys("tab");
            let shot = t.driver.capture();
            if shot.backend.has_pixels() {
                shot.probe_hairline("dialog.btn:action", Edge::Left, spec.color("fg_strong"));
                shot.probe_hairline("dialog.btn:cancel", Edge::Left, spec.color("line_strong"));
            }
        },
    );
}

#[test]
fn ac_modal_29_escape_and_scrim_click_cancel() {
    case(
        "ac_modal_29_escape_and_scrim_click_cancel",
        Some("AC-MODAL-29"),
        "s-confirm-shell-child",
        "interact",
        || {
            let mut t = open("s-confirm-shell-child", "t_nvim");
            t.driver.keys("ctrl-shift-w");
            assert!(t.dialog_open());
            t.driver.keys("escape");
            assert!(!t.dialog_open());
            // The scrim covers the window: its centre lies outside the box.
            t.driver.keys("ctrl-shift-w");
            let shot = t.driver.capture();
            let dialog = shot.bounds_of("dialog");
            let scrim = shot.bounds_of("dialog.scrim");
            assert_eq!((scrim.x, scrim.y, scrim.w, scrim.h), (0.0, 0.0, WINDOW.0, WINDOW.1));
            // A click inside the box does not cancel; one on the scrim, above the box, does, and nothing is sent.
            t.driver.click("dialog.title");
            assert!(t.dialog_open());
            let on_scrim = (dialog.center().0, dialog.y / 2.0);
            assert!(!dialog.contains_point(on_scrim), "{dialog:?}");
            t.driver.click_at(on_scrim);
            assert!(!t.dialog_open());
            assert!(t.requests().is_empty());
            assert!(t.terminal_focused(), "AC-KEY-07");
            // Clicking Cancel cancels; clicking the action confirms.
            t.driver.keys("ctrl-shift-w");
            t.driver.click("dialog.btn:cancel");
            assert!(!t.dialog_open() && t.requests().is_empty());
            t.driver.keys("ctrl-shift-w");
            t.driver.click("dialog.btn:action");
            assert!(!t.dialog_open());
            assert_eq!(t.requests(), [Request::TerminalClose("t_nvim".into())]);
        },
    );
}

#[test]
fn ac_modal_30_quit_and_stop_all_terminals() {
    case(
        "ac_modal_30_quit_and_stop_all_terminals",
        Some("AC-MODAL-30"),
        "s-confirm-quit-stop-all",
        "interact",
        || {
            let mut t = open("s-confirm-quit-stop-all", "t_zsh");
            // The palette action opens the dialog; the palette is gone and Cancel has focus.
            t.driver.keys("ctrl-shift-p");
            t.driver.type_text("Quit and stop");
            t.driver.keys("enter");
            assert!(t.read(|h, _| h.palette.is_none()));
            assert!(t.dialog_open());
            let shot = t.driver.capture();
            assert!(shot.has_id("dialog.btn:cancel") && shot.has_id("dialog.btn:action"));
            // Cancel keeps everything running.
            t.driver.keys("enter");
            assert!(!t.dialog_open());
            assert!(t.requests().is_empty());
            // Confirm: `core.stop` goes to every connected core (not the stopped distro), then the app exits once
            // each answered.
            t.driver.keys("ctrl-shift-p");
            t.driver.type_text("Quit and stop");
            t.driver.keys("enter tab enter");
            assert_eq!(
                t.requests(),
                [
                    Request::CoreStop("native".into()),
                    Request::CoreStop("wsl:Ubuntu".into())
                ]
            );
            let progress = t.read(|h, _| h.quit.clone());
            let mut quit = progress.expect("quit-and-stop started");
            assert_eq!(
                quit.record("native", close::StopResult::Stopped),
                close::QuitProgress::Waiting
            );
            assert_eq!(
                quit.record("wsl:Ubuntu", close::StopResult::Stopped),
                close::QuitProgress::Exit
            );
        },
    );
}

/// The confirmation dialog the real root shows in `scenario` after its steps.
fn root_dialog(scenario: &str) -> close::Dialog {
    let mut driver = crate::harness::Scenario::new(scenario).open();
    let root = crate::tree::root_of(&mut driver);
    driver
        .cx
        .update(|cx| root.read(cx).dialog(cx).cloned())
        .unwrap_or_else(|| panic!("{scenario}: no dialog is open"))
}

fn copy_text(key: &str) -> String {
    Spec::get().raw["copy"][key]
        .as_str()
        .unwrap_or_else(|| panic!("ui-spec has no copy.{key}"))
        .to_owned()
}

/// The structure of R13 every confirmation shares: the title asks, the body is sentences, the action is a verb
/// phrase, and none of them is an exclamation, an ellipsis or an instruction to the user.
fn assert_confirm_structure(name: &str, d: &close::Dialog) {
    assert!(d.title.ends_with('?'), "{name}: title {:?} asks", d.title);
    assert!(d.body.ends_with('.'), "{name}: body {:?} is a sentence", d.body);
    for shown in [&d.title, &d.body, &d.confirm] {
        assert!(
            shown.starts_with(char::is_uppercase)
                && !shown.contains('!')
                && !shown.contains('…')
                && !shown.to_lowercase().contains("please"),
            "{name}: {shown:?}"
        );
    }
    assert!(
        !d.confirm.ends_with(['.', '?']) && d.confirm.contains(' '),
        "{name}: action {:?} is a verb and its object",
        d.confirm
    );
}

/// AC-MODAL-31: `f3-confirm` says exactly `copy.confirm_title_working`, "Codex is still working in Login rework.
/// Closing the tab stops it." and `copy.confirm_action_close_tab`.
#[test]
fn ac_modal_31_a_f3_confirm_says_exactly_its_copy() {
    case(
        "ac_modal_31_a_f3_confirm_says_exactly_its_copy",
        Some("AC-MODAL-31"),
        "f3-confirm",
        "unit",
        || {
            let working = root_dialog("f3-confirm");
            assert_eq!(working.title, copy_text("confirm_title_working"));
            assert_eq!(working.title, "Close a working agent?");
            assert_eq!(
                working.body,
                "Codex is still working in Login rework. Closing the tab stops it."
            );
            assert_eq!(working.confirm, copy_text("confirm_action_close_tab"));
            assert_eq!(working.confirm, "Close tab");
            assert!(working.alternate.is_none() && working.option.is_none());
            assert_confirm_structure("f3-confirm", &working);
        },
    );
}

/// AC-MODAL-31: `s-confirm-remove-worktree` has the structure of `f3-confirm` from its own `[copy]` strings.
#[test]
fn ac_modal_31_b_remove_worktree_follows_the_same_structure() {
    case(
        "ac_modal_31_b_remove_worktree_follows_the_same_structure",
        Some("AC-MODAL-31"),
        "s-confirm-remove-worktree",
        "unit",
        || {
            let remove = root_dialog("s-confirm-remove-worktree");
            assert_eq!(remove.title, copy_text("confirm_title_remove_worktree"));
            assert_eq!(
                remove.body,
                copy_text("confirm_body_remove_worktree")
                    .replace("{worktree}", "fix-pty")
                    .replace("{tabs}", "")
            );
            assert_eq!(remove.confirm, copy_text("confirm_action_delete_worktree"));
            assert_eq!(
                remove.alternate.as_ref().map(|a| a.label.as_str()),
                Some(copy_text("confirm_action_hide_worktree").as_str())
            );
            assert_confirm_structure("remove", &remove);
        },
    );
}

/// AC-MODAL-31: `s-confirm-quit-stop-all` has the structure of `f3-confirm` from its own `[copy]` strings.
#[test]
fn ac_modal_31_c_quit_and_stop_all_follows_the_same_structure() {
    case(
        "ac_modal_31_c_quit_and_stop_all_follows_the_same_structure",
        Some("AC-MODAL-31"),
        "s-confirm-quit-stop-all",
        "unit",
        || {
            let quit = root_dialog("s-confirm-quit-stop-all");
            assert_eq!(quit.title, copy_text("confirm_title_quit_stop"));
            assert_eq!(quit.body, copy_text("confirm_body_quit_stop"));
            assert_eq!(quit.confirm, copy_text("confirm_action_quit_stop"));
            assert_confirm_structure("quit", &quit);
        },
    );
}

/// AC-MODAL-37: the `f3-confirm` frame (dialog over its scrim, `Cancel` focused) against its approved baseline;
/// advisory until the baseline is approved.
#[test]
fn ac_modal_37_f3_confirm_golden() {
    case(
        "ac_modal_37_f3_confirm_golden",
        Some("AC-MODAL-37"),
        "f3-confirm",
        "golden",
        || {
            let shot = crate::harness::Scenario::new("f3-confirm").render();
            assert!(
                shot.has_id("dialog") && shot.has_id("dialog.btn:cancel") && shot.has_id("dialog.btn:action"),
                "the dialog is what the golden shows"
            );
            shot.golden();
        },
    );
}
