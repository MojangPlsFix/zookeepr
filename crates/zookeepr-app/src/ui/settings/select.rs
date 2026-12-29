//! The select box (AC-CONFIG-25): a field with the value in force, and at it, while it is open, the list to choose from.
//! The focus stays on the field, whose keys the list takes. Behind the list a clear layer over the whole window keeps
//! everything else from the pointer; a press on it closes the list. What the keys do is `vm/settings/select.rs`.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Bounds, MouseButton, MouseDownEvent, Pixels, Size, anchored, canvas, deferred};

use super::*;
use crate::vm::settings::select::{self, Choice, EDGE, Press};

/// `metrics.select`.
const WIDTH: f32 = EDIT_WIDTH - COLUMN_GAP / 2.0 - CELL_HEIGHT;
const LIST_WIDTH: f32 = 200.0;
const ROW_HEIGHT: f32 = 28.0;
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
        let Some(press) = select::press(choices, open.at, &event.keystroke.key, plain) else {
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
            .w(px(WIDTH))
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
        let wanted = rows.len() as f32 * ROW_HEIGHT;
        let ends = (f32::from(field.top()), f32::from(field.bottom()));
        let (top, height) = select::place(ends, wanted, size.height);
        // It ends where the field does.
        let width = f32::from(field.size.width).max(LIST_WIDTH).min(size.width - 2.0 * EDGE);
        let left = (f32::from(field.right()) - width).max(EDGE);
        let rows = div()
            .id(LIST)
            .role(Role::ListBox)
            .aria_label(cell.name.clone())
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&open.scroll)
            .children(rows);
        let list = div()
            .absolute()
            .top(px(top))
            .left(px(left))
            .w(px(width))
            .h(px(height))
            .occlude()
            .bg(theme::BG)
            .font(ui_font(400))
            .text_size(px(BODY_SIZE))
            .line_height(px(LINE_HEIGHT))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                // The field keeps the focus.
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(rows)
            .child(scrollbar("settings.options.scrollbar", &open.scroll))
            .hairline_frame(theme::LINE_STRONG, window);
        let away = cx.listener(|this, _: &MouseDownEvent, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
            this.close_list(cx);
        });
        let layer = div()
            .id("settings.options.layer")
            .size(px(0.0))
            .w(px(size.width))
            .h(px(size.height))
            .occlude()
            .on_any_mouse_down(away)
            .child(ui_id(list, LIST));
        let layer = anchored().position(point(px(0.0), px(0.0))).child(layer);
        Some(deferred(layer).with_priority(1).into_any_element())
    }

    fn entry(at: usize, choice: &Choice, marked: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = format!("settings.option:{at}");
        let row = div()
            .id(SharedString::from(id.clone()))
            .role(Role::ListBoxOption)
            .aria_label(choice.label.clone())
            .when_some(choice.about, |d, about| d.aria_description(about))
            .aria_selected(choice.chosen)
            .when(marked, |d| d.aria_active_descendant())
            .flex_none()
            .h(px(ROW_HEIGHT))
            .px(px(COLUMN_GAP))
            .gap(px(COLUMN_GAP))
            .flex()
            .items_center()
            .justify_between()
            .text_color(if marked { theme::FG_STRONG } else { theme::FG })
            .map(|d| {
                if marked {
                    d.bg(theme::FILL_SELECTED)
                } else {
                    d.hover(|s| s.bg(theme::FILL_HOVER))
                }
            })
            .child(div().min_w_0().truncate().child(choice.label.clone()))
            .children(choice.chosen.then(|| icon(Icon::Check, ICON, theme::FG_STRONG)))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.choose_entry(at, window, cx);
            }));
        ui_id(row, id).into_any_element()
    }
}
