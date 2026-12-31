//! The root's side of the search (`session.goto`; D26, D30b as amended 2026-12-22): opening it from the panel's row,
//! the rail and its chord, and where its entry points stand: the panel's row while the panel is shown, the rail's button
//! while it is not.

use gpui::{AnyElement, Context, IntoElement as _, Window};

use super::envs::on_rail;
use super::{RootView, Session, UiZoom};
use crate::ui::panel_search;
use crate::vm::a11y;
use crate::vm::agents::{attention, sessions};
use crate::vm::palette::{Mode, Palette, SEARCH_PLACEHOLDER};
use crate::vm::search::Search;

/// The search's action (`Ctrl+Shift+O`, D30b). Its id is from before it also found projects and worktrees; `[keys]`
/// entries name it.
pub(super) const SESSION_GOTO: &str = "session.goto";

impl RootView {
    /// `session.goto`: the search over every environment the rail shows, listing their tabs by recency until something
    /// is typed (AC-PAL-15).
    pub(super) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.clock.unix_ms();
        let search = self.with_lists(cx, |lists| Search::new(&sessions(lists), lists, now));
        self.show_search(search, window, cx);
    }

    /// The Attention `+N` entry: the search, listing the items past the first `shown` (AC-PANEL-21).
    pub(super) fn open_more_attention(&mut self, shown: usize, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.clock.unix_ms();
        let search = self.with_lists(cx, |lists| {
            let all = sessions(lists);
            let rest: Vec<_> = attention(&all).into_iter().skip(shown).collect();
            Search::new(&all, lists, now).starting_with(&rest)
        });
        self.show_search(search, window, cx);
    }

    fn show_search(&mut self, mut search: Search, window: &mut Window, cx: &mut Context<Self>) {
        let items = search.take_items();
        self.open_palette(Palette::open(Mode::Search, items), window, cx);
        self.search = Some(search);
    }

    /// The tooltip of the rail's search button while the rail has one: the panel is not drawn (AC-RAIL-20) or on its
    /// way, and there is something to find.
    pub(super) fn rail_search(&self, cx: &gpui::App) -> Option<String> {
        let hidden = !self.panel_shown() || self.panes.panel.moving();
        let wanted = hidden && self.session.as_ref().is_some_and(|s| searchable(s, cx));
        wanted.then(|| a11y::tooltip(SEARCH_PLACEHOLDER, self.keymap.chord_for(SESSION_GOTO)))
    }

    /// The rail's search button follows the panel, the keymap and the environments' lists.
    pub(super) fn sync_rail_search(&mut self, cx: &mut Context<Self>) {
        let search = self.rail_search(cx);
        if let Some(s) = &self.session {
            s.rail.update(cx, |rail, cx| rail.set_search(search, cx));
        }
    }

    /// The panel's search row (AC-PANEL-45).
    pub(super) fn search_row(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let root = cx.entity().downgrade();
        let chord = self.keymap.chord_for(SESSION_GOTO);
        panel_search::row(&self.search_focus, chord, UiZoom::get(cx), window, move |window, cx| {
            // The root may be gone with its window; then nothing opens.
            // his-hand: he pressed it.
            let _ = root.update(cx, |root, cx| root.run_action(SESSION_GOTO, window, cx));
        })
        .into_any_element()
    }
}

/// Whether an environment the rail shows has anything to find. The first run has not: its panel shows only the empty
/// state (R16).
pub(super) fn searchable(s: &Session, cx: &gpui::App) -> bool {
    s.envs
        .iter()
        .any(|e| !(e.projects().is_empty() && e.terminals.is_empty()) && on_rail(&e.spec.id, cx))
}
