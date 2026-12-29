//! The rows of a section as one Tab stop: `↑`, `↓`, `Home` and `End` move the focus along them.

use super::*;

/// The row after the tabs' own, `+2`, among those of a section.
pub(super) const MORE_ROW: &str = "+";

/// Named by their tab ids.
#[derive(Default)]
pub(super) struct Rows {
    handles: HashMap<String, FocusHandle>,
    /// Those of the last frame, top to bottom.
    drawn: Vec<String>,
    /// The row that had focus last: Tab and Shift+Tab come back to it.
    last: Option<String>,
}

impl Rows {
    pub(super) fn clear(&mut self) {
        self.handles.clear();
    }

    /// The row that has the keyboard focus.
    pub(super) fn focused(&self, window: &Window) -> Option<&str> {
        let mut handles = self.handles.iter();
        handles
            .find(|(_, handle)| handle.is_focused(window))
            .map(|(tab, _)| tab.as_str())
    }

    /// Before the first `shown` of the section's `items` are drawn, with a [`MORE_ROW`] below them: which of them Tab
    /// stops at.
    pub(super) fn draw(&mut self, items: &[Session], shown: usize, more: bool, window: &Window) -> Option<String> {
        self.handles
            .retain(|tab, _| (more && tab == MORE_ROW) || items.iter().any(|s| &s.tab == tab));
        self.drawn = items[..shown].iter().map(|s| s.tab.clone()).collect();
        self.drawn.extend(more.then(|| MORE_ROW.to_owned()));
        let focused = self.focused(window).map(str::to_owned);
        if focused.is_some() {
            self.last.clone_from(&focused);
        }
        let drawn: Vec<&str> = self.drawn.iter().map(String::as_str).collect();
        roving_stop(&drawn, focused.as_deref(), self.last.as_deref()).map(str::to_owned)
    }

    pub(super) fn handle(&mut self, tab: &str, stop: bool, cx: &mut App) -> FocusHandle {
        let handle = self.handles.entry(tab.to_owned());
        handle.or_insert_with(|| cx.focus_handle()).clone().tab_stop(stop)
    }

    /// A key on the focused row `tab`; false when it moves nothing.
    pub(super) fn rove(&self, tab: &str, event: &KeyDownEvent, window: &mut Window, cx: &mut App) -> bool {
        let stroke = &event.keystroke;
        let Some(step) = Rove::parse(&stroke.key, false, !stroke.modifiers.modified()) else {
            return false;
        };
        cx.stop_propagation();
        let drawn: Vec<&str> = self.drawn.iter().map(String::as_str).collect();
        let next = rove_to(&drawn, tab, step).and_then(|next| self.handles.get(next));
        if let Some(handle) = next {
            handle.focus(window, cx);
        }
        next.is_some()
    }
}
