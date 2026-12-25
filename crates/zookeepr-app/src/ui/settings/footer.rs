//! The last line of the settings page (AC-CONFIG-19), below the rows of every category: which zookeepr this is, which a
//! click copies, and the way to its release notes.

use std::time::Duration;

use gpui::{
    AnyElement, ClipboardItem, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use super::{COLUMN_GAP, ROW_PADDING, SECTION_GAP, SMALL_LINE_HEIGHT, SMALL_SIZE, SettingsView};
use crate::ui::{fonts::tabular_font, test_ids::ui_id, theme};
use crate::vm::about::COPIED;
use crate::vm::settings::Cell;

/// How long `Copied` shows.
const COPIED_MS: u64 = 2000;

impl SettingsView {
    pub(super) fn footer(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let [about, news] = &self.page().footer;
        let line = div()
            .w_full()
            .pt(px(SECTION_GAP))
            .pb(px(SECTION_GAP))
            .flex()
            .flex_wrap()
            // The fills stand out from the text, which starts where the rows do.
            .ml(px(-COLUMN_GAP))
            .text_size(px(SMALL_SIZE))
            .line_height(px(SMALL_LINE_HEIGHT))
            .text_color(theme::MUTED)
            .font(tabular_font(400))
            .child(self.footer_cell(about, Role::Button, window, cx))
            .child(self.footer_cell(news, Role::Link, window, cx))
            .children(self.copied.as_ref().map(|_| {
                let copied = div().px(px(COLUMN_GAP)).py(px(ROW_PADDING)).text_color(theme::FG);
                ui_id(copied.child(COPIED), "settings.copied")
            }));
        ui_id(line, "settings.footer").into_any_element()
    }

    /// Text that wraps, unlike a row's control.
    fn footer_cell(&self, cell: &Cell, role: Role, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let drawn = div()
            .id(SharedString::from(cell.id.clone()))
            .role(role)
            .aria_label(cell.name.clone())
            .relative()
            .max_w_full()
            .px(px(COLUMN_GAP))
            .py(px(ROW_PADDING))
            .rounded(px(theme::RADIUS_MAX))
            .hover(|s| s.bg(theme::FILL_HOVER).text_color(theme::FG_STRONG))
            .when(role == Role::Link, |d| d.underline())
            .child(cell.label.clone());
        self.control(drawn, cell, true, window, cx)
    }

    /// Puts `text` on the clipboard and says so for a moment.
    pub(super) fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(COPIED_MS)).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        }));
    }
}
