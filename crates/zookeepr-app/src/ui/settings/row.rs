//! A row of the settings page: its name and what it is about, its controls and its `Reset`.

use super::*;

impl SettingsView {
    /// The field of `cell` while its value is typed.
    fn input(&self, cell: &Cell, window: &Window) -> Option<AnyElement> {
        let edit = self.editing.as_ref().filter(|edit| edit.stop == cell.id)?;
        let field = div()
            .relative()
            .w(px(EDIT_WIDTH))
            .max_w_full()
            .h(px(CELL_HEIGHT))
            .px(px(COLUMN_GAP))
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(px(theme::RADIUS_MAX))
            .child(edit.input.clone())
            .hairline_frame(theme::FG_STRONG, window);
        Some(ui_focus_id(field, cell.id.clone(), true).into_any_element())
    }

    pub(super) fn cell(&self, cell: &Cell, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(input) = self.input(cell, window) {
            return input;
        }
        let live = cell.act.is_some();
        let recording =
            self.recording.is_some() && matches!(cell.act, Some(Act::Record(id)) if self.recording == Some(id));
        let (label, name) = if recording {
            (RECORDING.to_owned(), format!("{RECORDING}, Escape cancels"))
        } else {
            (cell.label.clone(), cell.name.clone())
        };
        let ink = match cell.look {
            _ if !live => theme::FAINT,
            _ if recording => theme::FG_STRONG,
            Look::Word { chosen: true } => theme::FG_STRONG,
            Look::Switch(true) | Look::Field { set: true } | Look::Action => theme::FG,
            _ => theme::MUTED,
        };
        let base = div()
            .id(SharedString::from(cell.id.clone()))
            .aria_label(name)
            .relative()
            .h(px(CELL_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .px(px(COLUMN_GAP))
            .rounded(px(theme::RADIUS_MAX))
            .text_color(ink)
            // A long one takes a second line.
            .when(self.tight, |d| {
                d.h_auto().min_h(px(CELL_HEIGHT)).max_w_full().whitespace_normal()
            })
            .when(live, |d| {
                d.hover(|s| s.bg(theme::FILL_HOVER).text_color(theme::FG_STRONG))
            });
        let toggled = |on: bool| if on { Toggled::True } else { Toggled::False };
        let drawn = match cell.look {
            Look::Switch(on) => base
                .role(Role::Switch)
                .aria_toggled(toggled(on))
                .gap(px(COLUMN_GAP))
                // Its frame ends where the fields' do.
                .mr(px(-COLUMN_GAP))
                .child(label)
                .child(switch(on, if live { ink } else { theme::FAINT }, window)),
            Look::Word { chosen } => base
                .role(Role::RadioButton)
                .aria_toggled(toggled(chosen))
                .when(chosen, |d| d.bg(theme::FILL_SELECTED))
                .child(label),
            Look::Field { .. } | Look::Action => base
                .role(Role::Button)
                .min_w(px(FIELD_WIDTH))
                .font(tabular_font(400))
                .child(div().min_w_0().child(label))
                .hairline_frame(
                    if recording {
                        theme::FG_STRONG
                    } else {
                        theme::LINE_STRONG
                    },
                    window,
                ),
            Look::Button => base.role(Role::Button).child(label),
        };
        self.control(drawn, cell, !recording, window, cx)
    }

    /// `drawn` as the focus stop `cell`, with a focus `ring`; plain while the control cannot be used.
    pub(super) fn control(
        &self,
        drawn: Stateful<Div>,
        cell: &Cell,
        ring: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(handle) = self.stops.get(&cell.id).filter(|_| cell.act.is_some()) else {
            return ui_id(drawn, cell.id.clone()).into_any_element();
        };
        let focused = handle.is_focused(window);
        let id = cell.id.clone();
        let drawn = drawn
            .track_focus(handle)
            .when(focused && ring && window.last_input_was_keyboard(), |d| {
                d.child(theme::focus_ring(window))
            })
            // Enter and Space act on key down; GPUI's key-up click for them is ignored.
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !event.is_keyboard() {
                    this.activate(&id, window, cx);
                }
            }));
        ui_focus_id(drawn, cell.id.clone(), focused).into_any_element()
    }

    pub(super) fn row(&self, row: &Row, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let small = |text: String, color: theme::Color| {
            div()
                .text_size(px(SMALL_SIZE))
                .line_height(px(SMALL_LINE_HEIGHT))
                .text_color(color)
                .child(text)
        };
        let refused = self.refused.as_ref().filter(|(path, _)| *path == row.id);
        let wrong = refused.map(|(_, why)| why.clone()).or_else(|| row.problem.clone());
        let names = div()
            .flex_grow_1()
            .flex_basis(px(NAMES_WIDTH))
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .line_height(px(LINE_HEIGHT))
                    .text_color(theme::FG)
                    .child(row.title.clone()),
            )
            .children(row.about.clone().map(|about| small(about, theme::MUTED)))
            .children(wrong.map(|why| ui_id(small(why, theme::BLOCKED.color), format!("settings.error:{}", row.id))));
        let cells: Vec<AnyElement> = row.cells.iter().map(|cell| self.cell(cell, window, cx)).collect();
        let reset = row.reset.as_ref().map(|cell| self.cell(cell, window, cx));
        let tight = self.tight;
        let controls = div()
            .flex_none()
            .max_w_full()
            .flex()
            .gap(px(COLUMN_GAP))
            .when(tight, |d| d.w_full().flex_col().gap(px(COLUMN_GAP / 2.0)))
            .child(
                div()
                    .map(|d| if tight { d.w_full() } else { d.w(px(CELLS_WIDTH)) })
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(COLUMN_GAP / 2.0))
                    .children(cells),
            )
            .when(!tight || reset.is_some(), |d| {
                d.child(
                    div()
                        .map(|d| if tight { d.w_full() } else { d.w(px(RESET_WIDTH)) })
                        .flex_none()
                        .flex()
                        .justify_end()
                        .children(reset),
                )
            });
        let bare = row.cells.is_empty() && row.reset.is_none();
        ui_id(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(COLUMN_GAP))
                .py(px(ROW_PADDING))
                .child(names)
                .when(!bare, |d| d.child(controls)),
            format!("settings.row:{}", row.id),
        )
        .into_any_element()
    }
}

/// The frame and knob of a switch.
fn switch(on: bool, ink: theme::Color, window: &Window) -> impl IntoElement {
    div()
        .relative()
        .flex_none()
        .w(px(SWITCH.0))
        .h(px(SWITCH.1))
        .px(px(2.0))
        .flex()
        .items_center()
        .when(on, |d| d.justify_end())
        .rounded(px(theme::RADIUS_MAX))
        .child(div().size(px(KNOB)).rounded(px(theme::HAIRLINE)).bg(ink))
        .hairline_frame(if on { theme::MUTED } else { theme::LINE_STRONG }, window)
}
