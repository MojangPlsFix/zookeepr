//! The `Projects` header (R9, AC-PANEL-14, AC-PANEL-16): the title, once there are projects their count, and at its end
//! the filter glyph and the `+` (Add project). Split from `projects.rs` (file size).

use super::*;

impl ProjectsView {
    /// The header. Its glyphs are drawn only while it is hovered or they have keyboard focus, the filter's also while a
    /// filter is on; they stay laid out, so they stay focusable. Without projects there is nothing to filter.
    pub(super) fn header(&self, zoom: ZoomStep, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self
            .tree
            .count()
            .map(|n| ui_id(div().child(n.to_string()), "panel.tree.header.count"));
        let filter = self.tree.count().is_some().then(|| {
            let chord = self.keymap.chord_for(PANEL_SEARCH);
            let tip = a11y::tooltip(panel_filter::PLACEHOLDER, chord);
            let filtering = !self.tree.query().is_empty();
            let button = self
                .glyph(
                    "panel.tree.header.filter",
                    (panel_filter::PLACEHOLDER, Icon::Filter),
                    &self.header_filter,
                    filtering,
                    Self::filter_pressed,
                    window,
                    cx,
                )
                .when_some(chord, |d, chord| d.aria_keyshortcuts(chord.to_string()))
                .tooltip(move |_, cx| tooltip(&tip, cx));
            // A press leaves the focus where it is, so a second one finds the open line still focused and closes it.
            ui_focus_id(
                keep_focus(button),
                "panel.tree.header.filter",
                self.header_filter.is_focused(window),
            )
        });
        let add = self.glyph(
            "panel.tree.header.add",
            (HEADER_ADD_NAME, Icon::Add),
            &self.header_add,
            false,
            |_, _, cx| cx.emit(ProjectsEvent::AddRequested),
            window,
            cx,
        );
        let add = ui_focus_id(add, "panel.tree.header.add", self.header_add.is_focused(window));
        ui_id(
            div()
                .id("panel.tree.header")
                .h(px(zoom.scaled(HEADER_HEIGHT)))
                .px(px(SIDE_PADDING))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(HEADER_GAP))
                .font(ui_font(HEADER_WEIGHT))
                .text_size(px(zoom.scaled(HEADER_SIZE)))
                .text_color(theme::MUTED)
                .child(HEADER_TITLE)
                .children(count)
                .child(div().flex_1())
                .children(filter)
                .child(add)
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    if this.header_hovered != *hovered {
                        this.header_hovered = *hovered;
                        cx.notify();
                    }
                })),
            "panel.tree.header",
        )
    }

    /// One `muted` glyph of the header in a `lead` square; a click or Enter runs `press`.
    #[allow(
        clippy::too_many_arguments,
        reason = "one private helper for the header's two glyphs"
    )]
    fn glyph(
        &self,
        id: &'static str,
        (name, icon): (&'static str, Icon),
        focus: &FocusHandle,
        on: bool,
        press: fn(&mut Self, &mut Window, &mut Context<Self>),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let focused = focus.is_focused(window) && window.last_input_was_keyboard();
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(name)
            .track_focus(focus)
            .relative()
            .w(px(LEAD))
            .h(px(LEAD))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .opacity(if on || focused || self.header_hovered { 1.0 } else { 0.0 })
            .child(icons::icon(icon, ICON_SMALL, theme::MUTED))
            .when(focused, |d| d.child(outline(theme::MUTED, window)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| press(this, window, cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let stroke = &event.keystroke;
                if stroke.key == "enter" && !stroke.modifiers.modified() {
                    cx.stop_propagation();
                    press(this, window, cx);
                }
            }))
    }

    /// The filter glyph: opens the line with focus, or closes it when it is open without a text.
    fn filter_pressed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_shown(window, cx) && self.tree.query().is_empty() {
            cx.emit(ProjectsEvent::Leave);
        } else {
            self.focus_filter(window, cx);
        }
    }
}
