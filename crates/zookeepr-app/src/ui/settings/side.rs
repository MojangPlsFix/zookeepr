//! The search field and the categories of the settings page (AC-CONFIG-15, AC-CONFIG-16): a column at its left with
//! the version at its foot, in a narrow page a line of words above the rows that wraps.

use gpui::{
    AnyElement, ClickEvent, Context, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use super::{BODY_SIZE, CELL_HEIGHT, COLUMN_GAP, PADDING, SIDE_WIDTH, SettingsView};
use crate::ui::palette::NO_MATCHES;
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
const SEARCH_MARGIN: f32 = 4.0;
/// How far the version reaches into the gap before the rows: `DEV` still fits.
const INTO_GAP: f32 = 12.0;
/// The version among the column's parts.
pub(super) const FOOT: usize = 3;

impl SettingsView {
    /// Its text starts where the title's does, its fills and the field's line a gap before that. The version may go on into
    /// the gap before the rows. A window too low for the column scrolls it.
    pub(super) fn side(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let search = self.search_field(window, cx);
        let list = self.category_list(window, cx);
        let side = div().flex_none().flex().flex_col();
        if self.narrow {
            return side
                .w_full()
                .px(px(PADDING - COLUMN_GAP))
                .pb(px(COLUMN_GAP))
                .child(search)
                .child(list)
                .into_any_element();
        }
        let part = || div().flex_none().w(px(SIDE_WIDTH - PADDING + COLUMN_GAP));
        side.id("settings.side")
            .w(px(SIDE_WIDTH - PADDING + COLUMN_GAP + INTO_GAP))
            .ml(px(PADDING - COLUMN_GAP))
            .mr(px(-INTO_GAP))
            .overflow_y_scroll()
            .track_scroll(&self.side_scroll)
            .child(part().child(search))
            .child(part().child(list))
            .child(div().flex_1().min_h(px(COLUMN_GAP)))
            .child(self.foot(window, cx))
            .into_any_element()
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
                    d.text_color(theme::MUTED)
                        .hover(|s| s.bg(theme::FILL_HOVER).text_color(theme::FG_STRONG))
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
