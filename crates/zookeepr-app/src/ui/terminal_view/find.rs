//! Find in the terminal (AC-TERM-17 to 20): the line over the terminal, the turns of its search and the marks it paints.
//!
//! The mirror searches itself (`zookeepr_vt::find`). A turn reads one page of the scrollback and then lets input,
//! output and painting run; the marks are read again before a frame whenever the terminal changed. A hidden view drops
//! its search and starts it again when it is shown; a closed line leaves nothing behind.

use gpui::{AnyElement, AppContext as _, Context, Focusable as _, KeyDownEvent, Subscription, Window};
use zookeepr_vt::{Error, find::Toward, text::Scroll};

use super::{TerminalView, report, yield_now};
use crate::ui::{
    find_line::{self, Ids, Line, Stops},
    grid_paint::{PADDING_X, PADDING_Y},
    root::UiZoom,
    text_input::{TextInput, TextInputEvent, TextInputStyle},
};
use crate::vm::find;
use crate::vm::terminal_input::{ALT_SCREEN, Span};

const IDS: Ids = Ids {
    line: "term.find",
    icon: "term.find.icon",
    input: "term.find.input",
    count: "term.find.count",
    up: "term.find.older",
    down: "term.find.newer",
};

/// The open line.
pub(super) struct FindLine {
    stops: Stops,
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
    /// `edit.find`: opens the line, or goes back into it, with its text selected: what is selected in the terminal, else what
    /// it was.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = match self.term.selection_format_alloc() {
            // He is in the line already.
            _ if self.find_focused(window, cx) => None,
            Ok(selected) => selected,
            Err(e) => {
                report(Err(e));
                None
            }
        };
        let input = match &self.find {
            Some(line) => line.stops.input.clone(),
            None => {
                let input = cx.new(|cx| TextInput::new(find::PLACEHOLDER, TextInputStyle::field(), cx).tab_stop());
                let changed = cx.subscribe(&input, |this, _, _: &TextInputEvent, cx| this.find_text(cx));
                self.find = Some(FindLine {
                    stops: Stops::new(input.clone(), cx),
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
        input.update(cx, |input, cx| {
            if let Some(text) = selected.as_deref().and_then(find::begins_with) {
                input.set_text(text, window, cx);
            }
            input.select_all_text(window, cx);
        });
        window.focus(&input.focus_handle(cx), cx);
        cx.notify();
    }

    /// Whether the find line is open.
    pub fn finds(&self) -> bool {
        self.find.is_some()
    }

    /// Whether the line is open and has the keyboard focus.
    pub fn find_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.find.as_ref().is_some_and(|line| line.stops.focused(window, cx))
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
        let text = if self.visible {
            line.stops.input.read(cx).text()
        } else {
            ""
        };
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
            line.stops.input.update(cx, |input, cx| {
                input.set_placeholder(find::placeholder(full_screen), cx)
            });
        }
        line.marks.clear();
        line.current.clear();
        line.count.clear();
        line.matched = false;
        // Between two rows a part of one more shows.
        let below = self.cut > 0.0;
        let Some(found) = self.term.found_in_view(below)? else {
            return Ok(());
        };
        let shown = (self.grid.0, self.grid.1 + u16::from(below));
        line.count = find::count(found, full_screen);
        line.matched = found.total > 0;
        line.marks = find::spans(&found.matches, shown);
        line.current = find::spans(found.current.as_slice(), shown);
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
        let cell = self.cells.map_or(find_line::HEIGHT, |c| f32::from(c.grid.cell.height));
        let covered = ((self.covers.0 - PADDING_Y) / cell).ceil().max(0.0) as u64;
        if let Some(top) = find::reveal(rows, self.term.scrollbar()?, covered) {
            self.scroll_to(Scroll::Row(top))?;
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

    /// The line, at the top right of the terminal: the program keeps its size.
    pub(super) fn find_line(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.covers.0 = 0.0;
        let line = self.find.as_ref()?;
        let shown = Line {
            ids: &IDS,
            stops: &line.stops,
            count: &line.count,
            matched: line.matched,
            tips: [find::TOOLTIP_OLDER, find::TOOLTIP_NEWER],
        };
        let view = cx.entity();
        let step = move |up: bool, _: &mut Window, cx: &mut gpui::App| {
            let toward = if up { Toward::Older } else { Toward::Newer };
            view.update(cx, |view, cx| view.find_toward(toward, cx));
        };
        let drawn = find_line::find_line(&shown, (0.0, PADDING_X), window, cx, cx.listener(Self::find_key), step);
        self.covers.0 = UiZoom::get(cx).scaled(find_line::HEIGHT);
        Some(drawn)
    }
}
