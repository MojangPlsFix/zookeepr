//! How the list and its fields are drawn.

use gpui::{MouseButton, uniform_list};

use super::*;
use crate::ui::palette::NO_MATCHES;
use crate::ui::press;
use crate::vm::settings::REMOVE;
use crate::vm::settings::sheet::{ADD, Fields, ODD, OWN, PASTE, Row, SET_FOR, TWINS, UNDO, spelled_out};

impl SettingsView {
    /// Its lines, behind the rows of its category.
    pub(in crate::ui::settings) fn sheet_lines(
        &self,
        kind: Kind,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> [AnyElement; Shown::SHEET_LINES] {
        let fields = self.sheets[kind].sheet.fields();
        [
            self.sheet_bar(kind, window, cx),
            self.sheet_list(kind, window, cx),
            self.sheet_told(kind, window, cx),
            fields.map_or_else(|| div().into_any_element(), |f| self.name_line(kind, f, window)),
            fields.map_or_else(|| div().into_any_element(), |f| self.value_line(kind, f, window)),
            self.sheet_foot(kind, fields, window, cx),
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
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, _| this.aim(kind)))
            // Enter and Space act on key down; GPUI's key-up click for them is ignored.
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                // What comes under the pointer once one is removed is not removed as well.
                let again = part == Part::Act && press::is_second(event.click_count());
                if !event.is_keyboard() && !again {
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
        let height = spare.floor().clamp(ROWS.0, ROWS.1) * ROW_HEIGHT + 2.0 * theme::HAIRLINE;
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
        let Some(row) = sheet.row(at) else {
            return div().into_any_element();
        };
        let (name, value, whose, wrong) = match row {
            Row::Typed(gone, draft) => {
                let wrong = draft.wrong.is_some() || gone.is_some();
                (draft.name(), draft.value(), None, wrong)
            }
            Row::Line(line, draft) => (
                line.name.as_str(),
                &line.value,
                line.whose.as_deref(),
                draft.is_some_and(|draft| draft.wrong.is_some()),
            ),
        };
        let hidden = sheet.hides(row);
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
        let marked = chosen && self.sheets[kind].list.is_focused(window) && window.last_input_was_keyboard();
        let ink = match (wrong, whose, name.is_empty()) {
            (true, ..) => theme::ERROR.color,
            (_, Some(_), _) | (.., true) => theme::MUTED,
            _ => theme::FG,
        };
        let title = if name.is_empty() { kind.words().new } else { name };
        let width = NAME_WIDTH.min((self.field_width() + LABEL_WIDTH) * NAME_PART);
        let id = match row {
            Row::Typed(None, _) => kind.id("new"),
            Row::Typed(Some(gone), _) => kind.id(&format!("gone:{gone}")),
            Row::Line(line, _) => kind.id(&format!("row:{}", line.name)),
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
                    let rows = kind.id("rows");
                    if !(press::is_second(event.click_count) && press::chose(&rows, cx)) {
                        press::means(&rows, event.click_count, cx);
                        this.go_to_row(kind, at, window, cx);
                    } else if this.sheets[kind].sheet.fields().is_some_and(|fields| fields.open) {
                        // Of the one the first press chose: its row may be elsewhere by now.
                        this.enter_fields(kind, window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    }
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

    /// A field with its name before it, and what is wrong with it below.
    fn field_line(&self, kind: Kind, label: &'static str, field: AnyElement, wrong: Option<&str>) -> Div {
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
            ui_id(line, kind.id("error"))
        });
        div()
            .w_full()
            .flex()
            .when(self.tight, |d| d.flex_col())
            .child(name)
            .child(div().flex_1().min_w_0().child(field).children(wrong))
    }

    /// The text of a field that cannot be typed in.
    fn read_only(kind: Kind, part: Part, label: &'static str, text: String) -> AnyElement {
        let text = div()
            .id(SharedString::from(part.id(kind)))
            .role(Role::Label)
            .aria_label(label)
            .aria_value(text.clone())
            .w_full()
            .text_color(theme::MUTED)
            .child(text);
        ui_id(text, part.id(kind)).into_any_element()
    }

    fn name_line(&self, kind: Kind, fields: Fields<'_>, window: &Window) -> AnyElement {
        let wrong = fields
            .wrong
            .filter(|(field, _)| *field == Field::Name)
            .map(|(_, why)| why);
        let focused = self.sheets[kind].typing == Some(Field::Name);
        let line = match () {
            () if wrong.is_some() => theme::ERROR.color,
            () if focused => theme::FG_STRONG,
            () if fields.takes(Field::Name) => theme::LINE_STRONG,
            () => theme::LINE,
        };
        let inside = if fields.takes(Field::Name) {
            ui_focus_id(self.sheets[kind].name.clone(), Part::Name.id(kind), focused).into_any_element()
        } else {
            Self::read_only(
                kind,
                Part::Name,
                kind.words().fields[0],
                spelled_out(fields.name, false),
            )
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
        self.field_line(kind, kind.words().fields[0], field.into_any_element(), wrong)
            .into_any_element()
    }

    fn value_line(&self, kind: Kind, fields: Fields<'_>, window: &Window) -> AnyElement {
        let wrong = fields
            .wrong
            .filter(|(field, _)| *field == Field::Value)
            .map(|(_, why)| why);
        let focused = self.sheets[kind].typing == Some(Field::Value);
        let line = match () {
            () if wrong.is_some() => theme::ERROR.color,
            () if focused => theme::FG_STRONG,
            () if fields.takes(Field::Value) => theme::LINE_STRONG,
            () => theme::LINE,
        };
        let covered = fields.hidden && !focused && !fields.value.is_empty();
        let text = if covered {
            HIDDEN.to_owned()
        } else {
            spelled_out(fields.value, true)
        };
        let height = self.value_rows(&text, window).max(VALUE_LINES) * LINE_HEIGHT;
        let inside = if fields.takes(Field::Value) {
            ui_focus_id(
                div().size_full().child(self.sheets[kind].value.clone()),
                Part::Value.id(kind),
                focused,
            )
            .into_any_element()
        } else {
            Self::read_only(kind, Part::Value, kind.words().fields[1], text)
        };
        let scrolled = div()
            .id(SharedString::from(kind.id("value.scroll")))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.sheets[kind].value_scroll)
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
            .child(scrollbar(kind.id("value.scrollbar"), &self.sheets[kind].value_scroll))
            .hairline_frame(line, window);
        self.field_line(kind, kind.words().fields[1], field.into_any_element(), wrong)
            .pt(px(COLUMN_GAP))
            .into_any_element()
    }

    fn sheet_foot(
        &self,
        kind: Kind,
        fields: Option<Fields<'_>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let whose = fields.and_then(|fields| fields.whose);
        let odd = fields.and_then(|fields| fields.odd.into_iter().flatten().next());
        let twin = self.sheets[kind].sheet.twin();
        let note = match (whose, odd, twin) {
            (Some(whose), ..) => SET_FOR.replace("{whose}", whose),
            (None, Some(what), _) => ODD.replace("{what}", what),
            (None, None, Some((name, first))) => TWINS[usize::from(first)].replace("{name}", name),
            (None, None, None) => kind.words().note.to_owned(),
        };
        let act = self.sheets[kind].draws(Part::Act).then(|| {
            let label = if whose.is_some() { OWN } else { REMOVE };
            self.sheet_button(kind, Part::Act, label, window, cx)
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
            .child(ui_id(note, kind.id("note")))
            .children(act)
            .into_any_element()
    }
}
