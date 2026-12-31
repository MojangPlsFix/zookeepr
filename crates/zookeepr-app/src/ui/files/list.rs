//! The sidebar right of the work column: its head with the two sides, the files of the worktree as a tree under
//! `Find a file`, and what changed in them. What a key or a click does is decided in `vm/files`; what leaves the sidebar
//! goes through [`HubEvent`].

use std::ops::Range;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, Render, Role,
    ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window, div,
    prelude::FluentBuilder as _, px, uniform_list,
};
use zookeepr_proto::files::Against;

use super::changes_rows::COMMENTED;
use super::hub::{Hub, HubEvent, Place};
use super::rows::{chevron, comment_mark, counts, cursor, dot, dragged, letter, name, note, plain, row};
use super::{changes_rows, look};
use crate::icons::Icon;
use crate::ui::actions::{chord_from_keystroke, is_menu_key};
use crate::ui::button::MORE;
use crate::ui::clock::WallClock;
use crate::ui::fonts::{tabular_font, ui_font};
use crate::ui::icons::icon;
use crate::ui::root::{HEAD_HEIGHT, UiZoom};
use crate::ui::scrollbar::scrollbar;
use crate::ui::tabs::{keep_focus, note_tooltip, tooltip};
use crate::ui::test_ids::{ui_focus_id, ui_id};
use crate::ui::text_input::{TextInput, TextInputEvent, TextInputStyle};
use crate::ui::theme::{self, Hairlines as _, RowState};
use crate::ui::titlebar::CaptionDrag;
use crate::ui::{menu, press};
use crate::vm::a11y::activates;
use crate::vm::files::state::{Page, Side};
use crate::vm::files::tree::{Kind, Outcome, Row, parent};
use crate::vm::files::{changes, find, recent, tree};
use crate::vm::keymap::{self, Focus, Keymap, ListKey, Route};
use crate::vm::metrics::ZoomStep;
use crate::vm::rail::Tooltip;
use crate::vm::tabs::Chrome;

const CHANGES_INSIDE: &str = "changes inside";

pub const FIND: &str = "Find a file";
const LAST_OPENED: &str = "Last opened";
/// The least a head may show of its counts: under it only the two sides stand there.
const COUNTS_ROOM: f32 = 230.0;

pub struct FilesList {
    pub(super) hub: Entity<Hub>,
    pub(super) side: Side,
    find: Entity<TextInput>,
    /// The keyboard focus of the tree and of the list of changes; their cursors move inside.
    pub(super) focus: FocusHandle,
    side_focus: [FocusHandle; 2],
    /// `Not committed`, `Against main`, and the line about a `main` that is old.
    pub(super) scope_focus: [FocusHandle; 3],
    tree_scroll: UniformListScrollHandle,
    find_scroll: UniformListScrollHandle,
    pub(super) change_scroll: UniformListScrollHandle,
    /// Which worktree these are of, and how far the lists of others were scrolled.
    place: Option<Place>,
    scrolled: Vec<(Place, [UniformListScrollHandle; 2])>,
    pub(super) keymap: Keymap,
    caption: CaptionDrag,
    /// Its width with the left hairline, and how much of its head's right end the caption buttons take.
    width: f32,
    seen: f32,
    caption_width: f32,
    chrome: Chrome,
}

impl Focusable for FilesList {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FilesList {
    pub fn new(hub: Entity<Hub>, side: Side, keymap: Keymap, cx: &mut Context<Self>) -> FilesList {
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        let find = cx.new(|cx| TextInput::new(FIND, TextInputStyle::field(), cx).tab_stop());
        cx.subscribe(&find, |this, find, _: &TextInputEvent, cx| {
            let text = find.read(cx).text().to_owned();
            this.hub
                .update(cx, |hub, cx| hub.act(cx, |files, now| files.set_find(&text, now)));
            this.find_scroll.scroll_to_item(0, ScrollStrategy::Top);
        })
        .detach();
        let stop = |cx: &mut Context<Self>| cx.focus_handle().tab_stop(true);
        FilesList {
            hub,
            side,
            find,
            focus: stop(cx),
            side_focus: [stop(cx), stop(cx)],
            scope_focus: [stop(cx), stop(cx), stop(cx)],
            tree_scroll: UniformListScrollHandle::new(),
            find_scroll: UniformListScrollHandle::new(),
            change_scroll: UniformListScrollHandle::new(),
            place: None,
            scrolled: Vec::new(),
            keymap,
            caption: CaptionDrag::default(),
            width: 0.0,
            seen: 0.0,
            caption_width: 0.0,
            chrome: Chrome::LinuxServer,
        }
    }

