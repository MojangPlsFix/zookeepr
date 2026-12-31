//! Zoom (D30a, M1.U8), the panel's width and visibility, the keymap, and the window bounds and `ui.json` writes
//! (M1.U3).

use std::time::Duration;

use gpui::{
    AnyElement, Context, CursorStyle, IntoElement as _, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Window, WindowBounds,
};

use super::front::ByItself as _;
use super::{RootView, UiZoom, to_u16};
use crate::ui::{motion, panel};
use crate::vm::keymap::{KeyLayout, Keymap};
use crate::vm::metrics::{CellMetrics, ZoomState, ZoomTarget};
use crate::vm::panel::Press;
use crate::vm::ui_state::{Rect, SAVE_DEBOUNCE_MS};
use crate::vm::zoom_indicator;
use crate::vm::{panel as panel_vm, ui_state};

impl RootView {
    /// Both zoom levels as stored (clamped to the table).
    pub fn zoom(&self) -> ZoomState {
        self.ui.zoom_state()
    }

    /// The terminal cell of `config [terminal]` at the current terminal zoom, in whole px at scale 1 (advance,
    /// height): the font every terminal view is given.
    pub fn terminal_cell(&self) -> Option<(u32, u32)> {
        CellMetrics::terminal(self.font, self.ui.zoom_state().terminal, 1.0).map(|m| (m.advance, m.height))
    }

    /// The terminal cell in the device pixels of the window, which the cores tell the programs; that of
    /// [`RootView::terminal_cell`] before there is a window.
    pub(super) fn device_cell(&self) -> [u16; 2] {
        let (font, zoom, scale) = self.measured;
        let cell = CellMetrics::terminal(font, zoom, scale).map_or((8, 17), |m| (m.advance, m.height));
        [to_u16(cell.0), to_u16(cell.1)]
    }

    /// Tells the cores a cell's size when the font, the zoom or the window's scale changed it.
    pub(super) fn sync_cell(&mut self, scale: f32) {
        let of = (self.font, self.ui.zoom_state().terminal, scale);
        if self.measured == of {
            return;
        }
        self.measured = of;
        let cell = self.device_cell();
        let Some(s) = self.session.as_mut() else { return };
        // The size the terminals will have, so that the cores wait for it instead of telling the programs twice.
        s.area
            .set(s.area.get().map(|(width, height, _)| (width, height, scale)));
        let grid = s.attach_grid(of.0, of.1);
        for conn in &mut s.envs {
            conn.set_cell(cell, [grid.0, grid.1]);
        }
    }

    /// `Ctrl+wheel` over a terminal: `steps` zoom steps on the terminal level (positive zooms in).
    pub fn zoom_terminal_by(&mut self, steps: i32, cx: &mut Context<Self>) {
        self.change_zoom(cx, |zoom| zoom.step(ZoomTarget::Terminal, steps));
    }

