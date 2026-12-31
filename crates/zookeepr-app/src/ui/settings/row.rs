//! A row of the settings page: its name and what it is about, its values, which end on one line in all rows, and behind them
//! what takes a value away: the cross of a shortcut and `Reset`.

use super::*;
use crate::ui::{button, tabs};

impl SettingsView {
    /// The field of `cell` while its value is typed.
    fn input(&self, cell: &Cell, window: &Window, cx: &gpui::App) -> Option<AnyElement> {
        let edit = self.edit_in(&cell.id)?;
        // What was typed was refused, which its row says too.
        let refused = edit.wrong.is_some();
        let focused = edit.input.read(cx).focus_handle(cx).is_focused(window);
        let line = if refused { theme::ERROR.color } else { theme::FG_STRONG };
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
            .hairline_frame(line, window);
        Some(ui_focus_id(field, cell.id.clone(), focused).into_any_element())
    }

    pub(super) fn cell(&self, cell: &Cell, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(input) = self.input(cell, window, cx) {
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
        // A sound set to none, or settings that cannot be changed.
        if !live && matches!(cell.look, Look::Remove | Look::Play) {
            let off = button::Off {
                id: cell.id.clone().into(),
                focus: None,
                sign: sign_of(cell.look),
                size: (CELL_HEIGHT, CLOSE_ICON),
                label: name.into(),
            };
            return button::off(off, window, move |_, cx| tabs::tooltip(&label, cx));
        }
        let ink = match cell.look {
            _ if !live => theme::MUTED,
            _ if recording => theme::FG_STRONG,
            Look::Word { chosen: true } => theme::FG_STRONG,
            Look::Switch(true) | Look::Field { set: true } | Look::Select | Look::Action => theme::FG,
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
            .line_height(px(LINE_HEIGHT))
            .text_color(ink)
            // A long one takes a second line.
            .when(self.tight, |d| {
                d.h_auto().min_h(px(CELL_HEIGHT)).max_w_full().whitespace_normal()
            })
            // The fill alone, as in the panel, and what is chosen has a stronger one. The ink stays: GPUI finds that of a
            // text by the last move of the pointer, so it would stay behind when the page scrolls away under it.
            .when(live && !matches!(cell.look, Look::Word { chosen: true }), |d| {
                d.hover(|s| s.bg(theme::FILL_HOVER))
            });
        let toggled = |on: bool| if on { Toggled::True } else { Toggled::False };
        let drawn = match cell.look {
            Look::Switch(on) => base
                .role(Role::Switch)
                .aria_toggled(toggled(on))
                .gap(px(COLUMN_GAP))
                // Its frame ends where the fields' do.
                .mr(px(-COLUMN_GAP))
                // As wide on as off: what stands before it stays in its column.
                .child(div().min_w(px(SWITCH_WORD)).flex().justify_end().child(label))
                .child(switch(on, if live { ink } else { theme::FAINT }, window)),
            Look::Word { chosen } => base
                .role(Role::RadioButton)
                .aria_toggled(toggled(chosen))
                .when(chosen, |d| d.bg(theme::FILL_SELECTED))
                .child(label),
            Look::Field { .. } | Look::Action => base
                // one-look: the value of a setting, which a press turns into the field it looks like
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
            Look::Select => self.select_box(base, cell, window, cx),
            // While it waits for the keys it is a field like the others.
            Look::Unset if recording => base
                // one-look: as the fields
                .role(Role::Button)
                .child(label)
                .hairline_frame(theme::FG_STRONG, window),
            Look::Unset | Look::Button => base.role(Role::Button).child(label),
            Look::Remove | Look::Play => base
                .role(Role::Button)
                .w(px(CELL_HEIGHT))
                .px_0()
                .tooltip(move |_, cx| tabs::tooltip(&label, cx))
                .child(icon(sign_of(cell.look), CLOSE_ICON, theme::MUTED)),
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
        let refused = self.refused.as_ref().filter(|(path, _)| row.holds(path));
        let wrong = refused
            .map(|(_, why)| why.clone())
            .or_else(|| self.wrong_in(row).cloned())
            .or_else(|| row.problem.clone())
            .or_else(|| row.failed.clone());
        let shortcut = row.shortcut();
        let tall = row.about.is_some() && !shortcut;
        let names = div()
            .flex_grow_1()
            .flex_basis(px(if tall { NAMES_WIDTH } else { SHORT_WIDTH }))
            .min_w_0()
            .max_w(px(if self.narrow { CONTENT_WIDTH } else { NAMES_MAX }))
            .flex()
            .flex_col()
            // On a line with the controls, which are as high.
            .child(
                div()
                    .line_height(px(CELL_HEIGHT))
                    .text_color(theme::FG)
                    .child(row.title.clone()),
            )
            .children(row.about.as_ref().map(|about| {
                // The default stays on one line with its name.
                small(about.replace("Default: ", "Default:\u{a0}"), theme::MUTED)
            }))
            .children(wrong.map(|why| ui_id(small(why, theme::ERROR.color), format!("settings.error:{}", row.id))));
        // The cross shows while the pointer is on the row or the focus in it; it can always be found by its name.
        let group = SharedString::from(format!("settings.row:{}", row.id));
        let cells = || row.cells.iter().chain(&row.reset);
        let here = cells().any(|cell| self.stops.get(&cell.id).is_some_and(|stop| stop.is_focused(window)));
        let (crosses, values): (Vec<&Cell>, Vec<&Cell>) = row.cells.iter().partition(|cell| cell.look == Look::Remove);
        let values: Vec<AnyElement> = values.into_iter().map(|cell| self.cell(cell, window, cx)).collect();
        let cross = crosses.first().map(|cell| {
            div()
                .when(!here, |d| d.opacity(0.0).group_hover(group.clone(), |s| s.opacity(1.0)))
                .child(self.cell(cell, window, cx))
        });
        let trails = cross.is_some() || row.reset.is_some();
        let mut reset = row.reset.as_ref().map(|cell| self.cell(cell, window, cx));
        // In a narrow page `Reset` of a shortcut stands below its keys, beside the line that says the default.
        let below = reset.take_if(|_| self.narrow && !self.tight && shortcut);
        let tight = self.tight;
        // In a narrow page only the shortcuts keep the room for what may come: their keys are a column.
        let trail = (trails || !tight && (!self.narrow || shortcut)).then(|| {
            div()
                .map(|d| {
                    if tight {
                        d.w_full().justify_end()
                    } else if self.narrow {
                        d
                    } else {
                        d.w(px(TRAIL_WIDTH))
                    }
                })
                .flex_none()
                .flex()
                .when(shortcut, |d| {
                    d.child(div().flex_none().size(px(CELL_HEIGHT)).children(cross))
                })
                .children(reset)
        });
        let line = div()
            .max_w_full()
            .flex()
            .gap(px(COLUMN_GAP))
            .when(tight, |d| d.w_full().flex_col().gap(px(COLUMN_GAP / 2.0)))
            .child(
                div()
                    .when(tight, |d| d.w_full())
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(COLUMN_GAP / 2.0))
                    .children(values),
            )
            .children(trail);
        let controls = div()
            .flex_none()
            .max_w_full()
            .ml_auto()
            .when(tight, |d| d.w_full())
            .flex()
            .flex_col()
            .items_end()
            .child(line)
            .children(below.map(|reset| {
                let cross = div().flex_none().w(px(CELL_HEIGHT));
                div().flex().gap(px(COLUMN_GAP)).child(reset).child(cross)
            }));
        let bare = row.cells.is_empty() && row.reset.is_none();
        ui_id(
            div()
                .group(group)
                .w_full()
                .flex()
                .flex_wrap()
                .items_start()
                .gap_x(px(COLUMN_GAP))
                .py(px(if tall { TALL_ROW_PADDING } else { ROW_PADDING }))
                .when(row.entry(), |d| d.pl(px(INDENT)))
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

/// The sign of a button without a word.
fn sign_of(look: Look) -> Icon {
    if look == Look::Play { Icon::Play } else { Icon::Close }
}