    pub fn set_keymap(&mut self, keymap: Keymap) {
        self.keymap = keymap;
    }

    pub fn set_side(&mut self, side: Side, cx: &mut Context<Self>) {
        if self.side != side {
            self.side = side;
            cx.notify();
        }
    }

    /// Where it stands: its width, how much of that is `seen`, and what the caption buttons of `chrome` cover of its head.
    pub fn place(&mut self, width: f32, seen: f32, chrome: Chrome, cx: &mut Context<Self>) {
        let caption = if chrome.caption_buttons() {
            3.0 * crate::vm::tabs::CAPTION_BUTTON_WIDTH
        } else {
            0.0
        };
        let now = (width, seen, caption, chrome);
        if (self.width, self.seen, self.caption_width, self.chrome) != now {
            (self.width, self.seen, self.caption_width, self.chrome) = now;
            cx.notify();
        }
    }

    /// Another worktree: its own search begins empty, and its lists are where they were.
    pub fn moved(&mut self, window: &Window, cx: &mut Context<Self>) {
        let place = self.hub.read(cx).place().cloned();
        let kept = self.scrolled.iter().position(|(of, _)| Some(of) == place.as_ref());
        let [tree, change] = kept.map_or_else(Default::default, |at| self.scrolled.remove(at).1);
        let before = [
            std::mem::replace(&mut self.tree_scroll, tree),
            std::mem::replace(&mut self.change_scroll, change),
        ];
        if let Some(was) = std::mem::replace(&mut self.place, place) {
            self.scrolled.insert(0, (was, before));
            self.scrolled.truncate(super::hub::AWAY_MAX);
        }
        self.find_scroll = UniformListScrollHandle::new();
        let text = self.hub.read(cx).files().find.text().to_owned();
        self.find.update(cx, |find, cx| find.set_text(&text, window, cx));
    }

