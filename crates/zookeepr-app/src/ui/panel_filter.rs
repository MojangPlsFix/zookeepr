//! The project filter's line (M2.U4; D30b as amended 2026-12-22, R5, `layout-c3.html` c3-filter; AC-PANEL-04 – 06,
//! AC-PANEL-13, AC-PANEL-46), directly under the Projects header while it has keyboard focus or a text.
//!
//! `panel.filter`: `metrics.panel.filter_height` tall with `filter_margin_x`/`_bottom`, the query in a [`TextInput`]
//! (placeholder `copy.panel_filter_placeholder`) and one hairline under it: `line`, or `fg` while focused. No box, no fill, no ring (DD4); the caret does not blink (DD5). `Escape` with a query
//! clears it; with none it hands focus back ([`FilterEvent::Leave`]), and the line goes with the focus. What the query
//! does to the tree is `vm/filter.rs`.

use gpui::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, Styled as _, Window, div, px,
};

use crate::icons::Icon;
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    fonts::ui_font,
    icons::icon,
    panel_search::{GAP, ICON_BOX},
    root::UiZoom,
    test_ids::{ui_focus_id, ui_id},
    text_input::{TextInput, TextInputEvent, TextInputStyle},
    theme,
};
use crate::vm::metrics::ZoomStep;

/// `metrics.panel.filter_height`, `filter_margin_x`, `filter_margin_bottom`.
const HEIGHT: f32 = 28.0;
const MARGIN_X: f32 = 12.0;
const MARGIN_BOTTOM: f32 = 4.0;
/// `type.roles.row` size: the query and the placeholder.
const TEXT_SIZE: f32 = 13.0;
/// `copy.panel_filter_placeholder`.
pub const PLACEHOLDER: &str = "Filter projects";

/// The line's height with its margin at UI zoom `zoom` (its height follows the zoom, its margin does not).
pub fn block(zoom: ZoomStep) -> f32 {
    zoom.scaled(HEIGHT) + MARGIN_BOTTOM
}

/// What the field tells the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilterEvent {
    /// The query changed.
    Changed(String),
    /// `Escape` with an empty query: focus returns to the terminal and the line goes.
    Leave,
}

pub struct PanelFilter {
    input: Entity<TextInput>,
}

impl EventEmitter<FilterEvent> for PanelFilter {}

impl PanelFilter {
    /// Its field.
    #[cfg(feature = "ui-test")]
    pub fn input(&self) -> &Entity<TextInput> {
        &self.input
    }

    pub fn new(cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new(PLACEHOLDER, TextInputStyle::field(), cx).tab_stop());
        cx.subscribe(&input, |_, input, _: &TextInputEvent, cx| {
            cx.emit(FilterEvent::Changed(input.read(cx).text().to_owned()));
            cx.notify();
        })
        .detach();
        Self { input }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.key != "escape" || stroke.modifiers.modified() {
            return;
        }
        cx.stop_propagation();
        if self.input.read(cx).text().is_empty() {
            cx.emit(FilterEvent::Leave);
        } else {
            self.input.update(cx, |input, cx| input.set_text("", window, cx));
        }
    }
}

impl Focusable for PanelFilter {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for PanelFilter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = UiZoom::get(cx);
        let focused = self.input.focus_handle(cx).is_focused(window);
        let field = div()
            .relative()
            .h(px(zoom.scaled(HEIGHT)))
            .mx(px(MARGIN_X))
            .mb(px(MARGIN_BOTTOM))
            .flex_none()
            .flex()
            .items_center()
            .font(ui_font(400))
            .text_size(px(zoom.scaled(TEXT_SIZE)))
            .on_key_down(cx.listener(Self::key_down))
            .gap(px(GAP))
            .child(icon(Icon::Search, ICON_BOX, theme::MUTED))
            .child(ui_focus_id(
                div().flex_1().min_w_0().child(self.input.clone()),
                "panel.filter.input",
                focused,
            ))
            .hairlines(
                theme::Sides::BOTTOM,
                if focused { theme::FG } else { theme::LINE },
                window,
            );
        ui_id(field, "panel.filter")
    }
}
