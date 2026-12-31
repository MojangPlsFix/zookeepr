//! The search field and the categories of the settings page (AC-CONFIG-15, AC-CONFIG-16): a column at its left with
//! the version below them, in a narrow page a line of words above the rows that wraps.

use gpui::{
    AnyElement, ClickEvent, Context, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, point, prelude::FluentBuilder as _, px,
};

use super::{BODY_SIZE, CELL_HEIGHT, COLUMN_GAP, CONTENT_WIDTH, FILL_INSET, PADDING, SIDE_WIDTH, SettingsView};
use crate::icons::Icon;
use crate::ui::icons::icon;
use crate::ui::palette::NO_MATCHES;
use crate::ui::panel_search::{GAP, ICON_BOX};
use crate::ui::scrollbar::scrollbar;
use crate::ui::tabs::keep_focus;
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    test_ids::{ui_focus_id, ui_id},
    theme,
};
use crate::vm::settings::shown::{SEARCH_ID, category_id};

/// The accessible name of the list.
const CATEGORIES: &str = "Categories";
/// The project filter's line (`ui/panel_filter.rs`).
pub(super) const SEARCH_HEIGHT: f32 = 28.0;
const SEARCH_MARGIN: f32 = 8.0;
/// The column's parts: the search field, the categories and the version.
pub(super) const SEARCH: usize = 0;
pub(super) const FOOT: usize = 2;

impl SettingsView {
    /// Its text starts where the title's does, its fills and the field's line [`FILL_INSET`] before that. The column is as wide as
    /// its longest entry and the version need, which stands below the categories. A window too low for it scrolls it.
    pub(super) fn side(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let search = self.search_field(window, cx);
        let list = self.category_list(window, cx);
        let side = div().flex_none().flex().flex_col();
        if self.narrow {
            let inside = div()
                .w_full()
                .max_w(px(CONTENT_WIDTH + 2.0 * FILL_INSET))
                .mx_auto()
                .child(search)
                .child(list);
            return side
                .w_full()
                .px(px(PADDING - FILL_INSET))
                .pb(px(COLUMN_GAP))
                .child(inside)
                .into_any_element();
        }
        let column = side
            .id("settings.side")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.side_scroll)
            .child(div().flex_none().child(search))
            .child(div().flex_none().child(list))
            .child(self.foot(window, cx));
        div()
            .relative()
            .flex_none()
            .w(px(SIDE_WIDTH))
            .child(column)
            .child(scrollbar("settings.side.scrollbar", &self.side_scroll))
            .into_any_element()
    }

    /// The category with the focus comes into view: a low window does not have room for all of them.
    pub(super) fn show_category(&self) {
        let titles = self.page().sections.iter().map(|section| section.title);
        let at = titles.take_while(|title| *title != self.shown().category()).count();
        let top = SEARCH_HEIGHT + SEARCH_MARGIN + at as f32 * CELL_HEIGHT;
        let scroll = &self.side_scroll;
        let height = f32::from(scroll.bounds().size.height);
        let offset = -f32::from(scroll.offset().y);
        let to = offset.min(top).max(top + CELL_HEIGHT - height).max(0.0);
        scroll.set_offset(point(px(0.0), px(-to)));
    }

    fn search_field(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let focused = self.search.focus_handle(cx).is_focused(window);
        let field = div()
            .relative()
            .flex_none()
            .h(px(SEARCH_HEIGHT))
            .mb(px(SEARCH_MARGIN))
            .px(px(COLUMN_GAP))
            .flex()
            .items_center()
            .gap(px(GAP))
            .child(icon(Icon::Search, ICON_BOX, theme::MUTED))
            .child(div().flex_1().min_w_0().child(self.search.clone()))
            .hairlines(
                theme::Sides::BOTTOM,
                if focused { theme::FG } else { theme::LINE },
                window,
            );
        ui_focus_id(field, SEARCH_ID, focused).into_any_element()
    }

    fn category_list(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let titles = self.page().sections.iter().map(|section| section.title);
        let categories: Vec<AnyElement> = titles.map(|title| self.category(title, window, cx)).collect();
        let list = div()
            .id("settings.categories")
            .role(Role::ListBox)
            .aria_label(CATEGORIES)
            .flex()
            .map(|d| if self.narrow { d.flex_wrap() } else { d.flex_col() })
            .children(categories);
        ui_id(list, "settings.categories").into_any_element()
    }

    fn category(&self, title: &'static str, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let id = category_id(title);
        let chosen = self.shown().is_chosen(title);
        // The one stop of the list, during a search too.
        let stop = self.shown().category() == title;
        let focused = stop && self.categories.is_focused(window);
        let category = div()
            .id(SharedString::from(id.clone()))
            .role(Role::ListBoxOption)
            .aria_label(title)
            .aria_selected(chosen)
            .when(stop, |d| d.track_focus(&self.categories))
            .relative()
            .flex_none()
            .h(px(CELL_HEIGHT))
            .px(px(COLUMN_GAP))
            .flex()
            .items_center()
            .rounded(px(theme::RADIUS_MAX))
            .map(|d| {
                if chosen {
                    d.bg(theme::FILL_SELECTED).text_color(theme::FG_STRONG)
                } else {
                    d.text_color(theme::MUTED).hover(|s| s.bg(theme::FILL_HOVER))
                }
            })
            .max_w_full()
            .child(div().min_w_0().truncate().child(title))
            .when(focused && window.last_input_was_keyboard(), |d| {
                d.child(theme::focus_ring(window))
            })
            // Enter and Space act on key down; GPUI's key-up click for them is ignored.
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !event.is_keyboard() {
                    this.choose(title, window, cx);
                }
            }));
        // A field being typed in is left by the click alone: left by the press before it, it would say why its value is
        // not saved only until the click.
        ui_focus_id(keep_focus(category), id, focused).into_any_element()
    }

    /// The one line of a search without a row.
    pub(super) fn nothing_found() -> AnyElement {
        let line = div()
            .h(px(SEARCH_HEIGHT))
            .flex()
            .items_center()
            .text_size(px(BODY_SIZE))
            .text_color(theme::MUTED)
            .child(NO_MATCHES);
        ui_id(line, "settings.no_matches").into_any_element()
    }
}