    /// The keyboard goes to the rows of the side that is shown, the cursor where it was.
    pub fn focus_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.side;
        let at = self.hub.update(cx, |hub, cx| {
            hub.act(cx, |files, _| match side {
                Side::Files => files.tree.focus(),
                Side::Changes => files.list.focus(),
            })
        });
        self.show_row(at);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn focus_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.find.focus_handle(cx), cx);
        cx.notify();
    }

    /// Whether the keyboard is on a row, the one with the cursor.
    pub fn on_rows(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// Whether he writes in the field that finds a file.
    pub fn is_finding(&self, window: &Window, cx: &App) -> bool {
        self.find.focus_handle(cx).is_focused(window)
    }

    /// Whether the keyboard is anywhere in it.
    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        let own = [
            &self.focus,
            &self.side_focus[0],
            &self.side_focus[1],
            &self.scope_focus[0],
            &self.scope_focus[1],
            &self.scope_focus[2],
        ];
        own.iter().any(|handle| handle.is_focused(window)) || self.find.focus_handle(cx).is_focused(window)
    }

    pub(super) fn show_row(&self, at: Option<usize>) {
        let scroll = match self.side {
            Side::Files => &self.tree_scroll,
            Side::Changes => &self.change_scroll,
        };
        if let Some(at) = at {
            scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    fn choose_side(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        self.hub.update(cx, |_, cx| cx.emit(HubEvent::Side(side)));
        self.side = side;
        self.focus_rows(window, cx);
    }

    /// The menu of the row `row`, at `path`: its actions are about that file.
    pub(super) fn open_menu(&mut self, row: &str, path: &str, cx: &mut Context<Self>) {
        menu::from(row, cx);
        self.hub.update(cx, |_, cx| cx.emit(HubEvent::Menu(path.to_owned())));
    }

    fn head(&self, zoom: ZoomStep, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let files = self.hub.read(cx).files();
        let (changed, waiting) = (files.list.count(), files.comments.waiting());
        let told = if files.list.more() {
            format!("{changed}+")
        } else {
            changed.to_string()
        };
        let title = |side| match side {
            Side::Files => ("files.side.files", "Files"),
            Side::Changes => ("files.side.changes", "Changes"),
        };
        let room = self.width - self.caption_width;
        let lines = (room >= COUNTS_ROOM && files.git())
            .then(|| counts(files.lines(), zoom))
            .flatten();
        let sides = if files.git() {
            &[Side::Files, Side::Changes][..]
        } else {
            &[Side::Files]
        };
        let tabs: Vec<AnyElement> = sides
            .iter()
            .zip(&self.side_focus)
            .map(|(side, focus)| {
                let (side, (id, title)) = (*side, title(*side));
                let on = side == self.shown(cx);
                let focused = focus.is_focused(window);
                let count = (side == Side::Changes && changed > 0).then(|| {
                    div()
                        .text_color(theme::MUTED)
                        .text_size(px(zoom.scaled(look::SMALL_TEXT)))
                        .child(told.clone())
                });
                let tab = keep_focus(div().id(id))
                    .role(Role::Tab)
                    .aria_label(match (side, waiting) {
                        (Side::Changes, 1..) => format!("{title}, {waiting} open comments"),
                        _ => title.to_owned(),
                    })
                    .aria_selected(on)
                    .track_focus(focus)
                    .relative()
                    .h_full()
                    .px(px(look::PADDING))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(look::LEAD_GAP))
                    .text_color(if on { theme::FG_STRONG } else { theme::MUTED })
                    .when(!on, |d| d.hover(|s| s.text_color(theme::FG)))
                    .child(title)
                    .children(count)
                    .children((side == Side::Changes && waiting > 0).then(|| {
                        let waiting = div()
                            .flex()
                            .items_center()
                            .gap(px(look::LEAD_GAP))
                            .text_color(theme::MUTED)
                            .text_size(px(zoom.scaled(look::SMALL_TEXT)))
                            .child(comment_mark())
                            .child(waiting.to_string());
                        ui_id(waiting, "files.comments")
                    }))
                    .when(on, |d| d.hairlines(theme::Sides::BOTTOM, theme::FG_STRONG, window))
                    .when(focused && window.last_input_was_keyboard(), |d| {
                        d.child(theme::focus_ring(window))
                    })
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        if activates(&event.keystroke.key, !event.keystroke.modifiers.modified()) {
                            cx.stop_propagation();
                            this.choose_side(side, window, cx);
                        }
                    }))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if !event.is_keyboard() {
                            this.choose_side(side, window, cx);
                        }
                    }));
                ui_focus_id(tab, id, focused).into_any_element()
            })
            .collect();
        let drag = self.caption.region(div().flex_1().h_full(), self.chrome);
        ui_id(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w(px(room))
                .h(px(zoom.scaled(HEAD_HEIGHT)))
                .flex()
                .items_center()
                .overflow_hidden()
                .text_size(px(zoom.scaled(look::ROW_TEXT)))
                .children(tabs)
                .child(ui_id(drag, "files.drag"))
                .children(lines.map(|lines| ui_id(lines.pr(px(look::PADDING)), "files.lines"))),
            "files.head",
        )
    }

    /// The side drawn: without git there are no changes.
    pub(super) fn shown(&self, cx: &App) -> Side {
        if self.hub.read(cx).files().git() {
            self.side
        } else {
            Side::Files
        }
    }

    // The files.

    fn find_field(&self, zoom: ZoomStep, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let focused = self.find.focus_handle(cx).is_focused(window);
        let field = div()
            .relative()
            .h(px(zoom.scaled(look::BAR)))
            .flex_none()
            .px(px(look::PADDING))
            .flex()
            .items_center()
            .gap(px(look::LEAD_GAP + look::LEAD_GAP))
            .text_size(px(zoom.scaled(look::ROW_TEXT)))
            .on_key_down(cx.listener(Self::find_key))
            .child(icon(Icon::Search, look::ICON, theme::MUTED))
            .child(ui_focus_id(
                div().flex_1().min_w_0().child(self.find.clone()),
                "files.find.input",
                focused,
            ))
            .hairlines(
                theme::Sides::BOTTOM,
                if focused { theme::FG } else { theme::LINE },
                window,
            );
        ui_id(field, "files.find")
    }

    fn find_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.modifiers.modified() {
            return;
        }
        let typed = self.hub.read(cx).files().find.is_on();
        let key = match stroke.key.as_str() {
            "up" => ListKey::Up,
            "down" => ListKey::Down,
            "enter" => ListKey::Activate,
            "escape" => {
                cx.stop_propagation();
                if typed {
                    self.find.update(cx, |find, cx| find.set_text("", window, cx));
                } else {
                    self.hub.update(cx, |_, cx| cx.emit(HubEvent::Leave));
                }
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        let did = self
            .hub
            .update(cx, |hub, cx| hub.act(cx, |files, _| files.find.key(key)));
        let at = self.hub.read(cx).files().find.cursor();
        self.find_scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        match did {
            find::Outcome::None => {}
            find::Outcome::Tree => self.focus_rows(window, cx),
            find::Outcome::Open(path, line) => {
                self.hub.update(cx, |_, cx| cx.emit(HubEvent::OpenFile(path, line)));
            }
        }
    }

    fn tree_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.side == Side::Changes && self.shown(cx) == Side::Changes {
            self.change_key(event, window, cx);
            return;
        }
        if is_menu_key(&event.keystroke) {
            if let Some(path) = self.hub.read(cx).files().tree.cursor().map(str::to_owned) {
                cx.stop_propagation();
                self.open_menu(&format!("files.tree.row:{path}"), &path, cx);
            }
            return;
        }
        let Some(key) = self.list_key(event) else { return };
        cx.stop_propagation();
        let outcome = self.hub.update(cx, |hub, cx| {
            hub.act(cx, |files, now| {
                let outcome = files.tree.key(key);
                if outcome == Outcome::Folded {
                    files.refresh(now);
                }
                outcome
            })
        });
        self.show_row(self.hub.read(cx).files().tree.cursor_index());
        self.did(outcome, cx);
    }

    /// What `event` does in a list; `None` for what is not a list's.
    pub(super) fn list_key(&self, event: &KeyDownEvent) -> Option<ListKey> {
        let chord = chord_from_keystroke(&event.keystroke)?;
        match keymap::dispatch(&self.keymap, false, Focus::List, chord) {
            Route::List(key) => Some(key),
            _ => None,
        }
    }

    pub(super) fn did(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        let event = match outcome {
            Outcome::Open(path) => HubEvent::OpenFile(path, None),
            Outcome::Leave => HubEvent::Leave,
            Outcome::None | Outcome::Moved | Outcome::Folded => return,
        };
        self.hub.update(cx, |_, cx| cx.emit(event));
    }

    fn click(&mut self, path: &str, dir: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| {
            hub.act(cx, |files, now| {
                files.tree.set_cursor(path);
                if dir {
                    files.toggle_dir(path, now);
                }
            });
            if !dir {
                cx.emit(HubEvent::OpenFile(path.to_owned(), None));
            }
        });
        if dir {
            window.focus(&self.focus, cx);
        }
    }

    fn tree_rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hub = self.hub.clone();
        let files = hub.read(cx).files();
        let rows: Vec<Row> = files.tree.rows().get(range).unwrap_or_default().to_vec();
        let (hovered, at) = (
            files.tree.hovered().map(str::to_owned),
            files.tree.cursor().map(str::to_owned),
        );
        let open = match files.page() {
            Some(Page::File(path)) if files.showing().page => Some(path.clone()),
            _ => None,
        };
        let commented = files.comments.files();
        let commented = |row: &Row| !row.is_note() && commented.contains(row.path.as_str());
        let rows: Vec<(bool, Row)> = rows.into_iter().map(|row| (commented(&row), row)).collect();
        let focused = self.focus.is_focused(window);
        let keys = focused && window.last_input_was_keyboard();
        let on = |of: &Option<String>, row: &Row| !row.is_note() && of.as_deref() == Some(row.path.as_str());
        rows.into_iter()
            .map(|(commented, row)| {
                let state = RowState {
                    selected: on(&open, &row),
                    hovered: on(&hovered, &row),
                    cursor: keys && on(&at, &row),
                };
                let focused = focused && on(&at, &row);
                self.tree_row(row, commented, state, focused, window, cx)
            })
            .collect()
    }

    fn tree_row(
        &self,
        of: Row,
        commented: bool,
        state: RowState,
        focused: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let zoom = UiZoom::get(cx);
        let shown = plain(&of.name);
        if let Kind::Note { error } = of.kind {
            let id = format!("files.tree.note:{}/", of.path);
            let color = if error { theme::ERROR.color } else { theme::MUTED };
            let line = row(&id, of.level, state, zoom)
                .text_color(color)
                .child(div().w(px(look::LEAD)));
            return ui_id(line.child(name(shown)), id).into_any_element();
        }
        let id = format!("files.tree.row:{}", of.path);
        let state = RowState {
            hovered: state.hovered || menu::held(&id, cx),
            ..state
        };
        let (open, mark) = match of.kind {
            Kind::Dir { open, .. } => (Some(open), None),
            Kind::File { mark } => (None, mark),
            Kind::Note { .. } => (None, None),
        };
        let changed = matches!(of.kind, Kind::Dir { changed: true, .. });
        let label = match mark {
            Some(mark) => format!("{shown}, {}", changes::word(mark)),
            None if changed => format!("{shown}, {CHANGES_INSIDE}"),
            None => shown.to_string(),
        };
        let label = match commented {
            true => format!("{label}, {COMMENTED}"),
            false => label,
        };
        // A file has its letter where a folder has its chevron, as in the changes.
        let lead = match (open, mark) {
            (Some(open), _) => chevron(open),
            (None, Some(mark)) => letter(mark),
            (None, None) => div().w(px(look::LEAD)).flex_none(),
        };
        let tip = Tooltip {
            title: plain(&of.path).to_string(),
            note: mark.map(|mark| changes::word(mark).to_owned()),
        };
        let (click, menu, hover, owner) = (of.path.clone(), of.path.clone(), of.path.clone(), id.clone());
        let line = row(&id, of.level, state, zoom)
            .role(Role::TreeItem)
            .aria_label(label)
            .aria_level(of.level + 1)
            .aria_selected(state.selected)
            .when_some(open, |d, open| d.aria_expanded(open))
            .when(of.ignored && !state.selected, |d| d.text_color(theme::MUTED))
            .tooltip(move |_, cx| note_tooltip(tip.clone(), cx))
            .child(lead)
            .child(name(shown))
            .child(div().flex_1())
            .children(commented.then(comment_mark))
            .children(changed.then(dot))
            .children(self.more(&id, &of.path, state, cx))
            .children(cursor(state, window))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.click(&click, open.is_some(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    let path = menu.clone();
                    this.hub
                        .update(cx, |hub, cx| hub.act(cx, |files, _| files.tree.set_cursor(&path)));
                    this.open_menu(&owner, &menu, cx);
                }),
            )
            .children(menu::stand(&id, cx))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let (path, hovered) = (hover.clone(), *hovered);
                this.hub
                    .update(cx, |hub, cx| hub.act(cx, |files, _| files.tree.hover(&path, hovered)));
            }));
        ui_focus_id(dragged(line, &of.path), id, focused).into_any_element()
    }

    /// The `⋯` of a hovered row, or of the one with the keyboard's cursor.
    pub(super) fn more(&self, row: &str, path: &str, state: RowState, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !state.hovered && !state.cursor {
            return None;
        }
        let id = format!("{row}.more");
        let (path, owner) = (path.to_owned(), row.to_owned());
        let button = div()
            .id(SharedString::from(id.clone()))
            .role(Role::Button)
            .aria_label(MORE)
            .tooltip(|_, cx| tooltip(MORE, cx))
            .h_full()
            .w(px(look::LEAD))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(icon(Icon::More, look::ICON_SMALL, theme::MUTED))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.open_menu(&owner, &path, cx);
            }));
        Some(ui_id(button, id).into_any_element())
    }

    fn found_rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let zoom = UiZoom::get(cx);
        let hub = self.hub.clone();
        let find = &hub.read(cx).files().find;
        let (at, to, now) = (find.cursor(), find.line(), WallClock::of(cx).unix_ms());
        let start = range.start;
        let rows: Vec<find::Row> = find.rows().get(range).unwrap_or_default().to_vec();
        let small = px(zoom.scaled(look::SMALL_TEXT));
        let one = |(i, find::Row { path, at_ms }): (usize, find::Row)| {
            let state = RowState {
                selected: start + i == at,
                ..RowState::default()
            };
            let id = format!("files.found:{path}");
            let (open, menu, owner, pressed) = (path.clone(), path.clone(), id.clone(), id.clone());
            // The line it opens at, else when it was opened last.
            let told = to.map(|line| format!("line {line}"));
            let told = told.or_else(|| at_ms.map(|at| recent::told(now, at)));
            let line = row(&id, 0, state, zoom)
                .role(Role::ListItem)
                .aria_label(plain(&path))
                .gap(px(look::LEAD_GAP + look::LEAD_GAP))
                .when(!state.selected, |d| d.hover(|s| s.bg(theme::FILL_HOVER)))
                .when(!state.selected && menu::held(&id, cx), |d| d.bg(theme::FILL_HOVER))
                .child(
                    div()
                        .flex_none()
                        .max_w_full()
                        .truncate()
                        .child(plain(tree::name(&path))),
                )
                .child(name(plain(parent(&path))).text_color(theme::MUTED))
                .child(div().flex_1())
                .children(told.map(|told| {
                    let told = div().flex_none().text_size(small).text_color(theme::MUTED).child(told);
                    told.font(tabular_font(400))
                }))
                .children(cursor(state, window))
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    // The one opened last comes to the top.
                    if !press::means(&pressed, event.click_count(), cx) {
                        return;
                    }
                    this.hub
                        .update(cx, |_, cx| cx.emit(HubEvent::OpenFile(open.clone(), to)));
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| this.open_menu(&owner, &menu, cx)),
                )
                .children(menu::stand(&id, cx));
            ui_id(dragged(line, &path), id).into_any_element()
        };
        rows.into_iter().enumerate().map(one).collect()
    }

    fn files_side(&mut self, zoom: ZoomStep, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let field = self.find_field(zoom, window, cx).into_any_element();
        let files = self.hub.read(cx).files();
        let side = div().size_full().flex().flex_col().child(field);
        if files.find.is_on() {
            let count = files.find.rows().len();
            let told = files
                .find
                .note()
                .map(|(text, error)| note("files.found.note", text.to_owned(), error, zoom));
            let list =
                uniform_list("files.found", count, cx.processor(Self::found_rows)).track_scroll(&self.find_scroll);
            let bar = scrollbar("files.found.scrollbar", &self.find_scroll.0.borrow().base_handle);
            return side
                .children((count > 0).then(|| list.flex_1().min_h_0()))
                .children(told)
                .children((count > 0).then_some(bar))
                .into_any_element();
        }
        let list = uniform_list("files.tree", files.tree.rows().len(), cx.processor(Self::tree_rows))
            .track_scroll(&self.tree_scroll)
            .flex_1()
            .min_h_0();
        let tree = self.rows_frame("files.tree", list.into_any_element(), &self.tree_scroll, cx);
        let last = self.is_finding(window, cx).then(|| self.last_opened(zoom, window, cx));
        side.children(last.flatten()).child(tree).into_any_element()
    }

    /// While he is in the empty field: the files he opened last, over the tree.
    fn last_opened(&mut self, zoom: ZoomStep, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let count = self.hub.read(cx).files().find.rows().len();
        if count == 0 {
            return None;
        }
        let rows = self.found_rows(0..count, window, cx);
        let title = div()
            .px(px(look::PADDING))
            .pt(px(look::LEAD_GAP))
            .text_size(px(zoom.scaled(look::SMALL_TEXT)))
            .text_color(theme::MUTED)
            .child(LAST_OPENED);
        let last = div()
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .pb(px(look::LEAD_GAP))
            .child(title)
            .children(rows)
            .hairlines(theme::Sides::BOTTOM, theme::LINE, window);
        Some(ui_id(last, "files.last").into_any_element())
    }

    /// The frame of a list with its keyboard focus and its scrollbar.
    pub(super) fn rows_frame(
        &self,
        id: &'static str,
        list: AnyElement,
        scroll: &UniformListScrollHandle,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let bar = SharedString::from(format!("{id}.scrollbar"));
        ui_id(
            keep_focus(div().id(id))
                .role(Role::Tree)
                .aria_label(if id == "files.tree" { "Files" } else { "Changes" })
                .track_focus(&self.focus)
                .on_key_down(cx.listener(Self::tree_key))
                .flex_1()
                .min_h_0()
                .pt(px(look::LEAD_GAP))
                .flex()
                .flex_col()
                .child(list)
                .child(scrollbar(bar, &scroll.0.borrow().base_handle)),
            id,
        )
    }

    /// The comparison's name: `Not committed`, or `Against main`.
    pub fn scope(hub: &Hub) -> String {
        match hub.files().against() {
            Against::Branch(base) => format!("{} {}", changes_rows::AGAINST, plain(base)),
            _ => changes_rows::NOT_COMMITTED.to_owned(),
        }
    }
}

