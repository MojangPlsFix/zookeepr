//! How the list and its fields are drawn.

use gpui::{MouseButton, uniform_list};

use super::*;
use crate::ui::palette::NO_MATCHES;
use crate::vm::settings::REMOVE;
use crate::vm::settings::sheet::{ADD, Fields, KEPT, NEW, NONE, OWN, PASTE, Row, SET_FOR, UNDO};
use crate::vm::variables::{TITLE, is_private};

impl SettingsView {
    /// Its lines, behind the rows of its category.
    pub(in crate::ui::settings) fn sheet_lines(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> [AnyElement; Shown::SHEET_LINES] {
        let fields = self.sheet.sheet.fields();
        [
            self.sheet_bar(window, cx),
            self.sheet_list(window, cx),
            self.sheet_told(window, cx),
            fields.map_or_else(|| div().into_any_element(), |f| self.name_line(f, window)),
            fields.map_or_else(|| div().into_any_element(), |f| self.value_line(f, window)),
            self.sheet_foot(fields, window, cx),
        ]
    }

    /// `drawn` as the button `part`.
    fn part_button(&self, drawn: Stateful<Div>, part: Part, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let handle = self.sheet.handle(part, cx);
        let focused = handle.is_focused(window);
        let drawn = drawn
            .track_focus(&handle)
            .when(focused && window.last_input_was_keyboard(), |d| {
                d.child(theme::focus_ring(window))
            })
            // Enter and Space act on key down; GPUI's key-up click for them is ignored.
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !event.is_keyboard() {
                    this.press_part(part, window, cx);
                }
            }));
        ui_focus_id(drawn, part.id(), focused).into_any_element()
    }

    fn sheet_button(&self, part: Part, label: &'static str, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let drawn = button::button(part.id(), label, button::Kind::Plain, false, window).h(px(button::SMALL_HEIGHT));
        self.part_button(drawn, part, window, cx)
    }

    fn sheet_bar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let sheet = &self.sheet.sheet;
        let focused = self.sheet.find.focus_handle(cx).is_focused(window);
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
            .child(div().flex_1().min_w_0().child(self.sheet.find.clone()));
        let count = div()
            .id("variables.count")
            .role(Role::Status)
            .aria_label(sheet.count())
            .flex_none()
            .pr(px(FILL_INSET / 2.0))
            .font(tabular_font(400))
            .text_color(theme::MUTED)
            .child(sheet.count());
        let open = !sheet.data().locked;
        div()
            .w_full()
            .py(px(COLUMN_GAP))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(COLUMN_GAP))
            .child(ui_focus_id(find, Part::Find.id(), focused))
            .child(ui_id(count, "variables.count"))
            .when(open, |d| {
                d.child(self.sheet_button(Part::Paste, PASTE, window, cx))
                    .child(self.sheet_button(Part::Add, ADD, window, cx))
            })
            .into_any_element()
    }

    fn sheet_list(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let sheet = &self.sheet.sheet;
        let focused = self.sheet.list.is_focused(window);
        let spare = (f32::from(window.viewport_size().height) - BESIDE_ROWS) / ROW_HEIGHT;
        let height = spare.floor().clamp(ROWS.0, ROWS.1) * ROW_HEIGHT + 2.0 * theme::HAIRLINE;
        let list = div()
            .id(Part::List.id())
            .role(Role::ListBox)
            .aria_label(TITLE)
            .track_focus(&self.sheet.list)
            .relative()
            .w_full()
            .h(px(height))
            .rounded(px(theme::RADIUS_MAX));
        let list = if sheet.is_empty() {
            let none = if sheet.data().lines.is_empty() {
                NONE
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
            list.child(ui_id(line, "variables.none"))
        } else {
            let rows = uniform_list(
                "variables.rows",
                sheet.len(),
                cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                    range.map(|at| this.sheet_row(at, window, cx)).collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.sheet.scroll)
            .size_full();
            let handle = self.sheet.scroll.0.borrow().base_handle.clone();
            list.child(rows).child(scrollbar("variables.scrollbar", &handle))
        };
        let line = if focused && window.last_input_was_keyboard() {
            theme::FG
        } else {
            theme::LINE_STRONG
        };
        ui_focus_id(list.hairline_frame(line, window), Part::List.id(), focused).into_any_element()
    }

    fn sheet_row(&self, at: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let sheet = &self.sheet.sheet;
        let Some(row) = sheet.row(at) else {
            return div().into_any_element();
        };
        let (name, value, hidden, whose, wrong) = match row {
            Row::New(draft) => (draft.name.as_str(), &draft.value, false, None, draft.wrong.is_some()),
            Row::Line(line, draft) => (
                line.name.as_str(),
                &line.value,
                line.hidden,
                line.whose.as_deref(),
                draft.is_some_and(|draft| draft.wrong.is_some()),
            ),
        };
        let hidden = hidden || is_private(name);
        // One line, and no more of it than can be seen.
        let shown: SharedString = if hidden && !value.reveal().is_empty() {
            HIDDEN.into()
        } else {
            let chars = value.reveal().chars().take(300);
            chars
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>()
                .into()
        };
        let chosen = sheet.at() == Some(at);
        let marked = chosen && self.sheet.list.is_focused(window) && window.last_input_was_keyboard();
        let ink = match (wrong, whose, name.is_empty()) {
            (true, ..) => theme::ERROR.color,
            (_, Some(_), _) | (.., true) => theme::MUTED,
            _ => theme::FG,
        };
        let title = if name.is_empty() { NEW } else { name };
        let width = NAME_WIDTH.min((self.field_width() + LABEL_WIDTH) * NAME_PART);
        let id = match row {
            Row::New(_) => "variables.new".to_owned(),
            Row::Line(line, _) => format!("variables.row:{}", line.name),
        };
        let drawn = div()
            .id(SharedString::from(id.clone()))
            .role(Role::ListBoxOption)
            .aria_label(title.to_owned())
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
            .child(
                div()
                    .flex_none()
                    .w(px(width - COLUMN_GAP))
                    .pr(px(COLUMN_GAP))
                    .truncate()
                    .text_color(ink)
                    .child(title.to_owned()),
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
            .when(marked, |d| d.child(theme::focus_ring(window)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    this.go_to_row(at, window, cx);
                    if event.click_count == 2 && this.sheet.sheet.fields().is_some_and(|fields| fields.open) {
                        this.focus_part(Part::Value, window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }),
            );
        ui_id(drawn, id).into_any_element()
    }

    /// What the last change did, in a line that keeps its room.
    fn sheet_told(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let place = div()
            .w_full()
            .min_h(px(CELL_HEIGHT))
            .flex()
            .items_center()
            .gap(px(COLUMN_GAP))
            .text_size(px(SMALL_SIZE))
            .line_height(px(SMALL_LINE_HEIGHT));
        let Some(told) = self.sheet.sheet.told() else {
            return place.into_any_element();
        };
        let text = div()
            .id("variables.told")
            .role(Role::Status)
            .aria_label(told.text.clone())
            .min_w_0()
            .text_color(if told.error { theme::ERROR.color } else { theme::MUTED })
            .child(told.text.clone());
        let undo = told.can_undo() && !self.sheet.sheet.data().locked;
        let undo = undo.then(|| {
            let drawn = button::word(Part::Undo.id(), UNDO, false, window);
            self.part_button(drawn, Part::Undo, window, cx)
        });
        place
            .child(ui_id(text, "variables.told"))
            .children(undo)
            .into_any_element()
    }

    /// A field with its name before it, and what is wrong with it below.
    fn field_line(&self, label: &'static str, field: AnyElement, wrong: Option<&str>) -> Div {
        let name = div()
            .flex_none()
            .w(px(LABEL_WIDTH))
            .line_height(px(CELL_HEIGHT))
            .text_color(theme::MUTED)
            .child(label);
        let wrong = wrong.map(|why| {
            let line = div()
                .pt(px(COLUMN_GAP / 2.0))
                .text_size(px(SMALL_SIZE))
                .line_height(px(SMALL_LINE_HEIGHT))
                .text_color(theme::ERROR.color)
                .child(why.to_owned());
            ui_id(line, "variables.error")
        });
        div()
            .w_full()
            .flex()
            .when(self.tight, |d| d.flex_col())
            .child(name)
            .child(div().flex_1().min_w_0().child(field).children(wrong))
    }

    /// The text of a field that cannot be typed in.
    fn read_only(part: Part, label: &'static str, text: String) -> AnyElement {
        let text = div()
            .id(part.id())
            .role(Role::Label)
            .aria_label(label)
            .aria_value(text.clone())
            .w_full()
            .text_color(theme::MUTED)
            .child(text);
        ui_id(text, part.id()).into_any_element()
    }

    fn name_line(&self, fields: Fields<'_>, window: &Window) -> AnyElement {
        let wrong = fields
            .wrong
            .filter(|(field, _)| *field == Field::Name)
            .map(|(_, why)| why);
        let focused = self.sheet.typing == Some(Field::Name);
        let line = match () {
            () if wrong.is_some() => theme::ERROR.color,
            () if focused => theme::FG_STRONG,
            () if fields.open => theme::LINE_STRONG,
            () => theme::LINE,
        };
        let inside = if fields.open {
            ui_focus_id(self.sheet.name.clone(), Part::Name.id(), focused).into_any_element()
        } else {
            Self::read_only(Part::Name, FIELDS[0], fields.name.to_owned())
        };
        let field = div()
            .relative()
            .w_full()
            .h(px(CELL_HEIGHT))
            .px(px(COLUMN_GAP))
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(px(theme::RADIUS_MAX))
            .child(div().flex_1().min_w_0().truncate().child(inside))
            .hairline_frame(line, window);
        self.field_line(FIELDS[0], field.into_any_element(), wrong)
            .into_any_element()
    }

    fn value_line(&self, fields: Fields<'_>, window: &Window) -> AnyElement {
        let wrong = fields
            .wrong
            .filter(|(field, _)| *field == Field::Value)
            .map(|(_, why)| why);
        let focused = self.sheet.typing == Some(Field::Value);
        let line = match () {
            () if wrong.is_some() => theme::ERROR.color,
            () if focused => theme::FG_STRONG,
            () if fields.open => theme::LINE_STRONG,
            () => theme::LINE,
        };
        let covered = fields.hidden && !focused && !fields.value.is_empty();
        let text = if covered { HIDDEN } else { fields.value };
        let height = self.value_rows(text, window).max(VALUE_LINES) * LINE_HEIGHT;
        let inside = if fields.open {
            ui_focus_id(
                div().size_full().child(self.sheet.value.clone()),
                Part::Value.id(),
                focused,
            )
            .into_any_element()
        } else {
            Self::read_only(Part::Value, FIELDS[1], text.to_owned())
        };
        let scrolled = div()
            .id("variables.value.scroll")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.sheet.value_scroll)
            .px(px(COLUMN_GAP))
            .py(px(VALUE_PADDING))
            .line_height(px(LINE_HEIGHT))
            .child(div().flex_none().w_full().h(px(height)).child(inside));
        let field = div()
            .relative()
            .w_full()
            .h(px(VALUE_LINES * LINE_HEIGHT + 2.0 * (VALUE_PADDING + theme::HAIRLINE)))
            .rounded(px(theme::RADIUS_MAX))
            .child(scrolled)
            .child(scrollbar("variables.value.scrollbar", &self.sheet.value_scroll))
            .hairline_frame(line, window);
        self.field_line(FIELDS[1], field.into_any_element(), wrong)
            .pt(px(COLUMN_GAP))
            .into_any_element()
    }

    fn sheet_foot(&self, fields: Option<Fields<'_>>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let whose = fields.and_then(|fields| fields.whose);
        let note = whose.map_or(KEPT.to_owned(), |whose| SET_FOR.replace("{whose}", whose));
        let act = (fields.is_some() && !self.sheet.sheet.data().locked).then(|| {
            let label = if whose.is_some() { OWN } else { REMOVE };
            self.sheet_button(Part::Act, label, window, cx)
        });
        let indent = fields.is_some() && !self.tight;
        let note = div()
            .flex_1()
            .min_w_0()
            .pr(px(COLUMN_GAP))
            .text_size(px(SMALL_SIZE))
            .line_height(px(SMALL_LINE_HEIGHT))
            .text_color(theme::MUTED)
            .child(note);
        div()
            .w_full()
            .pt(px(COLUMN_GAP))
            .flex()
            .items_center()
            .when(indent, |d| d.child(div().flex_none().w(px(LABEL_WIDTH))))
            .child(ui_id(note, "variables.note"))
            .children(act)
            .into_any_element()
    }
}
