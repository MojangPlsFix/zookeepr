//! The side Changes of the sidebar: what is compared, and the changed files under their folders. `+` and `−` take a
//! file, a folder or a group into the next commit or out of it, with the pointer or the keys of the same signs.

use std::ops::Range;

use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement as _, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, uniform_list,
};
use zookeepr_proto::files::{Against, ChangeGroup};
use zookeepr_proto::model::LineCount;

use super::hub::HubEvent;
use super::list::FilesList;
use super::look;
use super::rows::{
    Tool, ahead_behind, chevron, comment_mark, counts, counts_width, cursor, dragged, letter, name, note, plain, row,
    tool, with_menu,
};
use crate::icons::Icon;
use crate::ui::actions::is_menu_key;
use crate::ui::button::MORE as MORE_ACTIONS;
use crate::ui::fonts::ui_font;
use crate::ui::icons::icon;
use crate::ui::menu;
use crate::ui::root::UiZoom;
use crate::ui::tabs::{keep_focus, note_tooltip, text_width, tooltip};
use crate::ui::test_ids::{ui_focus_id, ui_id};
use crate::ui::theme::{self, RowState};
use crate::vm::a11y::activates;
use crate::vm::files::changes::{self, Key, Kind, MORE, Row};
use crate::vm::files::state::{Page, Side};
use crate::vm::files::{nested, tree};
use crate::vm::keymap::ListKey;
use crate::vm::metrics::ZoomStep;
use crate::vm::old_branch;
use crate::vm::rail::Tooltip;

pub const NOT_COMMITTED: &str = "Not committed";
pub const AGAINST: &str = "Against";
/// Where no branch is the usual one to compare with.
const AGAINST_OTHER: &str = "Against…";
pub const CHOOSE_BASE: &str = "changes.base";
const OLD_BASE: &str = "changes.old_base";
const STAGE: &str = "Stage";
pub(super) const COMMENTED: &str = "has comments";
const UNSTAGE: &str = "Unstage";
const LINE_ENDINGS: &str = "Line endings";
const HEADING_WEIGHT: u16 = 500;
const LIST_MENU: &str = "changes.menu";
/// A folder behind a file's name is not drawn in less than this.
const TAIL_MIN: f32 = 40.0;

/// The id of the row `key`.
fn row_id(key: &Key) -> String {
    format!("changes.row:{}", key.ui_key())
}

/// The folder of the file `path` behind its name: the last `count` of its folders, fewer where `room` is less, none where
/// even the last would be cut to nothing.
fn folder_behind(path: &str, count: usize, room: f32, zoom: ZoomStep, window: &Window) -> Option<SharedString> {
    if count == 0 || room < TAIL_MIN {
        return None;
    }
    let tail = |count| plain(&nested::tail(path, count));
    let fits = |text: &SharedString| text_width(window, text, zoom.scaled(look::SMALL_TEXT)) <= room;
    let shorter = (2..=count).rev().map(tail).find(fits);
    Some(shorter.unwrap_or_else(|| tail(1)))
}

