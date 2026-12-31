//! The select box (AC-CONFIG-25): a field with the value in force, and at it, while it is open, the list to choose from.
//! The focus stays on the field, whose keys the list takes. Behind the list a clear layer over the whole window keeps
//! everything else from the pointer; a press on it closes the list. The list is that of the menus (`ui/pick_list.rs`).

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Bounds, MouseDownEvent, Pixels, Size, canvas};

use super::*;
use crate::ui::pick_list;
use crate::vm::pick_list::{Anchor, Press, place, press};
use crate::vm::settings::select::{self, Choice};

/// `metrics.select`.
const WIDTH: f32 = EDIT_WIDTH - COLUMN_GAP / 2.0 - CELL_HEIGHT;
const LIST_WIDTH: f32 = 200.0;
/// Of the places, which have the names of projects and worktrees in them.
const WIDE: f32 = 200.0;
const WIDE_LIST: f32 = 320.0;
const ICON: f32 = 12.0;
const LIST: &str = "settings.options";

/// The open list.
pub(super) struct Open {
    /// The field it belongs to.
    pub(super) stop: String,
    /// The entry the keys marked.
    at: usize,
    /// The window as it was; in another size the list would stand elsewhere.
    window: Size<Pixels>,
    scroll: ScrollHandle,
}

/// Where the select boxes stood in the last frame, by their ids.
pub(super) type Places = Rc<RefCell<BTreeMap<String, Bounds<Pixels>>>>;

impl SettingsView {
    /// The entries of the select box `stop`; none where it is gone or cannot be used now.
    fn choices(&self, stop: &str) -> &[Choice] {
        match self.page().cell(stop).and_then(|cell| cell.act.as_ref()) {
            Some(Act::Select(choices)) => choices,
            _ => &[],
        }
    }

    /// Whether a list is open.
    pub fn choosing(&self) -> bool {
        self.open.is_some()
    }

    pub(super) fn open_list(&mut self, stop: &str, window: &Window) {
        let at = select::start(self.choices(stop));
        let scroll = ScrollHandle::new();
        scroll.scroll_to_item(at);
        self.open = Some(Open {
            stop: stop.to_owned(),
            at,
            window: window.viewport_size(),
            scroll,
        });
    }

    fn close_list(&mut self, cx: &mut Context<Self>) {
        self.open = None;
        cx.notify();
    }

    /// The list goes with its field, with the focus on it, and with the window's size.
    pub(super) fn check_list(&mut self, focused: Option<&str>, window: &Window) {
        let stands = |open: &Open| {
            focused == Some(&open.stop)
                && open.window == window.viewport_size()
                && self.choices(&open.stop).len() > open.at
        };
        if !self.open.as_ref().is_some_and(stands) {
            self.open = None;
        }
    }

    /// Entry `at` of the open list is chosen, and the focus is on the field.
    fn choose_entry(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open.take() else { return };
        if let Some(act) = self.choices(&open.stop).get(at).map(|choice| choice.act.clone()) {
            self.run(&open.stop, act, window, cx);
        }
    }

    /// The open list's part of a key. True when it was the list's.
    pub(super) fn list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = &self.open else { return false };
        let plain = !event.keystroke.modifiers.modified();
        let choices = self.choices(&open.stop);
        let label = |at: usize| choices[at].label.as_str();
        let Some(press) = press(choices.len(), label, open.at, &event.keystroke.key, plain) else {
            return false;
        };
        let at = open.at;
        match press {
            Press::To(to) => {
                if let Some(open) = &mut self.open {
                    open.at = to;
                    open.scroll.scroll_to_item(to);
                }
                cx.notify();
            }
            // A held key is one press.
            Press::Choose if event.is_held => {}
            Press::Choose => self.choose_entry(at, window, cx),
            Press::Close => self.close_list(cx),
            Press::Leave => {
                self.close_list(cx);
                return false;
            }
            Press::Stay => {}
        }
        cx.stop_propagation();
        true
    }

    /// The field of the select box `cell` in `base`, which has its frame and its colours.
    pub(super) fn select_box(
        &self,
        base: Stateful<Div>,
        cell: &Cell,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let open = self.open.as_ref().filter(|open| open.stop == cell.id);
        let (places, id) = (self.places.clone(), cell.id.clone());
        let measure = move |inside: Bounds<Pixels>, _: &mut Window, _: &mut gpui::App| {
            // An absolute child starts inside the frame.
            places.borrow_mut().insert(id, inside.dilate(px(theme::HAIRLINE)));
        };
        let ink = if cell.act.is_some() { theme::MUTED } else { theme::FAINT };
        base.role(Role::ComboBox)
            .aria_value(cell.label.clone())
            .aria_expanded(open.is_some())
            .w(px(if cell.id == PLACES { WIDE } else { WIDTH }))
            .max_w_full()
            .justify_between()
            .gap(px(COLUMN_GAP))
            .child(div().min_w_0().truncate().child(cell.label.clone()))
            .child(icon(Icon::ChevronDown, ICON, ink))
            .child(
                canvas(measure, |_, (), _, _| {})
                    .absolute()
                    .size_full()
                    .top_0()
                    .left_0(),
            )
            .hairline_frame(
                if open.is_some() {
                    theme::FG_STRONG
                } else {
                    theme::LINE_STRONG
                },
                window,
            )
            .children(open.and_then(|open| self.list(open, cell, window, cx)))
    }

    fn list(&self, open: &Open, cell: &Cell, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let field = *self.places.borrow().get(&open.stop)?;
        let entries = self.choices(&open.stop).iter().enumerate();
        let rows: Vec<AnyElement> = entries
            .map(|(at, choice)| Self::entry(at, choice, at == open.at, cx))
            .collect();
        let size = window.viewport_size().map(f32::from);
        let height = pick_list::height(rows.len() as f32 * pick_list::ROW_HEIGHT).min(select::LIST_MAX);
        let width = if open.stop == PLACES { WIDE_LIST } else { LIST_WIDTH };
        let width = f32::from(field.size.width).max(width);
        let anchor = Anchor::BelowEnd([field.left(), field.top(), field.right(), field.bottom()].map(f32::from));
        let place = place(anchor, (width, height), (size.width, size.height));
        let name = (Role::ListBox, cell.name.clone().into());
        let away = cx.listener(|this, _: &MouseDownEvent, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
            this.close_list(cx);
        });
        let layer = pick_list::layer("settings.options.layer", size)
            .on_any_mouse_down(away)
            .child(pick_list::list(LIST, name, rows, place, &open.scroll, window));
        Some(pick_list::over(layer))
    }

    fn entry(at: usize, choice: &Choice, marked: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = format!("settings.option:{at}");
        let row = pick_list::row(&id, Role::ListBoxOption, marked)
            .aria_label(choice.label.clone())
            .when_some(choice.about, |d, about| d.aria_description(about))
            .aria_selected(choice.chosen)
            .child(div().flex_1().min_w_0().truncate().child(choice.label.clone()))
            .children(
                choice
                    .chosen
                    .then(|| icon(Icon::Check, pick_list::ICON, theme::FG_STRONG)),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.choose_entry(at, window, cx);
            }));
        ui_id(row, id).into_any_element()
    }
}
