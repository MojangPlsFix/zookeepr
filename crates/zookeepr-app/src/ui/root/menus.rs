//! The small menu of what the user pointed at (`ui/menu.rs`): opening it, its keys, and its rows. Who opens one says what its
//! rows are about: [`RootView::menu_env`] and its kin, which stay until the chosen one has run.

use gpui::{AppContext as _, Context, Entity, FocusHandle, Focusable as _, KeyDownEvent, PlatformInput, Window};

use super::RootView;
use crate::ui::actions;
use crate::ui::menu::{self, MenuEvent, MenuView};
use crate::vm::keymap::{self, Focus, Route};
use crate::vm::palette::{Mode, Palette, PaletteItem};
use crate::vm::tabs::PAGE;

/// The open menu.
pub(super) struct OpenMenu {
    view: Entity<MenuView>,
    /// What had the keys before it.
    invoker: Option<FocusHandle>,
}

impl RootView {
    pub fn menu(&self) -> Option<&Entity<MenuView>> {
        self.menu.as_ref().map(|open| &open.view)
    }

    /// The menu `name` of `items`, for what the event asked it for, in place of an open one; row `marked` is the one Enter
    /// takes. What its rows are about is told after this. False without rows.
    pub(super) fn open_menu(
        &mut self,
        name: &str,
        items: Vec<PaletteItem>,
        marked: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        debug_assert!(items.is_empty() || !name.trim().is_empty(), "a menu without a name");
        let owner = menu::take(cx);
        self.clear_targets();
        if items.is_empty() {
            return false;
        }
        let invoker = match self.menu.take() {
            Some(open) => open.invoker,
            None => self.chrome_focus(window, cx),
        };
        let view = cx.new(|cx| MenuView::new(name, items, marked, owner, window, cx));
        cx.subscribe_in(&view, window, |this, _, event: &MenuEvent, window, cx| {
            this.menu_event(event, window, cx);
        })
        .detach();
        self.focus_opened(&view.focus_handle(cx), window, cx);
        self.menu = Some(OpenMenu { view, invoker });
        cx.notify();
        true
    }

    /// A choice of one of `items`, for `what`: a menu where a menu or a button asks for it, else a step of the palette.
    pub(super) fn open_choice(
        &mut self,
        what: &'static str,
        items: Vec<PaletteItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if menu::asked(cx) {
            self.open_menu(what, items, 0, window, cx);
        } else {
            self.open_palette(Palette::open(Mode::Pick(what), items), window, cx);
        }
    }

    /// The menu goes, and the focus back to where it was.
    pub(super) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.drop_menu(cx) {
            self.refocus(open.invoker, window, cx);
        }
    }

    /// The menu goes; the focus is the caller's.
    pub(super) fn drop_menu(&mut self, cx: &mut Context<Self>) -> Option<OpenMenu> {
        let open = self.menu.take()?;
        menu::closed(cx);
        self.clear_targets();
        cx.notify();
        Some(open)
    }

    /// Closes the open menu when it is about what was current or in front before the user `moved` to another worktree, or the
    /// visible tab ended; whether it did.
    pub(super) fn drop_moot_menu(&mut self, moved: bool, cx: &mut Context<Self>) -> bool {
        !self.menu_has_own(moved) && self.drop_menu(cx).is_some()
    }

    /// Whether the open menu is about a thing it names, whatever is current or in front: a row, an environment or a terminal's
    /// tab, or a file while its worktree is the current one. It goes when that is not drawn any more.
    fn menu_has_own(&self, moved: bool) -> bool {
        let tab = self.menu_tab.as_ref().is_some_and(|(_, tab)| tab != PAGE || !moved);
        let file = self.files.menu.is_some() && !moved;
        tab || file || self.menu_row.is_some() || self.menu_env.is_some() || self.menu_entry.is_some()
    }

    /// Nothing is chosen for a thing of its own: what is in front is meant.
    pub(super) fn clear_targets(&mut self) {
        self.menu_env = None;
        self.menu_row = None;
        self.menu_tab = None;
        self.menu_entry = None;
        self.files.set_menu(None);
    }

    fn menu_event(&mut self, event: &MenuEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            MenuEvent::Chosen(id) => self.run_menu_row(id, window, cx),
            MenuEvent::Closed => self.close_menu(window, cx),
            MenuEvent::Elsewhere(press) => {
                self.close_menu(window, cx);
                let press = PlatformInput::MouseDown(press.clone());
                // Drawn without the menu, what is there gets the press.
                window.defer(cx, move |window, cx| {
                    window.draw(cx).clear(cx);
                    window.dispatch_event(press, cx);
                });
            }
        }
    }

    /// Row `id` of the open menu: it goes, then the row runs, about what the menu was.
    fn run_menu_row(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.menu else { return };
        let owner = open.view.read(cx).owner().cloned();
        let (env, row, tab) = (self.menu_env.take(), self.menu_row.take(), self.menu_tab.take());
        let (file, entry) = (self.files.take_menu(), self.menu_entry.take());
        self.close_menu(window, cx);
        self.menu_entry = entry;
        (self.menu_env, self.menu_row, self.menu_tab) = (env, row, tab);
        self.files.set_menu(file);
        menu::again(owner, cx);
        if !(self.pick_entry(id, window, cx) || self.pick(id, window, cx) || self.run_noted(id, window, cx)) {
            tracing::warn!("menu row {id} has no handler");
        }
        menu::take(cx);
        (self.menu_env, self.menu_row, self.menu_tab, self.menu_entry) = (None, None, None, None);
        // The list of agents for that file may be open now.
        if self.menu.is_none() && self.palette.is_none() {
            self.files.set_menu(None);
        }
    }

    /// The open menu takes every key; a shortcut of the app closes it and runs. False without a menu.
    pub(super) fn menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.menu().cloned() else {
            return false;
        };
        cx.stop_propagation();
        if !view.update(cx, |view, cx| view.key(event, cx))
            && let Some(chord) = actions::chord_from_keystroke(&event.keystroke)
            && let Route::Global(id) = keymap::dispatch(&self.keymap, false, Focus::List, chord)
        {
            self.close_menu(window, cx);
            self.run_action(id, window, cx);
        }
        true
    }

    /// The rows of the actions `ids` that run now, in the short words of a menu.
    pub(super) fn menu_items(&self, ids: &[&str], cx: &gpui::App) -> Vec<PaletteItem> {
        let mut items = actions::listed_items(ids, &self.keymap, &|id| self.handles(id, cx));
        self.name_switches(&mut items, cx);
        actions::shorten(&mut items);
        items
    }
}
