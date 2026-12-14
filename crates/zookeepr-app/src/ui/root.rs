//! Root layout (M1.U4, D26; `docs/mockups/layout-c3.html`): the persistent environment rail, the collapsible
//! panel, and the work column with the boxed tab strip over one terminal. No right panel and no splits.
//!
//! The slots carry their `ui_id`s and placeholder content; the rail (M1.U16), panel contents (M1.U22, M1.U25),
//! tabs (M1.U13) and terminal (M1.U10) fill them. Until the first snapshot arrives the root paints only
//! `colors.bg`, so the first frame is black (AC-TOK-16). Panel visibility and window bounds live in
//! [`UiState`] and are written to `ui.json` debounced and on close (M1.U3).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Task, Window, WindowBounds, div, px,
};

use crate::ui::{
    fonts, panel,
    projects::{AddProjectView, ProjectsEvent, ProjectsView, PromptEvent},
    test_ids::ui_id,
    theme,
};
use crate::vm::keymap::{self, Chord, Focus, Key, Keymap, Route};
use crate::vm::panel::{self as panel_vm, Press};
use crate::vm::projects::{PathPrompt, ProjectsSource};
use crate::vm::ui_state::{self, Rect, SAVE_DEBOUNCE_MS, UiState, UiStore};

/// `metrics.rail.width`: the rail, excluding its right hairline (D26).
pub const RAIL_WIDTH: f32 = 44.0;
/// `metrics.panel.head_height` = `metrics.strip.height` (R0: both 32 px, hairline at y = 31).
pub const HEAD_HEIGHT: f32 = 32.0;
/// `metrics.panel.head_padding_left` / `head_padding_right`.
pub const HEAD_PADDING_LEFT: f32 = 12.0;
pub const HEAD_PADDING_RIGHT: f32 = 4.0;
/// `metrics.panel.tool`: the panel head tool button.
pub const PANEL_TOOL: f32 = 24.0;
/// `metrics.strip.collapsed_toggle_width` and the collapsed worktree label paddings.
pub const COLLAPSED_TOGGLE_WIDTH: f32 = 32.0;
pub const COLLAPSED_LABEL_PADDING_LEFT: f32 = 4.0;
pub const COLLAPSED_LABEL_PADDING_RIGHT: f32 = 12.0;
/// `metrics.terminal.padding_y` / `padding_x`.
pub const TERM_PADDING_Y: f32 = 12.0;
pub const TERM_PADDING_X: f32 = 16.0;
/// `metrics.icon_box`.
pub const ICON_BOX: f32 = 14.0;
/// `icons.panel_toggle`: Hide/Show panel (Symbols Nerd Font).
pub const PANEL_TOGGLE_ICON: char = '\u{ebf3}';
/// The `type.roles.panel_head` size, the chrome default.
const UI_TEXT_SIZE: f32 = 13.0;
/// The `sidebar.toggle` action id (PLAN §Keybindings).
const SIDEBAR_TOGGLE: &str = "sidebar.toggle";
/// The palette actions the root runs for the panel (AC-PANEL-33) and the project list (M1.U22).
const PANEL_RESET_WIDTH: &str = "panel.reset_width";
const PROJECT_ADD: &str = "project.add";

/// What the root asks of the app: requests for the daemon and selection changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RootEvent {
    /// The add-project prompt was submitted: send `project.add {path}`.
    AddProject(String),
    /// The user selected this project; its tabs fill the strip.
    SelectProject(String),
}

/// The app's root view.
pub struct RootView {
    ui: UiState,
    /// The panel's edge drag (M1.U25); its width shows until release.
    resize: panel_vm::Resize,
    projects: Entity<ProjectsView>,
    /// The add-project path prompt while it is open.
    prompt: Option<Entity<AddProjectView>>,
    /// The state last written (or loaded); `flush` writes only when `ui` differs.
    saved: UiState,
    store: Option<UiStore>,
    save_task: Option<Task<()>>,
    /// The first snapshot arrived: draw the layout instead of the all-bg first frame.
    snapshot: bool,
    keymap: Keymap,
    focus: FocusHandle,
}

