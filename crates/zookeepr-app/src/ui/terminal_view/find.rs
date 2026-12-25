//! Find in the terminal (AC-TERM-17 to 20): the line over the terminal, the turns of its search and the marks it paints.
//!
//! The mirror searches itself (`zookeepr_vt::find`). A turn reads one page of the scrollback and then lets input,
//! output and painting run; the marks are read again before a frame whenever the terminal changed. A hidden view drops
//! its search and starts it again when it is shown; a closed line leaves nothing behind.

use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement as _, KeyDownEvent, MouseButton, ParentElement as _, Role, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use zookeepr_vt::{Error, find::Toward, text::Scroll};

use super::{TerminalView, report, yield_now};
use crate::icons::Icon;
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    fonts::ui_font,
    grid_paint::{PADDING_X, PADDING_Y},
    icons::icon,
    root::UiZoom,
    tabs::{keep_focus, tooltip},
    test_ids::{ui_focus_id, ui_id},
    text_input::{TextInput, TextInputEvent, TextInputStyle},
    theme,
};
use crate::vm::a11y::{Name, activates};
use crate::vm::find;
use crate::vm::terminal_input::{ALT_SCREEN, Span};

/// The project filter's line (`ui/panel_filter.rs`): its height and text; the search row's glyph and gap.
const HEIGHT: f32 = 28.0;
const TEXT_SIZE: f32 = 13.0;
const ICON_BOX: f32 = 14.0;
const GAP: f32 = 8.0;
/// `metrics.panel.tool` and its icon: the buttons beside the count.
const TOOL: f32 = 24.0;
const TOOL_ICON: f32 = 16.0;
/// `metrics.panel.head_padding_right`: from the last button to the edge, as in the panel head.
const TOOL_END: f32 = 4.0;
/// The tooltips' width, less in a narrow terminal.
const WIDTH: f32 = 360.0;

/// The open line.
pub(super) struct FindLine {
    input: Entity<TextInput>,
    older: FocusHandle,
    newer: FocusHandle,
    count: String,
    /// There is a match to step to.
    matched: bool,
    full_screen: bool,
    /// The marks in the viewport, and the match stepped to.
    pub(super) marks: Vec<Span>,
    pub(super) current: Vec<Span>,
    /// Turns of the search are queued.
    turning: bool,
    /// Steps asked for before the scrollback was read: they need every match.
    steps: Vec<Toward>,
    _changed: Subscription,
}

