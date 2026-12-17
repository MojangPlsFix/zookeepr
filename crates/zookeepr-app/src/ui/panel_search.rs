//! The panel filter field (M2.U4; D30b, R5, `layout-c3.html` c3-main, c3-filter; AC-PANEL-03 – 06, AC-PANEL-13).
//!
//! `panel.filter`: `metrics.panel.filter_height` tall with `filter_margin_top`/`_x`/`_bottom`, the `icons.filter`
//! glyph in `muted`, the query in a [`TextInput`] (placeholder `copy.panel_filter_placeholder`), and one hairline
//! under it: `line`, or `fg` while focused. No box, no fill, no ring (DD4); the caret does not blink (DD5).
//! `Escape` with a query clears it; with none it hands focus back ([`SearchEvent::Leave`]). What the query does
//! to the tree is `vm/filter.rs`.

use gpui::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::ui::{
    fonts::ui_font,
    root::UiZoom,
    tabs::tooltip,
    test_ids::{ui_focus_id, ui_id},
    text_input::{TextInput, TextInputEvent, TextInputStyle},
    theme,
};

/// `metrics.panel.filter_height`, `filter_margin_top`, `filter_margin_x`, `filter_margin_bottom`, `filter_gap`.
const HEIGHT: f32 = 28.0;
const MARGIN_TOP: f32 = 4.0;
const MARGIN_X: f32 = 12.0;
pub const MARGIN_BOTTOM: f32 = 8.0;
const GAP: f32 = 8.0;
/// `metrics.icon_box`.
const ICON_BOX: f32 = 14.0;
/// `type.roles.row` size: the query and the placeholder.
const TEXT_SIZE: f32 = 13.0;
/// `icons.filter`.
const FILTER_ICON: char = '\u{eaf1}';
/// `copy.panel_filter_placeholder`.
pub const PLACEHOLDER: &str = "Filter projects";

/// What the field tells the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchEvent {
    /// The query changed.
    Changed(String),
    /// `Escape` with an empty query: focus returns to the terminal.
    Leave,
}

pub struct PanelSearch {
    input: Entity<TextInput>,
    /// The hover tooltip, `copy.tooltip_filter` with the bound chord.
    tooltip: String,
}

impl EventEmitter<SearchEvent> for PanelSearch {}

impl PanelSearch {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new(PLACEHOLDER, TextInputStyle::field(), cx).tab_stop());
        cx.subscribe(&input, |_, input, _: &TextInputEvent, cx| {
            cx.emit(SearchEvent::Changed(input.read(cx).text().to_owned()));
            cx.notify();
        })
        .detach();
        Self {
            input,
            tooltip: PLACEHOLDER.to_owned(),
        }
    }

    /// The hover tooltip: the placeholder and, when bound, the `panel.search` chord (R15).
    pub fn set_chord(&mut self, chord: Option<String>) {
        self.tooltip = match chord {
            Some(chord) => format!("{PLACEHOLDER}  {chord}"),
            None => PLACEHOLDER.to_owned(),
        };
    }

    pub fn query<'a>(&self, cx: &'a gpui::App) -> &'a str {
        self.input.read(cx).text()
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.key != "escape" || stroke.modifiers.modified() {
            return;
        }
        cx.stop_propagation();
        if self.input.read(cx).text().is_empty() {
            cx.emit(SearchEvent::Leave);
        } else {
            self.input.update(cx, |input, cx| input.set_text("", window, cx));
        }
    }
}

impl Focusable for PanelSearch {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for PanelSearch {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = UiZoom::get(cx);
        let focused = self.input.focus_handle(cx).is_focused(window);
        let tip = self.tooltip.clone();
        let icon = ui_id(
            div()
                .w(px(ICON_BOX))
                .h(px(ICON_BOX))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .font(ui_font(400))
                .text_size(px(ICON_BOX))
                .line_height(px(ICON_BOX))
                .text_color(theme::MUTED)
                .child(FILTER_ICON.to_string()),
            "panel.filter.icon",
        );
        let field = div()
            .id("panel.filter")
            .h(px(zoom.scaled(HEIGHT)))
            .mt(px(MARGIN_TOP))
            .mx(px(MARGIN_X))
            .mb(px(MARGIN_BOTTOM))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(GAP))
            .border_b(px(theme::HAIRLINE))
            .border_color(if focused { theme::FG } else { theme::LINE })
            .font(ui_font(400))
            .text_size(px(zoom.scaled(TEXT_SIZE)))
            .on_key_down(cx.listener(Self::key_down))
            .child(icon)
            .child(ui_focus_id(
                div().flex_1().min_w_0().child(self.input.clone()),
                "panel.filter.input",
                focused,
            ));
        let field = if focused {
            field
        } else {
            field.tooltip(move |_, cx| tooltip(&tip, cx))
        };
        ui_id(field, "panel.filter")
    }
}
