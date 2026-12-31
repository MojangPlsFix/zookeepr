//! The two side panes as they open and close (`vm::panes`, AC-PANEL-64): each frame of a way, what they take of the window
//! in it, and what stands beside them.

use gpui::{Context, Entity, IntoElement, ParentElement as _, Styled as _, Window, div, px};

use super::{RootView, Session};
use crate::ui::terminal_view::TerminalView;
use crate::ui::titlebar;
use crate::vm::panes::{Pane, Sides, between};
use crate::vm::tabs::CAPTION_BUTTON_WIDTH;

#[derive(Default)]
pub(super) struct Panes {
    pub(super) panel: Pane,
    pub(super) files: Pane,
    /// The panel was toggled: what stands in the strip and the rail without it goes with the end of the way.
    pub(super) toggled: bool,
    /// What they take in the frame being drawn, and of the last one until then.
    pub(super) sides: Sides,
    /// What stood beside them when a way began.
    beside: Option<Beside>,
}

/// Something else there ends a way: it is laid out for its end at once.
#[derive(Clone, PartialEq)]
struct Beside {
    window: (f32, f32, f32),
    env: usize,
    worktree: Option<String>,
    tab: Option<String>,
}

impl Panes {
    pub(super) fn moving(&self) -> bool {
        self.panel.moving() || self.files.moving()
    }

    /// Both are where they were going.
    pub(super) fn end(&mut self) {
        self.panel.end();
        self.files.end();
    }
}

/// Which edge of a pane moves.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Edge {
    Right,
    Left,
}

/// `pane`, `width` px wide, of which `seen` px are in: whole behind its moving `edge`, and cut where it goes.
pub(super) fn cut(pane: impl IntoElement, edge: Edge, width: f32, seen: f32) -> impl IntoElement {
    let whole = div().absolute().top_0().bottom_0().w(px(width)).child(pane);
    let whole = match edge {
        Edge::Right => whole.right_0(),
        Edge::Left => whole.left_0(),
    };
    let place = div().relative().h_full().flex_none().w(px(seen));
    place.overflow_hidden().child(whole)
}

impl RootView {
    /// The terminal in the work area, with no page of the files over it.
    pub(super) fn shown_terminal(&self) -> Option<Entity<TerminalView>> {
        let session = self.session.as_ref().filter(|_| !self.files.shown)?;
        session.mirrors.view(self.active_tab()?)
    }

    /// Before each frame, once it is known which panes are open: they go on, and what depends on their widths follows.
    pub(super) fn move_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let size = window.viewport_size();
        let (width, height, scale) = (f32::from(size.width), f32::from(size.height), window.scale_factor());
        if self.panes.moving() {
            let worktree = self.projects.read(cx).tree().selected_id().map(str::to_owned);
            let beside = Beside {
                window: (width, height, scale),
                env: self.session.as_ref().map_or(0, |s| s.selected),
                worktree,
                tab: self.active_tab().map(str::to_owned),
            };
            if self.panes.beside.get_or_insert_with(|| beside.clone()) != &beside {
                self.panes.end();
            }
        }
        let now = cx.background_executor().now();
        if self.panes.panel.step(now) | self.panes.files.step(now) {
            window.request_animation_frame();
        }
        // Who types goes on in what stays, not in a pane on its way out.
        if self.panes.panel.closing() && self.panel_focus.contains_focused(window, cx)
            || self.panes.files.closing() && self.files.list.read(cx).is_focused(window, cx)
        {
            self.focus_shown(window, cx);
        }
        if !self.panes.moving() {
            self.panes.beside = None;
        }
        if self.panes.toggled && !self.panes.panel.moving() {
            self.panes.toggled = false;
            self.panel_changed(cx);
        }
        self.panes.sides = Sides::of(
            width,
            scale,
            (&self.panes.panel, self.shown_panel_width()),
            (&self.panes.files, self.files.resize.width(self.ui.files.width)),
        );
        let sides = self.panes.sides;
        let chrome = titlebar::chrome(window, cx);
        self.files.list.update(cx, |list, cx| {
            list.place(sides.files_width, sides.files, chrome, cx);
        });
        self.files.page.update(cx, |page, _| page.hold = sides.hold);
        let strip = self.files_strip(cx);
        // The worktree's name in the strip and the rail's search button.
        let instead = 1.0 - self.panes.panel.part();
        if let Some(s) = &self.session {
            s.tabs.update(cx, |tabs, cx| {
                tabs.set_files(strip, cx);
                tabs.set_label_part(instead, cx);
            });
            s.rail.update(cx, |rail, cx| rail.set_search_part(instead, cx));
            if let Some(view) = Self::shown_view(s) {
                view.update(cx, |view, _| view.set_hold(sides.hold));
            }
        }
    }

    fn shown_view(s: &Session) -> Option<gpui::Entity<crate::ui::terminal_view::TerminalView>> {
        s.active.as_deref().and_then(|id| s.mirrors.view(id))
    }

    /// What the sidebar takes of the strip's right end, where the caption buttons stand without it.
    pub(super) fn files_in_strip(&self, cx: &gpui::App) -> f32 {
        let (part, width) = (self.panes.files.part(), self.panes.sides.files_width);
        if part == 0.0 {
            return 0.0;
        }
        let buttons = self
            .session
            .as_ref()
            .is_some_and(|s| s.tabs.read(cx).model().chrome().caption_buttons());
        between(if buttons { 3.0 * CAPTION_BUTTON_WIDTH } else { 0.0 }, width, part)
    }
}