impl Render for FilesList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = UiZoom::get(cx);
        // Tab brought the keyboard here: the cursor stands somewhere.
        if self.focus.is_focused(window) {
            let side = self.shown(cx);
            let files = self.hub.read(cx).files();
            let missing = match side {
                Side::Files => {
                    files.tree.cursor_index().is_none() && files.tree.rows().iter().any(|row| !row.is_note())
                }
                Side::Changes => files.list.cursor_index().is_none() && !files.list.rows().is_empty(),
            };
            if missing {
                self.focus_rows(window, cx);
            }
        }
        let body = match self.shown(cx) {
            Side::Files => self.files_side(zoom, window, cx),
            Side::Changes => self.changes_side(zoom, window, cx),
        };
        // Under the caption buttons nothing of it is seen, also while it goes past them.
        let head = div()
            .absolute()
            .top_0()
            .left_0()
            .w(px((self.seen - self.caption_width).max(0.0)))
            .h(px(zoom.scaled(HEAD_HEIGHT)))
            .overflow_hidden()
            .child(self.head(zoom, window, cx));
        ui_id(
            div()
                .relative()
                .size_full()
                .font(ui_font(FontWeight::NORMAL.0 as u16))
                .child(head)
                .child(
                    div()
                        .absolute()
                        .top(px(zoom.scaled(HEAD_HEIGHT)))
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .bg(theme::BG)
                        .child(body),
                )
                .hairlines(theme::Sides::LEFT, theme::LINE, window),
            "files",
        )
    }
}
