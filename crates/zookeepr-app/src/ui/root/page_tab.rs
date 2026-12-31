//! The tab of a file or the changes in the strip: it opens, comes to the front, closes and comes back, and what is kept of it and
//! its place in `ui.json` (AC-FILES-06).

use gpui::{Context, Window};

use super::RootView;
use crate::ui::files::hub::Place;
use crate::vm::files::state::Page;
use crate::vm::tabs::Spot;
use crate::vm::ui_state::PageTab;

impl RootView {
    /// The worktree came on the screen: the tab that was open there in the last run is back, behind the terminal.
    pub(super) fn restore_page(&mut self, cx: &mut Context<Self>) {
        let hub = self.files.hub.read(cx);
        let kept = hub.place().filter(|_| hub.files().page().is_none());
        let kept = kept.and_then(|place| self.ui.files.tab_in(&place.env, &place.worktree));
        if let Some(shows) = kept.map(|tab| tab.shows.clone()) {
            self.open_page(shows, cx);
        }
    }

    fn open_page(&mut self, shows: Page, cx: &mut Context<Self>) {
        self.files.hub.update(cx, |hub, cx| {
            hub.act(cx, |files, now| match shows {
                Page::File(path) => files.open_file(&path, None, now),
                Page::Changes => files.open_changes(None, now),
            })
        });
    }

    /// Keeps what the tab shows and its place among the terminals, which a new one has beside the one in front.
    pub(super) fn keep_page(&mut self, cx: &mut Context<Self>) {
        let hub = self.files.hub.read(cx);
        let (Some(place), Some(s)) = (hub.place(), &self.session) else {
            return;
        };
        let kept = self.ui.files.tab_in(&place.env, &place.worktree);
        let now = match hub.files().page() {
            None => None,
            Some(shows) => {
                let strip = s.tabs.read(cx).model();
                let (tabs, pinned) = strip.terminals();
                // The strip is still another worktree's, or its terminals are to come.
                let here = s.strip_place.as_ref() == Some(place) && !tabs.is_empty();
                let spot = match kept {
                    Some(tab) if here => tab.spot.follow(&tabs, pinned),
                    Some(tab) => tab.spot.clone(),
                    None if here => Spot::beside(&tabs, s.active.as_deref()).follow(&tabs, pinned),
                    None => Spot::default(),
                };
                Some(PageTab {
                    shows: shows.clone(),
                    spot,
                })
            }
        };
        let place = place.clone();
        if self.ui.files.record_tab(&place.env, &place.worktree, now) {
            self.changed(cx);
        }
    }

    /// The user moved a tab: the page's place is where the strip has it.
    pub(super) fn keep_spot(&mut self, cx: &mut Context<Self>) {
        let Some(place) = self.files.hub.read(cx).place().cloned() else {
            return;
        };
        let spot = self
            .session
            .as_ref()
            .and_then(|s| s.tabs.read(cx).model().spot().cloned());
        let tab = self.ui.files.tab_in(&place.env, &place.worktree);
        if let Some((tab, spot)) = tab.zip(spot) {
            let tab = PageTab { spot, ..tab.clone() };
            if self.ui.files.record_tab(&place.env, &place.worktree, Some(tab)) {
                self.changed(cx);
            }
        }
    }

    /// Whether the tab that `tab.reopen` brings back is that of a file: it was closed in this worktree, and no terminal after it.
    pub(super) fn reopens_page(&self, cx: &gpui::App) -> bool {
        let hub = self.files.hub.read(cx);
        let closed = self.files.closed.as_ref();
        hub.files().page().is_none() && closed.is_some_and(|(place, _)| hub.place() == Some(place))
    }

    /// It is back where it stood, and in front.
    pub(super) fn reopen_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((place, tab)) = self.files.closed.take() {
            let shows = tab.shows.clone();
            self.ui.files.record_tab(&place.env, &place.worktree, Some(tab));
            self.open_page(shows, cx);
            self.show_files_page(true, window, cx);
        }
    }

    pub(super) fn show_files_page(&mut self, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let focus = focus && self.may_come(window, cx);
        if focus {
            self.leave_settings(window, cx);
            self.files.shown = true;
            // He has it before him, whoever opened it.
            let now = self.clock.unix_ms();
            self.files.hub.update(cx, |hub, cx| {
                if let Some(Page::File(path)) = hub.files().page().cloned() {
                    hub.act(cx, |files, _| files.opened(&path, now));
                }
            });
        }
        self.files_page_changed(window, cx);
        if focus {
            self.focus_shown(window, cx);
        }
    }

    /// Another tab is in front now, or none; the focus is the caller's.
    pub(super) fn leave_files_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.shown {
            self.files.shown = false;
            self.files_page_changed(window, cx);
        }
    }

    /// The files' tab of a worktree goes, the current one or another.
    pub(super) fn close_page_in(&mut self, place: &Place, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if let Some(window) = window
            && self.files.hub.read(cx).place() == Some(place)
        {
            return self.close_files_page(window, cx);
        }
        if self.ui.files.record_tab(&place.env, &place.worktree, None) {
            self.changed(cx);
            self.forget_pages(place);
            self.open_there(place, |files, _| files.close(), cx);
        }
    }

    /// The tab goes; the terminal shows again.
    pub(super) fn close_files_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = std::mem::take(&mut self.files.shown);
        if let Some(place) = self.files.hub.read(cx).place().cloned() {
            self.forget_pages(&place);
            let tab = self.ui.files.tab_in(&place.env, &place.worktree).cloned();
            self.files.closed = tab.map(|tab| (place, tab));
        }
        self.files
            .hub
            .update(cx, |hub, cx| hub.act(cx, |files, _| files.close()));
        self.files.page.update(cx, |page, cx| page.drop_find(cx));
        self.files_page_changed(window, cx);
        if shown {
            self.focus_shown(window, cx);
        }
    }
}
