//! Back and forward (AC-TABS-45): the arrows of the strip, two actions, and the side buttons of a mouse all over the window. The
//! places are noted where the cores are told what the user sees (`view.rs`), once going somewhere is done.

use gpui::{
    Context, DispatchPhase, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    NavigationDirection, PlatformInput, Styled as _, Window, canvas,
};

use zookeepr_proto::ids::TerminalId;

use super::RootView;
use super::focus::Focus;
use crate::ui::files::hub::Place as FilesPlace;
use crate::ui::tabs::Arrow;
use crate::vm::files::state::Page;
use crate::vm::projects::tab_worktree;
use crate::vm::resume;
use crate::vm::trail::{Place, Way};

pub(super) const BACK: &str = "nav.back";
pub(super) const FORWARD: &str = "nav.forward";

impl RootView {
    /// The place the user is at; none under a page that is none, nor with a tab that is only about to be.
    fn place_now(&self, cx: &gpui::App) -> Option<Place> {
        if self.settings.is_some() || self.page_open() {
            return None;
        }
        let conn = self.session.as_ref()?.env();
        if self.files.shown {
            let hub = self.files.hub.read(cx);
            let at = hub.place()?;
            return Some(Place::Page {
                env: at.env.clone(),
                worktree: at.worktree.clone(),
                page: hub.files().page()?.clone(),
            });
        }
        let id = self.session.as_ref()?.active.as_deref()?;
        // One that is only about to start is none yet.
        let listed = conn.terminals.iter().any(|t| t.id.as_str() == id);
        listed.then(|| Place::Tab {
            env: conn.spec.id.clone(),
            id: id.to_owned(),
        })
    }

    pub(super) fn note_place(&mut self, cx: &mut Context<Self>) {
        if let Some(place) = self.place_now(cx) {
            self.trail.note(place);
        }
        self.refresh_nav(cx);
    }

    /// The tab of the files of the worktree `at` was closed: what stood in it is no place any more.
    pub(super) fn forget_pages(&mut self, at: &FilesPlace) {
        self.trail.forget(
            |place| matches!(place, Place::Page { env, worktree, .. } if *env == at.env && *worktree == at.worktree),
        );
    }

    /// The environment (index into `envs`) and the worktree of `place`, while both list it and the rail the environment.
    fn whereabouts(&self, place: &Place, cx: &gpui::App) -> Option<(usize, String)> {
        let s = self.session.as_ref()?;
        let envs = &s.envs;
        let (Place::Tab { env, .. } | Place::Page { env, .. }) = place;
        s.rail_state(env, cx)?;
        let at = envs.iter().position(|conn| conn.spec.id == *env)?;
        let conn = &envs[at];
        let mut worktrees = conn.worktrees().iter().filter(|w| !w.hidden);
        let worktree = match place {
            Place::Tab { id, .. } => {
                let tab = conn.terminals.iter().find(|t| t.id.as_str() == id)?;
                let path = tab_worktree(&tab.worktree, &tab.cwd);
                worktrees.find(|w| w.path.as_str() == path)
            }
            Place::Page { worktree, .. } => worktrees
                .find(|w| w.id.as_str() == worktree)
                .filter(|_| conn.shows_files()),
        }?;
        Some((at, worktree.id.as_str().to_owned()))
    }

    fn next_place(&self, way: Way, cx: &gpui::App) -> Option<&Place> {
        self.trail.next(way, |place| self.whereabouts(place, cx).is_some())
    }

    pub(super) fn can_go(&self, way: Way, cx: &gpui::App) -> bool {
        self.next_place(way, cx).is_some()
    }

