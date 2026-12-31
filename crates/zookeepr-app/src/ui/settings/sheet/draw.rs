//! How the list is drawn.

use gpui::{MouseButton, uniform_list};

use super::*;
use crate::icons::Icon;
use crate::ui::button::MORE;
use crate::ui::own_icon;
use crate::ui::palette::NO_MATCHES;
use crate::ui::press;
use crate::ui::tabs::tooltip;
use crate::vm::settings::sheet::{ADD, HIDDEN, PASTE, SET_FOR, UNDO};

impl SettingsView {
    /// Its lines, behind the rows of its category.
    pub(in crate::ui::settings) fn sheet_lines(
        &self,
        kind: Kind,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> [AnyElement; Shown::SHEET_LINES] {
        [
            self.sheet_bar(kind, window, cx),
            self.sheet_list(kind, window, cx),
            self.sheet_told(kind, window, cx),
        ]
    }

    /// `drawn` as the button `part`.
    fn part_button(
        &self,
        kind: Kind,
        drawn: Stateful<Div>,
        part: Part,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let handle = self.sheets[kind].handle(part, cx);
        let focused = handle.is_focused(window);
        let drawn = drawn
            .track_focus(&handle)
            .when(focused && window.last_input_was_keyboard(), |d| {
                d.child(theme::focus_ring(window))
            })
            // Enter and Space act on key down; GPUI's key-up click for them is ignored.
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !event.is_keyboard() {
                    this.press_part(kind, part, window, cx);
                }
            }));
        ui_focus_id(drawn, part.id(kind), focused).into_any_element()
    }

    fn sheet_button(
        &self,
        kind: Kind,
        part: Part,
        label: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let drawn =
            button::button(part.id(kind), label, button::Kind::Plain, false, window).h(px(button::SMALL_HEIGHT));
        self.part_button(kind, drawn, part, window, cx)
    }

    fn sheet_bar(&self, kind: Kind, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let sheet = &self.sheets[kind].sheet;
        let focused = self.sheets[kind].find.focus_handle(cx).is_focused(window);
        let find = div()
            .relative()
            .flex_1()
            .min_w(px(FIND_WIDTH))
            .h(px(CELL_HEIGHT))
            .flex()
            .items_center()
            .gap(px(COLUMN_GAP))
            .child(icon(
                Icon::Search,
                FIND_ICON,
                if focused { theme::FG } else { theme::MUTED },
            ))
            .child(div().flex_1().min_w_0().child(self.sheets[kind].find.clone()));
        let count = div()
            .id(SharedString::from(kind.id("count")))
            .role(Role::Status)
            .aria_label(sheet.count())
            .flex_none()
            .pr(px(FILL_INSET / 2.0))
            .font(tabular_font(400))
            .text_color(theme::MUTED)
            .child(sheet.count());
        let view = &self.sheets[kind];
        let paste = view.draws(Part::Paste);
        let paste = paste.then(|| self.sheet_button(kind, Part::Paste, PASTE, window, cx));
        let add = view.draws(Part::Add);
        let add = add.then(|| self.sheet_button(kind, Part::Add, ADD, window, cx));
        div()
            .w_full()
            .py(px(COLUMN_GAP))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(COLUMN_GAP))
            .child(ui_focus_id(find, Part::Find.id(kind), focused))
            .child(ui_id(count, kind.id("count")))
            .children(paste)
            .children(add)
            .into_any_element()
    }

    fn sheet_list(&self, kind: Kind, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let sheet = &self.sheets[kind].sheet;
        let focused = self.sheets[kind].list.is_focused(window);
        let spare = (f32::from(window.viewport_size().height) - BESIDE_ROWS) / ROW_HEIGHT;
        let height = spare.floor().max(ROWS_MIN) * ROW_HEIGHT + 2.0 * theme::HAIRLINE;
        let list = div()
            .id(SharedString::from(Part::List.id(kind)))
            .role(Role::ListBox)
            .aria_label(kind.words().title)
            .track_focus(&self.sheets[kind].list)
            .relative()
            .w_full()
            .h(px(height))
            .rounded(px(theme::RADIUS_MAX));
        let list = if sheet.is_empty() {
            let none = if sheet.data().lines.is_empty() {
                kind.words().none
            } else {
                NO_MATCHES
            };
            let line = div()
                .h(px(ROW_HEIGHT))
                .px(px(COLUMN_GAP))
                .flex()
                .items_center()
                .text_color(theme::MUTED)
                .child(none);
            list.child(ui_id(line, kind.id("none")))
        } else {
            let rows = uniform_list(
                kind.id("rows"),
                sheet.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                    range.map(|at| this.sheet_row(kind, at, window, cx)).collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.sheets[kind].scroll)
            .size_full();
            let handle = self.sheets[kind].scroll.0.borrow().base_handle.clone();
            list.child(rows).child(scrollbar(kind.id("scrollbar"), &handle))
        };
        let line = if focused && window.last_input_was_keyboard() {
            theme::FG
        } else {
            theme::LINE_STRONG
        };
        ui_focus_id(list.hairline_frame(line, window), Part::List.id(kind), focused).into_any_element()
    }

    fn sheet_row(&self, kind: Kind, at: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let sheet = &self.sheets[kind].sheet;
        let Some(line) = sheet.row(at) else {
            return div().into_any_element();
        };
        let (name, value, whose) = (&line.name, &line.value, line.whose.as_deref());
        // One line, and no more of it than can be seen.
        let shown: SharedString = if line.hidden && !value.reveal().is_empty() {
            HIDDEN.into()
        } else {
            let chars = value.reveal().chars().take(300);
            chars
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>()
                .into()
        };
        let chosen = sheet.at() == Some(at);
        let marked = chosen && self.sheets[kind].list.is_focused(window) && window.last_input_was_keyboard();
        let ink = if whose.is_some() { theme::MUTED } else { theme::FG };
        let width = NAME_WIDTH.min(self.sheet_width() * NAME_PART);
        let id = kind.id(&format!("row:{name}"));
        let group = SharedString::from(format!("{id}.group"));
        let more = {
            let id = kind.id(&format!("more:{name}"));
            let button = div()
                .id(SharedString::from(id.clone()))
                .role(Role::Button)
                .aria_label(MORE)
                .tooltip(|_, cx| tooltip(MORE, cx))
                .absolute()
                .top_0()
                .right_0()
                .h_full()
                .w(px(ROW_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .opacity(0.0)
                .bg(if chosen { theme::FILL_SELECTED } else { theme::BG })
                .group_hover(group.clone(), |d| d.opacity(1.0))
                .child(icon(Icon::More, FIND_ICON, theme::MUTED))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.go_to_row(kind, at, cx);
                    this.row_menu(kind, cx);
                }));
            ui_id(button, id)
        };
        let pressed = id.clone();
        let drawn = div()
            .id(SharedString::from(id.clone()))
            .role(Role::ListBoxOption)
            .aria_label(name.clone())
            .aria_value(match whose {
                Some(whose) => format!("{shown}, {}", SET_FOR.replace("{whose}", whose)),
                None => shown.to_string(),
            })
            .aria_selected(chosen)
            .aria_position_in_set(at + 1)
            .aria_size_of_set(sheet.len())
            .relative()
            .w_full()
            .h(px(ROW_HEIGHT))
            .px(px(COLUMN_GAP))
            .flex()
            .items_center()
            .line_height(px(LINE_HEIGHT))
            .map(|d| {
                if chosen {
                    d.bg(theme::FILL_SELECTED)
                } else {
                    d.hover(|s| s.bg(theme::FILL_HOVER))
                }
            })
            .children(line.style.as_ref().map(|style| {
                let drawn = own_icon::tab_icon(Icon::Shell, style, theme::MUTED);
                ui_id(
                    div().flex_none().mr(px(COLUMN_GAP)).child(drawn),
                    kind.id(&format!("icon:{name}")),
                )
            }))
            .child(
                div()
                    .flex_none()
                    .w(px(width - COLUMN_GAP))
                    .pr(px(COLUMN_GAP))
                    .truncate()
                    .text_color(ink)
                    .child(name.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme::MUTED)
                    .child(shown),
            )
            .children(whose.map(|whose| {
                div()
                    .flex_none()
                    .pl(px(COLUMN_GAP))
                    .text_size(px(SMALL_SIZE))
                    .text_color(theme::MUTED)
                    .child(whose.to_owned())
            }))
            .group(group)
            .child(more)
            .when(marked, |d| d.child(theme::focus_ring(window)))
            .children(menu::stand(&id, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                    this.sheets[kind].sheet.go(at);
                    cx.notify();
                }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if press::means(&pressed, event.click_count(), cx) && event.click_count() == 2 {
                    this.edit_chosen(kind, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                    this.go_to_row(kind, at, cx);
                    this.row_menu(kind, cx);
                }),
            );
        ui_id(drawn, id).into_any_element()
    }

    /// What the last change did, in a line that keeps its room.
    fn sheet_told(&self, kind: Kind, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let place = div()
            .w_full()
            .min_h(px(CELL_HEIGHT))
            .flex()
            .items_center()
            .gap(px(COLUMN_GAP))
            .text_size(px(SMALL_SIZE))
            .line_height(px(SMALL_LINE_HEIGHT));
        let Some(told) = self.sheets[kind].sheet.told() else {
            return place.into_any_element();
        };
        let text = div()
            .id(SharedString::from(kind.id("told")))
            .role(Role::Status)
            .aria_label(told.text.clone())
            .min_w_0()
            .text_color(if told.error { theme::ERROR.color } else { theme::MUTED })
            .child(told.text);
        let undo = self.sheets[kind].draws(Part::Undo).then(|| {
            let drawn = button::word(Part::Undo.id(kind), UNDO, false, window);
            self.part_button(kind, drawn, Part::Undo, window, cx)
        });
        place
            .child(ui_id(text, kind.id("told")))
            .children(undo)
            .into_any_element()
    }

    /// How wide the lines of the sheet are.
    fn sheet_width(&self) -> f32 {
        if self.narrow {
            (self.lines.unwrap_or(self.place.1) - 2.0 * PADDING).min(CONTENT_WIDTH)
        } else {
            self.grid.content
        }
    }
}
