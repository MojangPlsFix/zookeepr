//! Find in the terminal (AC-TERM-17 to 20): the line over the terminal, the turns of its search and the marks it paints.
//!
//! The mirror searches itself (`zookeepr_vt::find`). A turn reads one page of the scrollback and then lets input,
//! output and painting run; the marks are read again before a frame whenever the terminal changed. A hidden view drops
//! its search and starts it again when it is shown; a closed line leaves nothing behind.

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement as _,
    KeyDownEvent, MouseButton, ParentElement as _, Styled as _, Subscription, Window, div, px,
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
    test_ids::{ui_focus_id, ui_id},
    text_input::{TextInput, TextInputEvent, TextInputStyle},
    theme,
};
use crate::vm::find;
use crate::vm::terminal_input::{ALT_SCREEN, Span};

/// The project filter's line (`ui/panel_filter.rs`): its height and text; the search row's glyph and gap.
const HEIGHT: f32 = 28.0;
const TEXT_SIZE: f32 = 13.0;
const ICON_BOX: f32 = 14.0;
const GAP: f32 = 8.0;
/// The tooltips' width, half of it in a narrow terminal.
const WIDTH: f32 = 360.0;

/// The open line.
pub(super) struct FindLine {
    input: Entity<TextInput>,
    count: String,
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
                let input = cx.new(|cx| TextInput::new(find::PLACEHOLDER, TextInputStyle::field(), cx));
                let changed = cx.subscribe(&input, |this, _, _: &TextInputEvent, cx| this.find_text(cx));
                self.find = Some(FindLine {
                    input: input.clone(),
                    count: String::new(),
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

    /// Whether the line is open and has the keyboard focus.
    pub fn find_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.find
            .as_ref()
            .is_some_and(|line| line.input.focus_handle(cx).is_focused(window))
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
        let Some(found) = self.term.found()? else { return Ok(()) };
        line.count = find::count(found, full_screen);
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
            // Whether there is more to read shows only once the text was looked for.
            self.refresh_find(cx);
            match &mut self.find {
                Some(line) if line.turning => line.steps.push(toward),
                _ => report(self.step_find(toward)),
            }
            cx.notify();
        }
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
            .px(px(GAP))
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