impl RootView {
    /// `ui` is the loaded `ui.json`; `store` is `None` where nothing may be persisted (fixtures, tests).
    pub fn new(ui: UiState, store: Option<UiStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.observe_window_bounds(window, |this, window, cx| this.record_bounds(window, cx))
            .detach();
        let mut ui = ui;
        ui.panel.width = panel_vm::restore(ui.panel.width);
        let projects = cx.new(ProjectsView::new);
        cx.subscribe_in(
            &projects,
            window,
            |this, _, event: &ProjectsEvent, window, cx| match event {
                ProjectsEvent::Selected(id) => cx.emit(RootEvent::SelectProject(id.clone())),
                ProjectsEvent::AddRequested => this.open_add_project(PathPrompt::new(), window, cx),
            },
        )
        .detach();
        Self {
            saved: ui.clone(),
            ui,
            resize: panel_vm::Resize::default(),
            projects,
            prompt: None,
            store,
            save_task: None,
            snapshot: false,
            keymap: Keymap::defaults(),
            focus,
        }
    }

    /// The first snapshot arrived: from now on the layout is drawn.
    pub fn show_layout(&mut self, cx: &mut Context<Self>) {
        self.snapshot = true;
        cx.notify();
    }

    pub fn ui_state(&self) -> &UiState {
        &self.ui
    }

    /// The project list, for the app to feed ([`RootView::set_projects`]) and for tests to read.
    pub fn projects(&self) -> &Entity<ProjectsView> {
        &self.projects
    }

    /// Replaces the project list's rows from `source`.
    pub fn set_projects(&mut self, source: &dyn ProjectsSource, cx: &mut Context<Self>) {
        self.projects.update(cx, |projects, cx| projects.refresh(source, cx));
    }