impl TerminalView {
    /// `edit.find`: opens the line, or goes back into it with its text selected.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = match &self.find {
            Some(line) => line.input.clone(),
            None => {
                let input = cx.new(|cx| TextInput::new(find::PLACEHOLDER, TextInputStyle::field(), cx).tab_stop());
                let changed = cx.subscribe(&input, |this, _, _: &TextInputEvent, cx| this.find_text(cx));
                self.find = Some(FindLine {
                    input: input.clone(),
                    older: cx.focus_handle(),
                    newer: cx.focus_handle(),
                    count: String::new(),
                    matched: false,
                    full_screen: false,
                    marks: Vec::new(),
                    current: Vec::new(),
                    turning: false,
                    steps: Vec::new(),
                    _changed: changed,
                });
                input
            }
        };
        input.update(cx, |input, cx| input.select_all_text(window, cx));
        window.focus(&input.focus_handle(cx), cx);
        cx.notify();
    }

    /// Whether the find line is open.
    pub fn finds(&self) -> bool {
        self.find.is_some()
    }

    /// Whether the line is open and has the keyboard focus.
    pub fn find_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.find.as_ref().is_some_and(|line| {
            let stops = [&line.input.focus_handle(cx), &line.older, &line.newer];
            stops.into_iter().any(|stop| stop.is_focused(window))
        })
    }

    /// The count the line shows, `None` while it is closed.
    pub fn find_count(&self) -> Option<&str> {
        self.find.as_ref().map(|line| line.count.as_str())
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        report(self.term.find(""));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Searches for the line's text from the start: it changed, or the mirror is a new one or shown again.
    pub(super) fn find_text(&mut self, cx: &mut Context<Self>) {
        let Some(line) = &mut self.find else { return };
        line.steps.clear();
        let text = if self.visible { line.input.read(cx).text() } else { "" };
        report(self.term.find(text));
        cx.notify();
    }

    /// The view is hidden: its search ends, so output it does not show costs nothing more.
    pub(super) fn pause_find(&mut self) {
        if self.find.is_some() {
            report(self.term.find(""));
        }
    }

    /// Reads what was found for the coming frame, and queues the turns that find the rest.
    pub(super) fn refresh_find(&mut self, cx: &mut Context<Self>) {
        if self.find.is_some() {
            report(self.read_found(cx));
        }
    }

    fn read_found(&mut self, cx: &mut Context<Self>) -> Result<(), Error> {
        let full_screen = self.any_mode(&ALT_SCREEN)?;
        let Some(line) = &mut self.find else { return Ok(()) };
        if line.full_screen != full_screen {
            line.full_screen = full_screen;
            line.input.update(cx, |input, cx| {
                input.set_placeholder(find::placeholder(full_screen), cx)
            });
        }
        line.marks.clear();
        line.current.clear();
        line.count.clear();
        line.matched = false;
        let Some(found) = self.term.found()? else { return Ok(()) };
        line.count = find::count(found, full_screen);
        line.matched = found.total > 0;
        line.marks = find::spans(&found.matches, self.grid);
        line.current = find::spans(found.current.as_slice(), self.grid);
        if found.reading() {
            self.queue_find(cx);
        }
        Ok(())
    }

    /// Runs the search to its end, one turn at a time.
    fn queue_find(&mut self, cx: &mut Context<Self>) {
        let Some(line) = &mut self.find else { return };
        if std::mem::replace(&mut line.turning, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                yield_now().await;
                // The view may be gone, and its search with it.
                if !matches!(this.update(cx, |this, cx| this.find_turn(cx)), Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// One turn; true while there is more to read.
    fn find_turn(&mut self, cx: &mut Context<Self>) -> bool {
        let more = self.term.find_step().unwrap_or_else(|e| {
            report(Err(e));
            false
        });
        let Some(line) = &mut self.find else { return false };
        line.turning = more;
        if !more {
            for toward in std::mem::take(&mut line.steps) {
                report(self.step_find(toward));
            }
            cx.notify();
        }
        more
    }

    fn step_find(&mut self, toward: Toward) -> Result<(), Error> {
        let Some(rows) = self.term.find_select(toward)? else {
            return Ok(());
        };
        if let Some(top) = find::reveal(rows, self.term.scrollbar()?, self.find_covers) {
            self.term.scroll_viewport(Scroll::Row(top))?;
        }
        Ok(())
    }

    fn find_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, m) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        if key == "escape" && !m.modified() {
            cx.stop_propagation();
            self.close_find(window, cx);
            self.find_escape = true;
        } else if let Some(toward) = find::step(key, m.shift, m.control || m.alt || m.platform) {
            cx.stop_propagation();
            self.find_toward(toward, cx);
        }
    }

    /// The step a key or a button asks for.
    fn find_toward(&mut self, toward: Toward, cx: &mut Context<Self>) {
        // Whether there is more to read shows only once the text was looked for.
        self.refresh_find(cx);
        match &mut self.find {
            Some(line) if line.turning => line.steps.push(toward),
            _ => report(self.step_find(toward)),
        }
        cx.notify();
    }

    /// The button that steps `toward`, drawn like the panel head's; off without a match, and no stop then.
    fn find_button(&self, toward: Toward, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let line = self.find.as_ref()?;
        let (id, tip, glyph, handle) = match toward {
            Toward::Older => ("term.find.older", find::TOOLTIP_OLDER, Icon::ChevronUp, &line.older),
            Toward::Newer => ("term.find.newer", find::TOOLTIP_NEWER, Icon::ChevronDown, &line.newer),
        };
        let focused = handle.is_focused(window);
        let name = Name::of(tip);
        let button = div()
            .id(id)
            .role(Role::Button)
            .aria_label(name.label)
            .when_some(name.chord, |d, keys| d.aria_keyshortcuts(keys.replace(',', "")))
            .track_focus(&handle.clone().tab_stop(line.matched))
            .relative()
            .flex_none()
            .size(px(TOOL))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(theme::RADIUS_MAX))
            .child(icon(
                glyph,
                TOOL_ICON,
                if line.matched { theme::MUTED } else { theme::FAINT },
            ))
            .when(focused && window.last_input_was_keyboard(), |d| {
                d.child(theme::focus_ring(window))
            })
            .tooltip(move |_, cx| tooltip(tip, cx))
            .when(line.matched, |d| {
                d.hover(|s| s.bg(theme::FILL_HOVER))
                    // Enter and Space act on key down; GPUI's key-up click for them is ignored.
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        if !event.is_keyboard() {
                            this.find_toward(toward, cx);
                        }
                    }))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if activates(&event.keystroke.key, !event.keystroke.modifiers.modified()) {
                            cx.stop_propagation();
                            this.find_toward(toward, cx);
                        }
                    }))
            });
        Some(ui_focus_id(keep_focus(button), id, focused).into_any_element())
    }

    /// The line, at the top right of the terminal: it covers as little of it as a field can, and the program keeps
    /// its size.
    pub(super) fn find_line(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let line = self.find.as_ref()?;
        let zoom = UiZoom::get(cx);
        let height = zoom.scaled(HEIGHT);
        let focused = line.input.focus_handle(cx).is_focused(window);
        let count = div()
            .flex_none()
            .whitespace_nowrap()
            .text_color(theme::MUTED)
            .child(line.count.clone());
        // A popover's edges to the text beside it, and the search fields' one line below.
        let edges = theme::Sides {
            top: false,
            bottom: false,
            ..theme::Sides::ALL
        };
        let below = if focused { theme::FG } else { theme::LINE_STRONG };
        let field = div()
            .relative()
            .h(px(height))
            .pl(px(GAP))
            .pr(px(TOOL_END))
            .flex()
            .items_center()
            .gap(px(GAP))
            .bg(theme::BG)
            .font(ui_font(400))
            .text_size(px(zoom.scaled(TEXT_SIZE)))
            .occlude()
            // A press here is not one in the terminal behind it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(Self::find_key))
            .child(ui_id(icon(Icon::Search, ICON_BOX, theme::MUTED), "term.find.icon"))
            .child(ui_focus_id(
                div().flex_1().min_w_0().child(line.input.clone()),
                "term.find.input",
                focused,
            ))
            .child(ui_id(count, "term.find.count"))
            .child(
                div().flex().flex_none().children(
                    [Toward::Older, Toward::Newer]
                        .map(|to| self.find_button(to, window, cx))
                        .into_iter()
                        .flatten(),
                ),
            )
            .hairlines(edges, theme::LINE_STRONG, window)
            .hairlines(theme::Sides::BOTTOM, below, window);
        let cell = self.cells.map_or(HEIGHT, |c| f32::from(c.grid.cell.height));
        self.find_covers = ((height - PADDING_Y) / cell).ceil().max(0.0) as u64;
        Some(
            div()
                .absolute()
                .top_0()
                .right(px(PADDING_X))
                .left(px(PADDING_X))
                .flex()
                .justify_end()
                .child(ui_id(div().w(px(WIDTH)).max_w_full().child(field), "term.find"))
                .into_any_element(),
        )
    }
}