impl FilesList {
    /// `Not committed` and `Against main ⌄`; the second one chosen again opens the list of branches. At the end the menu, which
    /// keeps its place: a long name of a branch is cut.
    fn scope_bar(&self, zoom: ZoomStep, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let files = self.hub.read(cx).files();
        let (committed, base) = match files.against() {
            Against::Branch(base) => (false, Some(base.clone())),
            _ => (true, files.base().map(str::to_owned)),
        };
        let against = match &base {
            Some(base) => format!("{AGAINST} {}", plain(base)),
            None => AGAINST_OTHER.to_owned(),
        };
        let choice = |at: usize, id: &'static str, text: String, on: bool, cx: &mut Context<Self>| {
            let focus = &self.scope_focus[at];
            let focused = focus.is_focused(window);
            let base = base.clone();
            let press = move |this: &mut Self, cx: &mut Context<Self>| {
                let against = match (at, &base) {
                    (0, _) => Against::Commit,
                    (_, Some(base)) if !on => Against::Branch(base.clone()),
                    _ => {
                        menu::under(id, cx);
                        this.hub.update(cx, |_, cx| cx.emit(HubEvent::Run(CHOOSE_BASE)));
                        return;
                    }
                };
                this.hub
                    .update(cx, |hub, cx| hub.act(cx, |files, now| files.compare_with(against, now)));
            };
            let click = press.clone();
            let button = keep_focus(div().id(id))
                .role(Role::Button)
                .aria_label(text.clone())
                .aria_selected(on)
                .track_focus(focus)
                .relative()
                .h(px(zoom.scaled(look::ROW)))
                .px(px(look::CODE_PADDING))
                .when(at == 0, |d| d.flex_none())
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(look::LEAD_GAP))
                .rounded(px(theme::RADIUS_MAX))
                .text_color(if on { theme::FG_STRONG } else { theme::MUTED })
                .when(on, |d| d.bg(theme::FILL_SELECTED))
                .when(!on, |d| d.hover(|s| s.bg(theme::FILL_HOVER)))
                .children(menu::stand(id, cx))
                .child(name(text.into()))
                .when(at == 1, |d| {
                    d.child(icon(Icon::ChevronDown, look::ICON_SMALL, theme::MUTED))
                })
                .when(focused && window.last_input_was_keyboard(), |d| {
                    d.child(theme::focus_ring(window))
                })
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                    if activates(&event.keystroke.key, !event.keystroke.modifiers.modified()) {
                        cx.stop_propagation();
                        press(this, cx);
                    }
                }))
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    if !event.is_keyboard() {
                        click(this, cx);
                    }
                }));
            ui_focus_id(button, id, focused).into_any_element()
        };
        let first = choice(0, "changes.not_committed", NOT_COMMITTED.to_owned(), committed, cx);
        let second = choice(1, "changes.against", against, !committed, cx);
        let menu = Tool {
            id: LIST_MENU,
            tip: MORE_ACTIONS.into(),
            icon: Icon::More,
            on: false,
            off: false,
        };
        let hub = self.hub.clone();
        let open = move |_: &mut Window, cx: &mut gpui::App| {
            menu::under(LIST_MENU, cx);
            hub.update(cx, |_, cx| cx.emit(HubEvent::ListMenu));
        };
        let menu = with_menu(LIST_MENU, tool(menu, &self.scope_focus[3], window, open), cx);
        div()
            .flex_none()
            .w_full()
            .px(px(look::PADDING))
            .py(px(look::CODE_PADDING))
            .flex()
            .items_center()
            .gap(px(look::LEAD_GAP))
            .text_size(px(zoom.scaled(look::ROW_TEXT)))
            .child(first)
            .child(second)
            .child(div().flex_1())
            .child(menu)
            .into_any_element()
    }

    /// `main is 400 behind origin/main`: what was merged since looks new beside it. Pressed, it is compared with the other.
    fn old_base(&self, zoom: ZoomStep, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let behind = self.hub.read(cx).files().old_base()?;
        let (branch, of) = (plain(&behind.branch), plain(&behind.of));
        let text = SharedString::from(format!("{branch} is {}", old_branch::told(behind.count, &of)));
        let does = SharedString::from(format!("Compare with {of}"));
        let against = Against::Branch(behind.of.clone());
        let press = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            // The line goes with this.
            if this.scope_focus[2].is_focused(window) {
                window.focus(&this.scope_focus[1], cx);
            }
            let against = against.clone();
            this.hub
                .update(cx, |hub, cx| hub.act(cx, |files, now| files.compare_with(against, now)));
        };
        let click = press.clone();
        let focus = &self.scope_focus[2];
        let focused = focus.is_focused(window);
        let button = keep_focus(div().id(OLD_BASE))
            .role(Role::Button)
            .aria_label(SharedString::from(format!("{text}. {does}")))
            .track_focus(focus)
            .relative()
            .h(px(zoom.scaled(look::ROW)))
            .px(px(look::CODE_PADDING))
            .min_w_0()
            .flex()
            .items_center()
            .rounded(px(theme::RADIUS_MAX))
            .text_color(theme::MUTED)
            .hover(|s| s.bg(theme::FILL_HOVER))
            .child(div().flex_shrink(1.0).min_w_0().truncate().child(ahead_behind(text)))
            .when(focused && window.last_input_was_keyboard(), |d| {
                d.child(theme::focus_ring(window))
            })
            .tooltip(move |_, cx| tooltip(&does, cx))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if activates(&event.keystroke.key, !event.keystroke.modifiers.modified()) {
                    cx.stop_propagation();
                    press(this, window, cx);
                }
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !event.is_keyboard() {
                    click(this, window, cx);
                }
            }));
        let line = div()
            .flex_none()
            .w_full()
            .px(px(look::PADDING))
            .pb(px(look::CODE_PADDING))
            .flex()
            .text_size(px(zoom.scaled(look::SMALL_TEXT)))
            .child(ui_focus_id(button, OLD_BASE, focused));
        Some(line.into_any_element())
    }

    pub(super) fn changes_side(&mut self, zoom: ZoomStep, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let scope = self.scope_bar(zoom, window, cx);
        let old = self.old_base(zoom, window, cx);
        let files = self.hub.read(cx).files();
        let side = div().size_full().flex().flex_col().child(scope).children(old);
        let count = files.list.rows().len();
        let told = match files.listed() {
            Some(Err(why)) => Some((why.to_owned(), true)),
            _ if count == 0 => files.no_changes(),
            _ if files.list.more() => Some((MORE.to_owned(), false)),
            _ => None,
        };
        let told = told.map(|(text, error)| note("changes.note", text, error, zoom));
        let list = uniform_list("changes.list", count, cx.processor(Self::change_rows))
            .track_scroll(&self.change_scroll)
            .flex_1()
            .min_h_0();
        let (above, below) = if count == 0 { (told, None) } else { (None, told) };
        // Empty, it keeps the keyboard, so that Escape leads back.
        side.children(above)
            .child(self.rows_frame("changes.list", list.into_any_element(), &self.change_scroll, cx))
            .children(below)
            .into_any_element()
    }

    /// The changes stand otherwise: the row with the cursor is in sight.
    pub fn show_cursor(&mut self, cx: &mut Context<Self>) {
        let at = self.hub.read(cx).files().list.cursor_index();
        if self.side == Side::Changes {
            self.show_row(at);
        }
        cx.notify();
    }

    pub(super) fn change_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = self.hub.read(cx).files().list.cursor().cloned();
        if is_menu_key(&event.keystroke) {
            if let Some((key, path)) = key.as_ref().and_then(|key| Some((key, key.path()?))) {
                cx.stop_propagation();
                self.open_menu(&row_id(key), path, cx);
            }
            return;
        }
        let typed = event
            .keystroke
            .key_char
            .as_deref()
            .or(Some(event.keystroke.key.as_str()));
        let staged = key.as_ref().map(|key| key.group() == ChangeGroup::Staged);
        let stage = match typed {
            Some("+") => Some(true),
            Some("-") => Some(false),
            Some(" " | "space") => staged.map(|staged| !staged),
            _ => None,
        };
        let plain = !event.keystroke.modifiers.control && !event.keystroke.modifiers.alt;
        if let Some((stage, key)) = stage.zip(key).filter(|_| plain) {
            cx.stop_propagation();
            self.stage(&key, stage, cx);
            return;
        }
        let Some(key) = self.list_key(event) else { return };
        cx.stop_propagation();
        let on = self.hub.read(cx).files().list.cursor().cloned();
        let outcome = self.hub.update(cx, |hub, cx| {
            hub.act(cx, |files, _| {
                let outcome = files.list.key(key);
                if outcome == tree::Outcome::Folded {
                    files.changes.show_changes(&files.list);
                }
                outcome
            })
        });
        self.show_row(self.hub.read(cx).files().list.cursor_index());
        // Enter leads to the change, not to the file.
        match (outcome, on) {
            (tree::Outcome::Open(_), Some(Key::File(id))) if key == ListKey::Activate => {
                self.hub.update(cx, |_, cx| cx.emit(HubEvent::OpenChange(id)));
            }
            (outcome, _) => self.did(outcome, cx),
        }
    }

    /// Takes what `key` stands for into the next commit, or out of it; what is there already stays.
    pub(super) fn stage(&mut self, key: &Key, stage: bool, cx: &mut Context<Self>) {
        let there = match key.group() {
            ChangeGroup::Staged => true,
            ChangeGroup::Unstaged => false,
            ChangeGroup::Branch => return,
        };
        if there != stage {
            self.hub.update(cx, |hub, cx| {
                let paths = hub.files().list.paths(key);
                hub.stage(paths, stage, cx);
            });
        }
    }

    fn change_click(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| {
            hub.act(cx, |files, _| {
                files.list.set_cursor(key);
                if !matches!(key, Key::File(_) | Key::Group(_)) {
                    files.toggle_change(key);
                }
            });
            if let Key::File(id) = key {
                cx.emit(HubEvent::OpenChange(id.clone()));
            }
        });
        if !matches!(key, Key::File(_)) {
            window.focus(&self.focus, cx);
        }
    }

    fn change_rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hub = self.hub.clone();
        let list = &hub.read(cx).files().list;
        let rows: Vec<Row> = list.rows().get(range).unwrap_or_default().to_vec();
        let (hovered, at) = (list.hovered().cloned(), list.cursor().cloned());
        let files = hub.read(cx).files();
        let commented = files.comments.files();
        let commented = |key: &Key| matches!(key, Key::File(id) if commented.contains(id.path.as_str()));
        let rows: Vec<(bool, Row)> = rows.into_iter().map(|row| (commented(&row.key), row)).collect();
        let open = files.showing().page && files.page() == Some(&Page::Changes);
        let focused = self.focus.is_focused(window);
        let keys = focused && window.last_input_was_keyboard();
        rows.into_iter()
            .map(|(commented, row)| {
                let on = |of: &Option<Key>| of.as_ref() == Some(&row.key);
                let state = RowState {
                    selected: open && on(&at) && matches!(row.key, Key::File(_)),
                    hovered: on(&hovered),
                    cursor: keys && on(&at),
                };
                let focused = focused && on(&at);
                self.change_row(row, commented, state, focused, window, cx)
            })
            .collect()
    }

    fn change_row(
        &self,
        of: Row,
        commented: bool,
        state: RowState,
        focused: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let zoom = UiZoom::get(cx);
        let id = row_id(&of.key);
        let state = RowState {
            hovered: state.hovered || menu::held(&id, cx),
            ..state
        };
        let files = self.hub.read(cx).files();
        let list = &files.list;
        let small = px(zoom.scaled(look::SMALL_TEXT));
        let muted = |text: SharedString| name(text).text_color(theme::MUTED);
        let (cells, end, label, tip): (Vec<AnyElement>, _, String, Option<Tooltip>) = match &of.kind {
            Kind::Group { count } => {
                // The groups that follow one that was cut are not here at all.
                let count = if self.hub.read(cx).files().list.more() {
                    format!("{count}+")
                } else {
                    count.to_string()
                };
                let title = changes::group_title(of.key.group());
                let cells = div()
                    .flex()
                    .gap(px(look::LEAD_GAP))
                    .font(ui_font(HEADING_WEIGHT))
                    .text_size(small)
                    .text_color(theme::MUTED)
                    .child(title)
                    .child(count.clone());
                (vec![cells.into_any_element()], None, format!("{title}, {count}"), None)
            }
            Kind::Folder { open, outer, .. } => {
                let Key::Folder(_, dir) = &of.key else {
                    return div().into_any_element();
                };
                let whole = plain(dir);
                let shown = plain(nested::own(dir, *outer));
                let tip = Tooltip {
                    title: whole.to_string(),
                    note: None,
                };
                let cells = vec![chevron(*open).into_any_element(), name(shown).into_any_element()];
                (cells, None, whole.to_string(), Some(tip))
            }
            Kind::Endings { count, open } => {
                let text = changes::endings_row(*count);
                let cells = vec![
                    chevron(*open).into_any_element(),
                    muted(text.clone().into()).into_any_element(),
                ];
                (cells, None, text, None)
            }
            Kind::File { at, tail } => {
                let Some(change) = list.files().get(*at) else {
                    return div().into_any_element();
                };
                let shown = plain(tree::name(&change.path));
                let mut notes = vec![changes::told(change).to_owned()];
                notes.extend(change.old_path.as_deref().map(|old| format!("From {}", plain(old))));
                let endings = change
                    .endings
                    .map(|endings| changes::endings_note(endings, changes::only_endings(change)));
                notes.extend(endings);
                notes.extend(commented.then(|| COMMENTED.to_owned()));
                let tip = Tooltip {
                    title: plain(&change.path).to_string(),
                    note: Some(notes.join(" · ")),
                };
                let lines = LineCount {
                    added: change.added.unwrap_or(0),
                    removed: change.removed.unwrap_or(0),
                };
                let end = if changes::only_endings(change) {
                    let text = div()
                        .flex_none()
                        .text_size(small)
                        .text_color(theme::MUTED)
                        .child(LINE_ENDINGS);
                    Some(text)
                } else {
                    counts(lines, zoom)
                };
                let label = format!("{}, {}", plain(&change.path), notes.join(", "));
                let told = match changes::only_endings(change) {
                    true => text_width(window, LINE_ENDINGS, zoom.scaled(look::SMALL_TEXT)),
                    false => counts_width(lines, zoom, window),
                };
                let mark = if commented {
                    look::ICON_SMALL + look::LEAD_GAP
                } else {
                    0.0
                };
                let taken = 2.0 * look::PADDING + of.level as f32 * look::INDENT + look::LEAD + 5.0 * look::LEAD_GAP;
                let taken = taken + text_width(window, &shown, zoom.scaled(look::ROW_TEXT)) + told + mark;
                let folder = folder_behind(&change.path, *tail, self.width - taken, zoom, window);
                let folder =
                    folder.map(|folder| muted(folder).pl(px(look::LEAD_GAP)).text_size(small).into_any_element());
                let mut cells = vec![letter(change.kind).into_any_element(), name(shown).into_any_element()];
                cells.extend(folder);
                (cells, end, label, Some(tip))
            }
        };
        let open = match of.kind {
            Kind::Folder { open, .. } | Kind::Endings { open, .. } => Some(open),
            Kind::Group { .. } | Kind::File { .. } => None,
        };
        let shows = state.hovered || state.cursor;
        let actions = shows.then(|| self.change_actions(&id, &of.key, state, cx));
        let (click, menu, hover, owner) = (of.key.clone(), of.key.clone(), of.key.clone(), id.clone());
        let line = row(&id, of.level, state, zoom)
            .role(Role::TreeItem)
            .aria_label(label)
            .aria_level(of.level + 1)
            .aria_selected(state.selected)
            .when_some(open, |d, open| d.aria_expanded(open))
            .when_some(tip, |d, tip| d.tooltip(move |_, cx| note_tooltip(tip.clone(), cx)))
            .children(cells)
            .child(div().flex_1())
            // The buttons take their place, however wide they are.
            .children(commented.then(|| comment_mark().when(shows, |d| d.invisible())))
            .children(end.map(|end| end.when(shows, |d| d.invisible())))
            .children(actions)
            .children(cursor(state, window))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.change_click(&click, window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    let key = menu.clone();
                    this.hub
                        .update(cx, |hub, cx| hub.act(cx, |files, _| files.list.set_cursor(&key)));
                    if let Some(path) = menu.path() {
                        this.open_menu(&owner, path, cx);
                    }
                }),
            )
            .children(menu::stand(&id, cx))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let (key, hovered) = (hover.clone(), *hovered);
                this.hub
                    .update(cx, |hub, cx| hub.act(cx, |files, _| files.list.hover(&key, hovered)));
            }));
        let line = match of.key.path() {
            Some(path) => dragged(line, path),
            None => line,
        };
        ui_focus_id(line, id, focused).into_any_element()
    }

    /// `+` or `−`, then `⋯`, over the end of a row the pointer or the keyboard's cursor is on.
    fn change_actions(&self, row: &str, key: &Key, state: RowState, cx: &mut Context<Self>) -> AnyElement {
        let stage = match key.group() {
            ChangeGroup::Staged => Some((false, UNSTAGE, Icon::Remove, "unstage")),
            ChangeGroup::Unstaged => Some((true, STAGE, Icon::Add, "stage")),
            ChangeGroup::Branch => None,
        };
        let stage = stage.filter(|_| self.hub.read(cx).files().list.stageable(key));
        let stage = stage.map(|(stage, label, glyph, part)| {
            let id = format!("{row}.{part}");
            let key = key.clone();
            let button = div()
                .id(SharedString::from(id.clone()))
                .role(Role::Button)
                .aria_label(label)
                .h_full()
                .w(px(look::LEAD + look::LEAD_GAP))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(glyph, look::ICON_SMALL, theme::MUTED))
                .tooltip(move |_, cx| tooltip(label, cx))
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if this.hub.update(cx, |hub, cx| hub.means(event, cx)) {
                        this.stage(&key, stage, cx);
                    }
                }));
            ui_id(button, id).into_any_element()
        });
        let more = key.path().and_then(|path| self.more(row, path, state, cx));
        div()
            .absolute()
            .top_0()
            .right_0()
            .h_full()
            .flex()
            .items_center()
            .pl(px(look::LEAD_GAP))
            .pr(px(look::PADDING))
            .bg(state.fill().unwrap_or(theme::BG))
            .children(stage)
            .children(more)
            .into_any_element()
    }
}