    /// The palette action `id` when the root owns it: `sidebar.toggle`, `panel.reset_width`, `project.add`.
    pub fn run_action(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            SIDEBAR_TOGGLE => self.toggle_panel(cx),
            PANEL_RESET_WIDTH => self.reset_panel_width(cx),
            PROJECT_ADD => self.open_add_project(PathPrompt::new(), window, cx),
            _ => return false,
        }
        true
    }

    /// The panel's width as laid out: the running drag's, the stored one, or 0 while collapsed.
    fn panel_width(&self) -> u32 {
        if self.ui.panel.visible {
            self.resize.width(self.ui.panel.width)
        } else {
            0
        }
    }

    /// Restores the default width (double-click on the handle, `panel.reset_width`) and persists it.
    pub fn reset_panel_width(&mut self, cx: &mut Context<Self>) {
        self.resize.cancel();
        if let Some(width) = panel_vm::reset(self.ui.panel.width) {
            self.ui.panel.width = width;
            self.changed(cx);
        }
        cx.notify();
    }

    fn resize_press(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let x = f32::from(event.position.x);
        if self.resize.press(event.click_count, x, self.ui.panel.width) == Press::Reset {
            self.reset_panel_width(cx);
        }
    }

    fn resize_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.resize.active() {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            // The release happened where no event reached us.
            self.finish_resize(cx);
        } else if self.resize.moved(f32::from(event.position.x)) {
            cx.notify();
        }
    }

    fn resize_release(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.finish_resize(cx);
    }

    /// Ends the drag: the final width is stored and written once (debounced) when it differs from the stored one.
    fn finish_resize(&mut self, cx: &mut Context<Self>) {
        if !self.resize.active() {
            return;
        }
        if let Some(width) = self.resize.release(self.ui.panel.width) {
            self.ui.panel.width = width;
            self.changed(cx);
        }
        cx.notify();
    }

    /// Opens the add-project path prompt and focuses its field.
    fn open_add_project(&mut self, prompt: PathPrompt, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| AddProjectView::new(prompt, window, cx));
        cx.subscribe_in(&view, window, |this, _, event: &PromptEvent, window, cx| {
            if let PromptEvent::Submit(path) = event {
                cx.emit(RootEvent::AddProject(path.clone()));
            }
            this.close_prompt(window, cx);
        })
        .detach();
        window.focus(&gpui::Focusable::focus_handle(&view, cx), cx);
        self.prompt = Some(view);
        cx.notify();
    }

    /// Closes the prompt and returns focus to the root, the invoker of a palette step.
    fn close_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// `project.add` refused `path`: the prompt opens again with `message` under the field.
    pub fn add_project_failed(&mut self, path: &str, message: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_add_project(PathPrompt::failed(path, message), window, cx);
    }

    pub fn set_keymap(&mut self, keymap: Keymap) {
        self.keymap = keymap;
    }

    /// `sidebar.toggle` / `panel.head.hide` / `tabs.show_panel`: collapses or restores the panel; the rail stays.
    pub fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        self.resize.cancel();
        self.ui.panel.visible = !self.ui.panel.visible;
        self.changed(cx);
        cx.notify();
    }

    /// Takes the window's current restore bounds into the state (on open and on every move or resize).
    pub fn record_bounds(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (bounds, maximized) = match window.window_bounds() {
            WindowBounds::Windowed(b) => (b, false),
            WindowBounds::Maximized(b) => (b, true),
            WindowBounds::Fullscreen(b) => (b, false),
        };
        let geometry = ui_state::geometry(
            Rect {
                x: f32::from(bounds.origin.x),
                y: f32::from(bounds.origin.y),
                w: f32::from(bounds.size.width),
                h: f32::from(bounds.size.height),
            },
            maximized,
        );
        if self.ui.window != Some(geometry) {
            self.ui.window = Some(geometry);
            self.changed(cx);
        }
    }

    /// Schedules one debounced write for a burst of changes.
    fn changed(&mut self, cx: &mut Context<Self>) {
        if self.store.is_none() || self.save_task.is_some() {
            return;
        }
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SAVE_DEBOUNCE_MS))
                .await;
            // The view may be gone (window closed); its close handler already flushed.
            let _ = this.update(cx, |this, _| {
                this.save_task = None;
                this.flush();
            });
        }));
    }

    /// Writes `ui.json` now when the state changed since the last write.
    pub fn flush(&mut self) {
        if self.ui == self.saved {
            return;
        }
        let Some(store) = &self.store else { return };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        match store.save(&self.ui, now) {
            Ok(()) => self.saved = self.ui.clone(),
            Err(e) => eprintln!("zookeepr-app: {e}"),
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let Some(key) = Key::parse(&stroke.key) else { return };
        let chord = Chord {
            ctrl: stroke.modifiers.control,
            shift: stroke.modifiers.shift,
            alt: stroke.modifiers.alt,
            key,
        };
        if let Route::Global(id) = keymap::dispatch(&self.keymap, false, Focus::Terminal, chord)
            && self.run_action(id, window, cx)
        {
            cx.stop_propagation();
        }
    }

    fn tool(&self, id: &'static str, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        ui_id(
            div()
                .id(id)
                .w(px(width))
                .h(px(PANEL_TOOL))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme::MUTED)
                .child(
                    // Symbols Nerd Font cannot be a primary font (D28): the glyph comes from Geist's fallback.
                    div()
                        .font(fonts::ui_font(400))
                        .text_size(px(ICON_BOX))
                        .line_height(px(ICON_BOX))
                        .child(PANEL_TOGGLE_ICON.to_string()),
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(cx))),
            id,
        )
    }

    fn panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        panel::slot(
            self.panel_width(),
            self.tool("panel.head.hide", PANEL_TOOL, cx),
            self.projects.clone(),
        )
    }

    fn strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut strip = div()
            .w_full()
            .h(px(HEAD_HEIGHT))
            .flex_none()
            .flex()
            .border_b(px(theme::HAIRLINE))
            .border_color(theme::LINE);
        if !self.ui.panel.visible {
            strip = strip.child(ui_id(
                div()
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .pl(px(COLLAPSED_LABEL_PADDING_LEFT))
                    .pr(px(COLLAPSED_LABEL_PADDING_RIGHT))
                    .border_r(px(theme::HAIRLINE))
                    .border_color(theme::LINE)
                    .child(self.tool("tabs.show_panel", COLLAPSED_TOGGLE_WIDTH, cx)),
                "tabs.worktree",
            ));
        }
        ui_id(strip, "tabs")
    }
}

impl EventEmitter<RootEvent> for RootView {}

impl Render for RootView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .id("window.root")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .bg(theme::BG);
        if !self.snapshot {
            return ui_id(root, "window.root");
        }
        let mut row = root
            .relative()
            .on_mouse_move(cx.listener(Self::resize_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::resize_release))
            .flex()
            .flex_row()
            .text_color(theme::FG)
            .font(fonts::ui_font(400))
            .text_size(px(UI_TEXT_SIZE))
            .child(ui_id(div().w(px(RAIL_WIDTH)).h_full().flex_none(), "rail"))
            .child(div().w(px(theme::HAIRLINE)).h_full().flex_none().bg(theme::LINE));
        if self.ui.panel.visible {
            row = row.child(self.panel(cx));
        }
        let work = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(self.strip(cx))
            .child(ui_id(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .py(px(TERM_PADDING_Y))
                    .px(px(TERM_PADDING_X)),
                "term",
            ));
        row = row.child(work);
        if self.ui.panel.visible {
            row = row.child(panel::resize_handle(
                self.panel_width(),
                cx.listener(Self::resize_press),
            ));
        }
        if let Some(prompt) = &self.prompt {
            row = row.child(prompt.clone());
        }
        ui_id(row, "window.root")
    }
}
