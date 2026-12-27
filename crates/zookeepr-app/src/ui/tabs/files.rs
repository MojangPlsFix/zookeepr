//! "Files and changes" in the strip: the tab of a file or the changes after the terminals' tabs, and the button that opens
//! the sidebar, with the lines that changed.

use gpui::{
    AnyElement, ClickEvent, Context, FocusHandle, InteractiveElement as _, IntoElement as _, KeyDownEvent, MouseButton,
    ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
    px,
};

use super::{CLOSE_GROUP, Tabs, glyph, keep_focus, strip_ring, text_width, tooltip};
use crate::icons::Icon;
use crate::ui::files::counts;
use crate::ui::fonts::ui_font;
use crate::ui::icons::icon_hovered;
use crate::ui::test_ids::{ui_focus_id, ui_id};
use crate::ui::theme::{self, Hairlines as _};
use crate::vm::a11y::{Name, activates};
use crate::vm::metrics::ZoomStep;
use crate::vm::tabs::{
    Files, HAIRLINE, HARNESS_ICON, HEIGHT, ICON_SMALL, StripButton, StripPage, TAB_GAP, TAB_MAX_WIDTH, TAB_MIN_WIDTH,
    TAB_PADDING_X, TITLE_SIZE, TOOLTIP_CLOSE_TAB, TOOLTIP_FILES, TabsEvent,
};

/// The size of the numbers beside the button's icon (`type.roles.git_counters`), and the space between the two.
const COUNT_SIZE: f32 = 12.0;
const COUNT_GAP: f32 = 4.0;

/// What of the files the strip shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FilesStrip {
    pub page: Option<StripPage>,
    pub button: Option<StripButton>,
    /// The width of the open sidebar, over which the strip goes on.
    pub sidebar: f32,
}

impl FilesStrip {
    /// The widths of what is shown, measured.
    pub(super) fn widths(&self, zoom: ZoomStep, window: &Window) -> Files {
        let page = self.page.as_ref().map(|page| {
            let title = text_width(window, &page.title, zoom.scaled(TITLE_SIZE));
            let fixed = 2.0 * TAB_PADDING_X + HARNESS_ICON + 2.0 * TAB_GAP + ICON_SMALL + HAIRLINE;
            (title.ceil() + fixed + 1.0).clamp(TAB_MIN_WIDTH, TAB_MAX_WIDTH)
        });
        let button = self.button.as_ref().map(|button| {
            let icon = 2.0 * TAB_PADDING_X + HARNESS_ICON;
            let number = |n: u32| {
                if n > 0 {
                    text_width(window, &format!("+{n}"), zoom.scaled(COUNT_SIZE))
                } else {
                    0.0
                }
            };
            let (added, removed) = (number(button.lines.added), number(button.lines.removed));
            let both = if added > 0.0 && removed > 0.0 { COUNT_GAP } else { 0.0 };
            // Figures all as wide as the widest take a little more than the ones measured here.
            let numbers = ((added + removed) * 1.08 + both).ceil();
            (if numbers > 0.0 { icon + TAB_GAP + numbers } else { icon }, icon)
        });
        Files {
            page,
            button,
            sidebar: self.sidebar,
        }
    }
}

impl Tabs {
    /// The tab of the files; it stays where it is, and nothing is typed into it.
    pub(super) fn page_tab(
        &self,
        page: &StripPage,
        focus: &FocusHandle,
        zoom: ZoomStep,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = if page.shown { theme::FG_STRONG } else { theme::MUTED };
        let focused = focus.is_focused(window);
        let close = div()
            .id("tabs.page.close")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(ICON_SMALL))
            .group(CLOSE_GROUP)
            .child(icon_hovered(
                Icon::Close,
                ICON_SMALL,
                theme::MUTED,
                CLOSE_GROUP,
                theme::FG_STRONG,
            ))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                cx.emit(TabsEvent::ClosePage);
            }))
            .tooltip(|_, cx| tooltip(TOOLTIP_CLOSE_TAB, cx));
        let tab = div()
            .id("tabs.page")
            .role(Role::Tab)
            .aria_label(page.title.clone())
            .aria_selected(page.shown)
            .track_focus(focus)
            .relative()
            .w_full()
            .h(px(zoom.scaled(HEIGHT)))
            .flex()
            .items_center()
            .gap(px(TAB_GAP))
            .px(px(TAB_PADDING_X))
            .when(page.shown, |d| d.bg(theme::BG))
            .child(glyph(page.icon, HARNESS_ICON, ink))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font(ui_font(400))
                    .text_size(px(zoom.scaled(TITLE_SIZE)))
                    .text_color(ink)
                    .child(page.title.clone()),
            )
            .child(ui_id(close, "tabs.page.close"))
            .hairlines(theme::Sides::RIGHT, theme::LINE, window)
            .when(focused && window.last_input_was_keyboard(), |d| {
                d.child(strip_ring(window))
            })
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if activates(&event.keystroke.key, !event.keystroke.modifiers.modified()) {
                    cx.stop_propagation();
                    cx.emit(TabsEvent::Page);
                }
            }))
            .on_click(cx.listener(|_, event: &ClickEvent, _, cx| {
                if event.standard_click() && !event.is_keyboard() {
                    cx.emit(TabsEvent::Page);
                }
            }))
            .on_aux_click(cx.listener(|_, event: &ClickEvent, _, cx| {
                if event.is_middle_click() {
                    cx.emit(TabsEvent::ClosePage);
                }
            }));
        ui_focus_id(keep_focus(tab), "tabs.page", focused).into_any_element()
    }

    /// The button that opens and closes the sidebar, with `numbers` where they have room.
    pub(super) fn files_button(
        &self,
        button: &StripButton,
        numbers: bool,
        focus: &FocusHandle,
        zoom: ZoomStep,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = if button.open { theme::FG_STRONG } else { theme::MUTED };
        let named = Name::of(TOOLTIP_FILES);
        let lines = button.lines;
        let label = if lines == Default::default() {
            named.label.to_owned()
        } else {
            format!(
                "{}, {} lines added, {} removed",
                named.label, lines.added, lines.removed
            )
        };
        let el = div()
            .id("tabs.files")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(TAB_GAP))
            .when(button.open, |d| d.bg(theme::FILL_SELECTED))
            .when(!button.open, |d| d.hover(|s| s.bg(theme::FILL_HOVER)))
            .child(glyph(Icon::FilesToggle, HARNESS_ICON, ink))
            .children(if numbers { counts(lines, zoom) } else { None })
            .aria_selected(button.open)
            .tooltip(|_, cx| tooltip(TOOLTIP_FILES, cx));
        let name = Name {
            label: &label,
            chord: named.chord,
        };
        Self::button(
            el,
            "tabs.files",
            name,
            focus,
            strip_ring,
            window,
            |_, _, cx| cx.emit(TabsEvent::Files),
            cx,
        )
    }
}
