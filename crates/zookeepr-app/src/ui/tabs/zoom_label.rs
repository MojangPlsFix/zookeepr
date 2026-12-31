//! The terminal zoom label at the strip's right end (user, 2026-12-17; `vm::zoom_indicator`): the level in muted text
//! at the tab title size, brighter under the pointer, with the reset tooltip. A press resets the zoom to 100 %. It is
//! a focus stop of the strip's keyboard walk and its accessible name carries the level.

use gpui::{
    AnyElement, Context, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};

use super::{Tabs, TabsEvent, below, strip_ring, tooltip};
use crate::{
    ui::{fonts::ui_font, theme},
    vm::{a11y::Name, zoom_indicator::TOOLTIP_RESET_ZOOM},
};

impl Tabs {
    /// The label showing `text` (`120%`) in a strip `height` tall, `title_size` px text.
    pub(super) fn zoom_label(
        &self,
        text: &str,
        height: f32,
        title_size: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let reset = Name::of(TOOLTIP_RESET_ZOOM);
        let value = format!("Zoom {text}");
        let el = div()
            .id("tabs.zoom")
            .aria_description(reset.label.to_string())
            .w_full()
            .h(px(height))
            .flex()
            .items_center()
            .justify_center()
            .whitespace_nowrap()
            .font(ui_font(400))
            .text_size(px(title_size))
            .text_color(theme::MUTED)
            .hover(|s| s.bg(theme::FILL_HOVER).text_color(theme::FG_STRONG))
            .child(text.to_string())
            .tooltip(|window, cx| below(tooltip(TOOLTIP_RESET_ZOOM, cx), window, cx));
        Self::button(
            el,
            "tabs.zoom",
            Name {
                label: &value,
                chord: reset.chord,
            },
            &self.zoom_focus,
            strip_ring,
            window,
            |_, _, cx| cx.emit(TabsEvent::ResetZoom),
            cx,
        )
    }
}