    /// Applies `change` to the zoom levels; a change reaches the terminal views and the chrome and is written to
    /// `ui.json` (debounced). A new terminal level shows the zoom pill and the strip's label.
    pub(super) fn change_zoom(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut ZoomState) -> bool) {
        let before = self.ui.zoom_state();
        let mut zoom = before;
        if !change(&mut zoom) {
            return;
        }
        self.ui.set_zoom_state(zoom);
        cx.set_global(UiZoom(zoom.ui));
        if let Some(s) = self.session.as_mut() {
            s.mirrors.set_font(self.font, zoom.terminal, cx);
            s.tabs.update(cx, |tabs, cx| {
                tabs.set_zoom(zoom.terminal, cx);
                cx.notify();
            });
            s.rail.update(cx, |_, cx| cx.notify());
        }
        if let Some(step) = zoom_indicator::pill_after(before.terminal, zoom.terminal) {
            self.show_zoom_pill(step, cx);
        }
        self.projects.update(cx, |_, cx| cx.notify());
        self.changed(cx);
        cx.notify();
    }

    /// The panel's width where it stands or is going: the running drag's, the stored one, or 0 while collapsed.
    pub(super) fn panel_width(&self) -> u32 {
        if self.panel_shown() {
            self.shown_panel_width()
        } else {
            0
        }
    }

    /// The panel's width while it is drawn (also on its way out): the running drag's or the stored one, less
    /// in a window too narrow for it (AC-TABS-27).
    pub(super) fn shown_panel_width(&self) -> u32 {
        let width = self.resize.width(self.ui.panel.width);
        self.panel_room.map_or(width, |room| width.min(room))
    }

    /// Whether the panel is drawn: shown (`ui.json`) and the window has room for it.
    pub(super) fn panel_shown(&self) -> bool {
        self.ui.panel.visible && self.panel_room.is_some()
    }

    /// Whether the window is too narrow for the panel, which collapsed on its own (AC-TABS-27): the show-panel tool
    /// is not drawn and the actions that show the panel do nothing until the window widens.
    pub(super) fn squeezed(&self) -> bool {
        self.panel_room.is_none()
    }

    /// Before each frame: the panel gives way to the work column's minimum, narrowing down to its minimum width,
    /// then collapsing; the strip and the rail follow when that changes. A drag under it ends.
    pub(super) fn fit_panel(&mut self, window: &Window, cx: &mut Context<Self>) {
        let work_min = panel_vm::work_min_width(crate::ui::titlebar::chrome(window, cx));
        let room = panel_vm::room(f32::from(window.viewport_size().width), work_min);
        let squeezes = room.is_some() != self.panel_room.is_some();
        self.panel_room = room;
        self.panes.panel.set(self.panel_shown());
        if !squeezes {
            return;
        }
        self.resize.cancel();
        self.cancel_section_drag(cx);
        self.panel_changed(cx);
    }

    /// The panel came or went: the strip's collapsed-panel label and the rail's search button follow.
    pub(super) fn panel_changed(&mut self, cx: &mut Context<Self>) {
        self.sync_rail_search(cx);
        let label = self.worktree_label(cx);
        let toggle = !self.squeezed();
        if let Some(s) = self.session.as_mut() {
            s.strip.worktree_label = label;
            s.strip.panel_toggle = toggle;
            let input = s.strip.clone();
            s.tabs.update(cx, |tabs, cx| tabs.set_input(input, cx));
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

    pub(super) fn resize_press(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.panes.end();
        let x = f32::from(event.position.x);
        if self.resize.press(event.click_count, x, self.shown_panel_width()) == Press::Reset {
            self.reset_panel_width(cx);
        }
    }

    pub(super) fn resize_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.section_move(event, cx);
        if event.pressed_button != Some(MouseButton::Left) {
            self.files_resize_end(cx);
        } else if self.files_resize_move(f32::from(event.position.x)) {
            cx.notify();
        }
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

    /// The pointer layer of a running drag of the panel's width or a section splitter (`panel::drag_layer`), drawn
    /// over the whole window; `None` while no drag runs.
    pub(super) fn drag_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let cursor = if self.resize.active() || self.files_resizing() {
            CursorStyle::ResizeColumn
        } else if self.section_dragging(cx) {
            CursorStyle::ResizeRow
        } else {
            return None;
        };
        Some(
            panel::drag_layer(
                cursor,
                cx.listener(Self::resize_move),
                cx.listener(Self::resize_release),
            )
            .into_any_element(),
        )
    }

    pub(super) fn resize_release(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.section_release(cx);
        self.files_resize_end(cx);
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

    /// The keyboard layout changed (or a test sets one): the keymap matches the keys as they arrive on `layout`
    /// (PLAN §Keybindings, layout rule).
    pub fn set_key_layout(&mut self, layout: KeyLayout, cx: &mut Context<Self>) {
        let keymap = laid_out(self.keymap.clone(), layout);
        self.set_keymap(keymap, cx);
    }

    pub fn set_keymap(&mut self, keymap: Keymap, cx: &mut Context<Self>) {
        if let Some(s) = self.session.as_mut() {
            s.mirrors.set_keymap(&keymap, cx);
        }
        self.projects.update(cx, |p, cx| p.set_keymap(keymap.clone(), cx));
        self.keymap = keymap;
        self.files_keymap(cx);
        self.refresh_nav(cx);
        self.sync_rail_search(cx);
        cx.notify();
    }

    /// `sidebar.toggle` / `panel.head.hide` / `tabs.show_panel`: collapses or restores the panel; the rail stays.
    pub fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        if self.squeezed() {
            return;
        }
        self.resize.cancel();
        self.cancel_section_drag(cx);
        self.ui.panel.visible = !self.ui.panel.visible;
        self.panes.panel.turn(self.ui.panel.visible, motion::moves(cx));
        self.panes.toggled = true;
        self.changed(cx);
        self.panel_changed(cx);
        cx.notify();
    }

    /// The current worktree's name, shown before the tabs while the panel is collapsed or on its way. Without one the show-panel tool
    /// still stands there: it is the way back.
    pub(super) fn worktree_label(&self, cx: &gpui::App) -> Option<String> {
        if self.panel_shown() && !self.panes.panel.moving() {
            return None;
        }
        let projects = self.projects.read(cx);
        let name = projects.tree().selected().map(|w| w.display_name().to_owned());
        name.or_else(|| (!self.squeezed()).then(String::new))
    }

    /// Takes the window's current restore bounds into the state (on open and on every move or resize).
    pub fn record_bounds(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let full_screen = window.is_fullscreen();
        if std::mem::replace(&mut self.full_screen, full_screen) != full_screen {
            // The strip's caption buttons go and come back.
            self.refresh_tabs(window, cx);
        }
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
    pub(super) fn changed(&mut self, cx: &mut Context<Self>) {
        if self.store.is_none() || self.save_task.is_some() {
            return;
        }
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SAVE_DEBOUNCE_MS))
                .await;
            // The root may be gone; it saved everything when the app quit.
            let _ = this.by_itself(cx, |this, cx| {
                this.save_task = None;
                this.save_due(this.now_ms(cx), cx);
            });
        }));
    }
}

/// `keymap` matched on `layout`, a binding that loses its key there logged like a `[keys]` conflict.
pub(super) fn laid_out(keymap: Keymap, layout: KeyLayout) -> Keymap {
    let (keymap, warnings) = keymap.with_layout(layout);
    for warning in warnings {
        tracing::warn!("keyboard layout: {warning:?}");
    }
    keymap
}
