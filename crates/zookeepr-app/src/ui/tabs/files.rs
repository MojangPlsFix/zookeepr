//! "Files and changes" in the strip: the button that opens the sidebar, with the lines that changed. What is read there has a
//! tab like the others (`vm::tabs::page`).

use gpui::{
    AnyElement, Context, FocusHandle, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use super::{Tabs, below, glyph, strip_ring, text_width, tooltip};
use crate::icons::Icon;
use crate::ui::files::counts;
use crate::ui::theme;
use crate::vm::a11y::Name;
use crate::vm::metrics::ZoomStep;
use crate::vm::tabs::{Files, HARNESS_ICON, StripButton, StripPage, TAB_GAP, TAB_PADDING_X, TOOLTIP_FILES, TabsEvent};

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
            button,
            sidebar: self.sidebar,
        }
    }
}

impl Tabs {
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
            .tooltip(|window, cx| below(tooltip(TOOLTIP_FILES, cx), window, cx));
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
