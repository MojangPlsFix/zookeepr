//! The worktree's name before the tabs, while the panel is collapsed.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::{Tabs, below, glyph, tooltip};
use crate::icons::Icon;
use crate::ui::fonts::ui_font;
use crate::ui::test_ids::ui_id;
use crate::ui::theme::{self, Hairlines as _};
use crate::vm::a11y::Name;
use crate::vm::metrics::ZoomStep;
use crate::vm::tabs::{
    COLLAPSED_LABEL_GAP, COLLAPSED_LABEL_PADDING_LEFT, COLLAPSED_LABEL_PADDING_RIGHT, COLLAPSED_TOGGLE_WIDTH, HAIRLINE,
    HARNESS_ICON, HEIGHT, TITLE_SIZE, TOOLTIP_SHOW_PANEL, TabsEvent,
};

impl Tabs {
    /// `tabs.worktree`: the show-panel tool (`tabs.show_panel`) and the worktree name, while the panel is collapsed
    /// (AC-TABS-17); it ends above the strip's bottom hairline, as the disconnected root draws it. Without room for
    /// the panel there is no tool (AC-TABS-27), and in a narrow strip the name is cut at its span.
    pub(super) fn label(&self, text: &str, zoom: ZoomStep, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let toggle = glyph(Icon::PanelToggle, HARNESS_ICON, theme::MUTED);
        let show_panel = self.model.panel_toggle().then(|| {
            Self::button(
                div()
                    .id("tabs.show_panel")
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(COLLAPSED_TOGGLE_WIDTH))
                    .h_full()
                    .hover(|s| s.bg(theme::FILL_HOVER))
                    .child(toggle)
                    .tooltip(|window, cx| below(tooltip(TOOLTIP_SHOW_PANEL, cx), window, cx)),
                "tabs.show_panel",
                Name::of(TOOLTIP_SHOW_PANEL),
                &self.show_panel_focus,
                // The label already ends above the hairline.
                theme::focus_ring,
                window,
                |_, _, cx| cx.emit(TabsEvent::ShowPanel),
                cx,
            )
        });
        ui_id(
            div()
                .relative()
                .w_full()
                .h(px(zoom.scaled(HEIGHT) - HAIRLINE))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(COLLAPSED_LABEL_GAP))
                .pl(px(COLLAPSED_LABEL_PADDING_LEFT))
                .pr(px(COLLAPSED_LABEL_PADDING_RIGHT))
                .overflow_hidden()
                .children(show_panel)
                .children((!text.is_empty()).then(|| {
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .font(ui_font(400))
                        .text_size(px(zoom.scaled(TITLE_SIZE)))
                        .text_color(theme::MUTED)
                        .child(text.to_string())
                }))
                .hairlines(theme::Sides::RIGHT, theme::LINE, window),
            "tabs.worktree",
        )
        .into_any_element()
    }
}
