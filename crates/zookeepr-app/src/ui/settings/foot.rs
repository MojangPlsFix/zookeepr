//! Which zookeepr this is (AC-CONFIG-19), in small quiet text that a click copies in full: two lines below the
//! categories, the second going on in a third when the system's name is long, a hairline between them, inside their column and moving with it; in a narrow page one centred line that ends
//! the rows.

use std::time::Duration;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use super::{COLUMN_GAP, FILL_INSET, ROW_PADDING, SMALL_LINE_HEIGHT, SPACE, SettingsView};
use crate::ui::theme::Hairlines as _;
use crate::ui::{clipboard, fonts::tabular_font, tabs, theme};
use crate::vm::about::{COPIED, COPY};

/// How long `Copied` shows.
const COPIED_MS: u64 = 2000;
const SIZE: f32 = 11.0;

impl SettingsView {
    /// The version below the categories, whose words it starts with, or below the rows of a narrow page.
    /// Its size stays when `Copied` takes the place of its first line.
    pub(super) fn foot(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let foot = &self.page().foot;
        let [first, second] = &foot.lines;
        let (first, second) = if self.narrow {
            (&foot.cell.label, None)
        } else {
            (first, Some(second.clone()))
        };
        let first = if self.copied.is_some() { COPIED } else { first };
        let line = || div().w_full();
        let text = div()
            .id("settings.about")
            .role(Role::Button)
            .aria_label(foot.cell.name.clone())
            .relative()
            .w_full()
            .py(px(ROW_PADDING))
            .rounded(px(theme::RADIUS_MAX))
            .text_size(px(SIZE))
            .line_height(px(SMALL_LINE_HEIGHT))
            .text_color(theme::MUTED)
            .font(tabular_font(400))
            .hover(|s| s.bg(theme::FILL_HOVER))
            .tooltip(|_, cx| tabs::tooltip(COPY, cx))
            .map(|d| {
                if self.narrow {
                    d.text_center()
                } else {
                    d.px(px(FILL_INSET))
                }
            })
            .child(line().truncate().child(first.to_owned()))
            // The name of a system can be long (`Debian GNU/Linux 12`).
            .children(second.map(|system| line().child(system)));
        let text = self.control(text, &foot.cell, true, window, cx);
        let place = div().flex_none().w_full();
        if self.narrow {
            place.pt(px(SPACE - ROW_PADDING))
        } else {
            place
                .mt(px(SPACE))
                .pt(px(COLUMN_GAP))
                .hairlines(theme::Sides::TOP, theme::LINE, window)
        }
        .child(text)
        .into_any_element()
    }

    /// Puts `text` on the clipboard and says so for a moment.
    pub(super) fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        if !clipboard::copy(text, cx) {
            return;
        }
        self.copied = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(COPIED_MS)).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        }));
    }
}
