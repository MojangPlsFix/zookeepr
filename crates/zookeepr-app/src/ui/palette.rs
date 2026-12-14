//! The palette overlay (M1.U19; mockup f3-palette; ui-spec `[metrics.palette]`, R4, R14, R15).
//!
//! Paints [`Palette`] state: scrim, 560 px box at 64 px from the top, the query field (a [`TextInput`]) with a
//! `fg` hairline while focused, result rows with the R4 match highlight and the chord as plain muted text, or
//! one `No matches` line. Keys reach it through the root dispatcher (`vm::keymap::dispatch`), which calls
//! [`PaletteView::handle_key`]; ranking and outcomes live in `vm/palette.rs`.

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable, FontWeight, HighlightStyle, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, StyledText, Window, div, font, px,
};

use crate::font_files;
use crate::ui::{
    test_ids::ui_id,
    text_input::{TextInput, TextInputEvent, TextInputStyle},
    theme,
};
use crate::vm::{
    keymap::PaletteKey,
    palette::{Mode, Outcome, Palette},
};

/// `metrics.palette.*`.
const WIDTH: f32 = 560.0;
const TOP: f32 = 64.0;
const QUERY_HEIGHT: f32 = 36.0;
const QUERY_PADDING_X: f32 = 12.0;
const LIST_PADDING_Y: f32 = 4.0;
const ROW_HEIGHT: f32 = 28.0;
const ROW_GAP: f32 = 8.0;
const ROW_PADDING_X: f32 = 12.0;
/// `type.roles.palette_query`.
const QUERY_SIZE: f32 = 15.0;
const QUERY_LINE: f32 = 20.0;
/// `type.roles.row`.
const ROW_SIZE: f32 = 13.0;
/// `type.roles.keyboard_hint`.
const HINT_SIZE: f32 = 12.0;
/// `type.weight_emphasis` (R4 matched characters).
const MATCH_WEIGHT: f32 = 600.0;
/// `copy.palette_command_placeholder`.
pub const COMMAND_PLACEHOLDER: &str = "Type a command";
/// `copy.no_matches`.
pub const NO_MATCHES: &str = "No matches";

pub struct PaletteView {
    palette: Palette,
    input: Entity<TextInput>,
}

impl PaletteView {
    /// Builds the overlay; the host focuses [`Focusable::focus_handle`] (the query) after opening.
    pub fn new(palette: Palette, cx: &mut Context<Self>) -> Self {
        let placeholder: SharedString = match palette.mode() {
            Mode::Commands | Mode::Settings => COMMAND_PLACEHOLDER.into(),
            Mode::Confirm { prompt, .. } => prompt.to_string().into(),
        };
        let input = cx.new(|cx| TextInput::new(placeholder, TextInputStyle::palette(), cx));
        cx.subscribe(&input, |this, input, _: &TextInputEvent, cx| {
            this.palette.set_query(input.read(cx).text());
            cx.notify();
        })
        .detach();
        Self { palette, input }
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    /// ↑/↓/Enter/Escape from the root dispatcher. The host closes the overlay on `Close`/`Run` and restores
    /// focus to the invoker (AC-TERM-08 rule).
    pub fn handle_key(&mut self, key: PaletteKey, cx: &mut Context<Self>) -> Outcome {
        let outcome = self.palette.handle(key);
        cx.notify();
        outcome
    }
}

impl Focusable for PaletteView {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for PaletteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.input.focus_handle(cx).is_focused(window);
        let query = div()
            .h(px(QUERY_HEIGHT))
            .px(px(QUERY_PADDING_X))
            .flex()
            .items_center()
            .text_size(px(QUERY_SIZE))
            .line_height(px(QUERY_LINE))
            .border_b(px(theme::HAIRLINE))
            .border_color(if focused { theme::FG } else { theme::BG })
            .child(ui_id(div().flex_1().child(self.input.clone()), "palette.query.input"));

        let results = self.palette.results();
        let mut list = div().py(px(LIST_PADDING_Y)).flex().flex_col();
        if results.is_empty() {
            list = list.child(ui_id(
                div()
                    .h(px(ROW_HEIGHT))
                    .px(px(ROW_PADDING_X))
                    .flex()
                    .items_center()
                    .text_color(theme::MUTED)
                    .child(NO_MATCHES),
                "palette.empty",
            ));
        }
        let selected = self.palette.selected_index();
        let highlight = HighlightStyle {
            color: Some(theme::FG_STRONG.into()),
            font_weight: Some(FontWeight(MATCH_WEIGHT)),
            ..Default::default()
        };
        for (row_index, ranked) in results.iter().enumerate() {
            let Some(item) = self.palette.items().get(ranked.index) else {
                continue;
            };
            let is_selected = row_index == selected;
            let title = StyledText::new(SharedString::from(item.title.to_string()))
                .with_highlights(ranked.ranges.iter().map(|r| (r.clone(), highlight)));
            let mut row = div()
                .h(px(ROW_HEIGHT))
                .px(px(ROW_PADDING_X))
                .gap(px(ROW_GAP))
                .flex()
                .items_center()
                .text_color(if is_selected { theme::FG_STRONG } else { theme::FG })
                .child(div().flex_1().overflow_hidden().child(title));
            if is_selected {
                row = row.bg(theme::FILL_SELECTED);
            }
            if let Some(chord) = item.chord {
                row = row.child(ui_id(
                    div()
                        .flex_none()
                        .text_size(px(HINT_SIZE))
                        .text_color(theme::MUTED)
                        .child(chord.to_string()),
                    format!("palette.row.chord:{}", item.id),
                ));
            }
            list = list.child(ui_id(row, format!("palette.row:{}", item.id)));
        }

        let panel = div()
            .w(px(WIDTH))
            .bg(theme::BG)
            .border(px(theme::HAIRLINE))
            .border_color(theme::LINE_STRONG)
            .rounded(px(theme::RADIUS_MAX))
            .font(font(font_files::UI_FAMILY))
            .text_size(px(ROW_SIZE))
            .child(ui_id(query, "palette.query"))
            .child(list);

        div()
            .absolute()
            .inset_0()
            .child(ui_id(
                div().absolute().inset_0().bg(theme::SCRIM.alpha(theme::SCRIM_OPACITY)),
                "palette.scrim",
            ))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .justify_center()
                    .items_start()
                    .pt(px(TOP))
                    .child(ui_id(panel, "palette")),
            )
    }
}
