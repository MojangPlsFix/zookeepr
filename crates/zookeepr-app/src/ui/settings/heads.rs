//! The headings of the settings page: its title with the button that closes it, a category's, a group's, and the line about a
//! `config.toml` that cannot be read.

use super::*;

impl SettingsView {
    pub(super) fn section_head(&self, section: &Section, first: bool) -> AnyElement {
        let title = section.title;
        let head = div()
            .id(title)
            .role(Role::Heading)
            .aria_label(title)
            // The first one is on a line with the search field beside it.
            .h(px(if first && !self.narrow {
                side::SEARCH_HEIGHT
            } else {
                HEADER_HEIGHT
            }))
            .flex()
            .items_center()
            .font(ui_font(500))
            .text_color(theme::FG_STRONG)
            .child(title);
        div()
            .w_full()
            .when(!first, |d| d.pt(px(SPACE)))
            .child(ui_id(head, format!("settings.section:{title}")))
            .children(section.about.map(|about| {
                div()
                    .text_size(px(SMALL_SIZE))
                    .line_height(px(SMALL_LINE_HEIGHT))
                    .text_color(theme::MUTED)
                    .child(about)
            }))
            .into_any_element()
    }

    /// The quiet heading above the first row of a group.
    pub(super) fn group_head(title: &'static str) -> AnyElement {
        let head = div()
            .id(SharedString::from(format!("settings.group:{title}")))
            .role(Role::Heading)
            .aria_label(title)
            .h(px(HEADER_HEIGHT))
            .mt(px(SPACE))
            .flex()
            .items_center()
            .font(ui_font(500))
            .text_size(px(SMALL_SIZE))
            .text_color(theme::MUTED)
            .child(title);
        ui_id(head, format!("settings.group:{title}")).into_any_element()
    }

    pub(super) fn head(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let cell = &self.page().close;
        let close = button::close(CLOSE_ID).aria_label(cell.name.clone());
        let close = self.control(close, cell, true, window, cx);
        let title = div()
            .id("settings.title")
            .role(Role::Heading)
            .aria_label(TITLE)
            .font(ui_font(TITLE_WEIGHT))
            .text_size(px(TITLE_SIZE))
            .line_height(px(LINE_HEIGHT))
            .text_color(theme::FG_STRONG)
            .child(TITLE);
        let place = div().flex_none().w_full();
        let place = if self.narrow {
            place.px(px(PADDING)).pt(px(PADDING)).pb(px(COLUMN_GAP))
        } else {
            place
                .flex()
                .child(div().flex_none().w(px(self.grid.left + FILL_INSET)))
                .pt(px(PADDING))
                .pb(px(SPACE))
        };
        let inside = div()
            .w_full()
            // The categories' texts stand below the title, the values end below the button.
            .map(|d| {
                if self.narrow {
                    d.max_w(px(CONTENT_WIDTH)).mx_auto()
                } else {
                    d.max_w(px(SIDE_WIDTH - FILL_INSET + GRID_GAP + self.grid.content))
                }
            })
            .flex()
            .flex_col()
            .gap(px(COLUMN_GAP))
            .child(
                div()
                    .h(px(HEADER_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(ui_id(title, "settings.title"))
                    // The cross itself ends where the values do.
                    .child(
                        div()
                            .relative()
                            .left(px((button::GLYPH_SIZE - CLOSE_ICON) / 2.0))
                            .child(close),
                    ),
            )
            .children(self.broken().filter(|_| !self.narrow));
        place.child(inside).into_any_element()
    }

    /// The mistake that makes the file unusable: below the title, in a narrow page the first line of the rows, whose
    /// room it would take.
    pub(super) fn broken(&self) -> Option<AnyElement> {
        let why = self.page().broken.as_ref()?;
        let line = div()
            .line_height(px(LINE_HEIGHT))
            .text_color(theme::ERROR.color)
            .child(format!("{why} Nothing can be changed here meanwhile."));
        Some(ui_id(line, "settings.broken").into_any_element())
    }
}