    /// What `place` is called: as its tab, with its worktree where that is another one.
    fn place_name(&self, place: &Place, cx: &gpui::App) -> Option<String> {
        let (at, worktree) = self.whereabouts(place, cx)?;
        let s = self.session.as_ref()?;
        let conn = &s.envs[at];
        let name = match place {
            Place::Tab { id, .. } => {
                let tab = conn.terminals.iter().find(|t| t.id.as_str() == id)?;
                resume::tab_title(&tab.title, resume::resuming(tab.state.as_ref()))
            }
            Place::Page { page, .. } => super::files::page_title(page),
        };
        let here = at == s.selected && self.projects.read(cx).tree().selected_id() == Some(worktree.as_str());
        if here {
            return Some(name);
        }
        let of = conn.worktrees().iter().find(|w| w.id.as_str() == worktree)?;
        Some(format!("{name} · {}", of.display_name()))
    }

    /// The arrows follow the places, their names and the keys.
    pub(super) fn refresh_nav(&self, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        let arrow = |way, action| Arrow {
            to: self.next_place(way, cx).and_then(|place| self.place_name(place, cx)),
            chord: self.keymap.chord_for(action),
        };
        let nav = [arrow(Way::Back, BACK), arrow(Way::Forward, FORWARD)];
        s.tabs.update(cx, |tabs, cx| tabs.set_nav(nav, cx));
    }

    /// Goes back or forward. Not from under a question or the palette, which has the window for itself.
    pub(super) fn go(&mut self, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        let asked = self.ask_view().is_some() || self.edit_modal().is_some() || self.server_dialog().is_some();
        if asked || self.dialog.is_some() || self.palette.is_some() {
            return;
        }
        let Some(place) = self.next_place(way, cx).cloned() else {
            return;
        };
        let Some((env, worktree)) = self.whereabouts(&place, cx) else {
            return;
        };
        self.trail.go(way, &place);
        self.close_pages(cx);
        self.dismiss_overlays(cx);
        match place {
            Place::Tab { id, .. } => {
                let Ok(id) = TerminalId::try_from(id) else { return };
                self.show_focus(Focus::tab(env, id), window, cx);
            }
            Place::Page { page, .. } => {
                self.show_focus(Focus::worktree(env, &worktree), window, cx);
                // The sidebar's files are those of that worktree now.
                self.refresh_tabs(window, cx);
                if self.files.hub.read(cx).files().page() == Some(&page) {
                    self.show_files_page(true, window, cx);
                } else {
                    match page {
                        Page::File(path) => self.open_file(&path, None, true, window, cx),
                        Page::Changes => self.open_changes(None, true, window, cx),
                    }
                }
            }
        }
        self.push_views(window, cx);
    }

    /// Every press and release of the pointer, wherever it is and whatever is drawn there: what he does. An element's own
    /// listeners, the root's too, hear nothing under a menu, a step or a dialog that lies over them. One of the root's
    /// children, so that nothing over the root takes them first.
    /// The side buttons go back and forward: no program ever got them.
    pub(super) fn watch_pointer(cx: &Context<Self>) -> impl IntoElement + use<> {
        let root = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                // Files dragged in from another program bring no move of the pointer. GPUI hovers nothing after a key, and
                // what is not hovered takes no drop: so they are followed by one.
                window.on_mouse_event(|event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && cx.has_active_drag() && window.last_input_was_keyboard() {
                        let moved = PlatformInput::MouseMove(event.clone());
                        window.defer(cx, |window, cx| {
                            window.dispatch_event(moved, cx);
                        });
                    }
                });
                let released = root.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        // The root is gone with its window.
                        // his-hand: he lets go, which is the click.
                        let _ = released.update(cx, |root, cx| root.by_hand(cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    // The root is gone with its window.
                    // his-hand: he presses.
                    let _ = root.update(cx, |root, cx| root.note_press(event, cx));
                    let MouseButton::Navigate(to) = event.button else {
                        return;
                    };
                    let way = match to {
                        NavigationDirection::Back => Way::Back,
                        NavigationDirection::Forward => Way::Forward,
                    };
                    window.prevent_default();
                    cx.stop_propagation();
                    // The root is gone with its window.
                    // his-hand: the button of his mouse.
                    let _ = root.update(cx, |root, cx| {
                        root.acted(cx);
                        root.go(way, window, cx);
                    });
                });
            },
        )
        .absolute()
        .size_0()
    }
}
