//! The find line over the page: `Ctrl+F`, or the chord that finds in the terminal. What it looks for and where that is are
//! `vm/files/state/sought.rs`'s; what is on the page marks it.

use gpui::{AnyElement, AppContext as _, Context, Focusable as _, KeyDownEvent, Subscription, Window};

use super::super::hub::HubEvent;
use super::super::look;
use super::FilesPage;
use crate::ui::find_line::{self, Ids, Line, Stops};
use crate::ui::root::UiZoom;
use crate::ui::text_input::{TextInput, TextInputEvent, TextInputStyle};
use crate::vm::files::state::Page;
use crate::vm::files::state::shown::Look;
use crate::vm::find;

const IDS: Ids = Ids {
    line: "page.find",
    icon: "page.find.icon",
    input: "page.find.input",
    count: "page.find.count",
    up: "page.find.prev",
    down: "page.find.next",
};

/// The key that opens it on the page, where no program waits for keys, with Ctrl.
pub(super) const KEY: &str = "f";

pub(super) struct Finding {
    stops: Stops,
    _changed: Subscription,
}

impl FilesPage {
    /// Opens the line, or goes back into it, with its text selected: what is selected on the page, else what it was.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.hub.read(cx).files().can_look() {
            self.hub
                .update(cx, |_, cx| cx.emit(HubEvent::Say(find::NO_TEXT.to_owned())));
            return;
        }
        let selected = match self.finds(window, cx) {
            true => None,
            false => self.selection(cx),
        };
        let place = match self.hub.read(cx).files().page() {
            Some(Page::Changes) => find::IN_CHANGES,
            _ => find::IN_FILE,
        };
        let input = match &self.find {
            Some(open) => open.stops.input.clone(),
            None => {
                let input = cx.new(|cx| TextInput::new(place, TextInputStyle::field(), cx).tab_stop());
                let changed = cx.subscribe(&input, |this, input, _: &TextInputEvent, cx| {
                    let text = input.read(cx).text().to_owned();
                    this.hub
                        .update(cx, |hub, cx| hub.act(cx, |files, _| files.look_for(&text)));
                });
                self.find = Some(Finding {
                    stops: Stops::new(input.clone(), cx),
                    _changed: changed,
                });
                input
            }
        };
        input.update(cx, |input, cx| {
            if let Some(text) = selected.as_deref().and_then(find::begins_with) {
                input.set_text(text, window, cx);
            }
            input.set_placeholder(place, cx);
            input.select_all_text(window, cx);
        });
        window.focus(&input.focus_handle(cx), cx);
        cx.notify();
    }

    /// Whether the keyboard is in the open line.
    pub(super) fn finds(&self, window: &Window, cx: &gpui::App) -> bool {
        self.find.as_ref().is_some_and(|open| open.stops.focused(window, cx))
    }

    /// Closes the line; false when there is none.
    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let focused = self.finds(window, cx);
        if self.find.take().is_none() {
            return false;
        }
        self.hub
            .update(cx, |hub, cx| hub.act(cx, |files, _| files.stop_looking()));
        if focused {
            window.focus(&self.focus, cx);
        }
        cx.notify();
        true
    }

    /// The tab is closed, or another worktree is looked at: nothing is looked for any more.
    pub fn drop_find(&mut self, cx: &mut Context<Self>) {
        if self.find.take().is_some() {
            cx.notify();
        }
    }

    fn find_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, m) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        if key == "escape" && !m.modified() {
            cx.stop_propagation();
            self.close_find(window, cx);
        } else if let Some(down) = find::step_down(key, m.shift, m.control || m.alt || m.platform) {
            cx.stop_propagation();
            self.find_on(down, cx);
        } else if key == KEY && m.control && !m.shift && !m.alt {
            cx.stop_propagation();
            self.open_find(window, cx);
        }
    }

    fn find_on(&self, down: bool, cx: &mut Context<Self>) {
        self.hub
            .update(cx, |hub, cx| hub.act(cx, |files, _| files.step_sought(down)));
    }

    /// The line, while what is on the page has text: a picture that was opened meanwhile has none.
    pub(super) fn find_line(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.find.as_ref()?;
        let files = self.hub.read(cx).files();
        if !files.can_look() {
            return None;
        }
        let tally = files.tally();
        let count = match files.looks() {
            true => find::told(tally.total, tally.at, tally.reading, tally.more),
            false => String::new(),
        };
        // The header of the file he reads, and that of a table, stay in sight.
        let top = match (files.page(), files.look()) {
            (Some(Page::Changes), _) => UiZoom::get(cx).scaled(look::HEADER),
            (_, Look::Table) => files.shown.table.lengths().row,
            _ => 0.0,
        };
        let line = Line {
            ids: &IDS,
            stops: &open.stops,
            count: &count,
            matched: tally.total > 0,
            tips: [find::TOOLTIP_PREV, find::TOOLTIP_NEXT],
        };
        let page = cx.entity();
        let step =
            move |up: bool, _: &mut Window, cx: &mut gpui::App| page.update(cx, |page, cx| page.find_on(!up, cx));
        let keys = cx.listener(Self::find_key);
        Some(find_line::find_line(
            &line,
            (top, look::PADDING),
            window,
            cx,
            keys,
            step,
        ))
    }
}
