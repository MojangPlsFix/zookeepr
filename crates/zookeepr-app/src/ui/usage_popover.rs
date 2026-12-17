//! The usage detail popover (M4.U6, D51, R12; `layout-c3.html` `.pop`): opened from a rail usage button, it lists
//! every selected-environment provider with its account, each window's value and reset text, the last update
//! and the ↻ reload. Its bottom edge aligns with its trigger's, right of the rail (AC-USAGE-01).
//!
//! Paints only: the rows are `vm::usage::Popover`, the anchor comes from the root. Keyboard: ↻ is the focus stop
//! (focused on open); Enter or Space on it reloads; Escape, like a click outside, dismisses it and the root
//! returns focus to the trigger (AC-USAGE-09). The view emits [`PopoverEvent`]s.

use gpui::{
    AppContext as _, ClickEvent, Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use zookeepr_proto::usage::Tone as Level;

use crate::ui::{
    fonts::{tabular_font, ui_font},
    rail::RailTooltip,
    test_ids::{ui_focus_id, ui_id},
    theme::{self, Color, RowState},
};
use crate::vm::rail::{Tooltip, WIDTH as RAIL_WIDTH};
use crate::vm::usage::{Block, Body, Line, Popover, provider_glyph, provider_id, provider_name};

// `ui-spec [metrics.popover]` and `[metrics.rail] popover_gap` (logical px).
pub const USAGE_WIDTH: f32 = 320.0;
pub const PADDING: f32 = 12.0;
pub const SECTION_GAP: f32 = 12.0;
pub const HEADER_HEIGHT: f32 = 24.0;
pub const ROW_HEIGHT: f32 = 24.0;
pub const LINE_INDENT: f32 = 22.0;
pub const VALUE_COLUMN: f32 = 40.0;
pub const RESET_COLUMN: f32 = 112.0;
pub const RAIL_GAP: f32 = 4.0;
/// Left edge: the rail, its hairline, the gap (c3:114 `left: 49px`).
pub const LEFT: f32 = RAIL_WIDTH + theme::HAIRLINE + RAIL_GAP;
/// layout-c3 `.pop .hd { margin: -4px -4px 0 0 }`: the header row reaches 4 px into the top and right padding.
const HEADER_PULL: f32 = 4.0;
/// Title-row and header gaps (`gap: 8px`).
const ROW_GAP: f32 = 8.0;
/// `type.roles`: `popover_title` 13/500, `usage_value` 13, `usage_reset`, `time` and `secondary` 12.
const TITLE_SIZE: f32 = 13.0;
const VALUE_SIZE: f32 = 13.0;
const SMALL_SIZE: f32 = 12.0;
const PROVIDER_ICON: f32 = 14.0;
/// The ↻ tool (`.tool`, 24 px square) and its glyph.
const TOOL: f32 = 24.0;
const TOOL_ICON: f32 = 16.0;
/// `ui-spec [icons] refresh`.
const REFRESH_GLYPH: char = '\u{eb37}';
/// `copy.usage_title`, `copy.tooltip_refresh`.
pub const TITLE: &str = "Usage";
pub const TOOLTIP_REFRESH: &str = "Refresh";

/// What the popover asks the root to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopoverEvent {
    /// ↻: `usage.refresh`.
    Refresh,
    /// Escape or a click outside.
    Dismiss,
}

pub struct UsagePopover {
    model: Popover,
    /// Distance from the window bottom to the popover's bottom edge (its trigger's bottom).
    bottom: f32,
    refresh: FocusHandle,
}

impl EventEmitter<PopoverEvent> for UsagePopover {}

impl UsagePopover {
    pub fn new(model: Popover, bottom: f32, cx: &mut Context<Self>) -> UsagePopover {
        UsagePopover {
            model,
            bottom,
            refresh: cx.focus_handle().tab_stop(true),
        }
    }

    pub fn model(&self) -> &Popover {
        &self.model
    }

    /// New rows or a new anchor (readings changed, the clock moved, the rail grew).
    pub fn update(&mut self, model: Popover, bottom: f32, cx: &mut Context<Self>) {
        if self.model != model || self.bottom != bottom {
            self.model = model;
            self.bottom = bottom;
            cx.notify();
        }
    }

    /// Keyboard focus to ↻ (on open).
    pub fn focus_refresh(&self, window: &mut Window, cx: &mut gpui::App) {
        self.refresh.focus(window, cx);
    }

    /// Whether ↻ has keyboard focus.
    pub fn refresh_focused(&self, window: &Window) -> bool {
        self.refresh.is_focused(window)
    }

    fn header(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let state = RowState {
            selected: false,
            hovered: false,
            cursor: self.refresh.is_focused(window) && window.last_input_was_keyboard(),
        };
        let tool = div()
            .id("usage.popover.refresh")
            .role(Role::Button)
            .aria_label(TOOLTIP_REFRESH)
            .track_focus(&self.refresh)
            .relative()
            .flex_none()
            .w(px(TOOL))
            .h(px(TOOL))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(theme::RADIUS_MAX))
            .hover(|s| s.bg(theme::FILL_HOVER))
            .text_color(theme::MUTED)
            .child(
                // Symbols Nerd Font cannot be a primary font (D28): the glyph comes from Geist's fallback.
                div()
                    .font(ui_font(400))
                    .text_size(px(TOOL_ICON))
                    .line_height(px(TOOL_ICON))
                    .child(REFRESH_GLYPH.to_string()),
            )
            .when_some(state.outline(), |d, outline| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .rounded(px(theme::RADIUS_MAX))
                        .border_1()
                        .border_color(outline),
                )
            })
            .on_click(cx.listener(|_, event: &ClickEvent, _, cx| {
                // Enter and Space act on key down; GPUI's key-up click for them is ignored.
                if !event.is_keyboard() {
                    cx.emit(PopoverEvent::Refresh);
                }
            }))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                let key = event.keystroke.key.as_str();
                if !event.keystroke.modifiers.modified() && (key == "enter" || key == "space") {
                    cx.stop_propagation();
                    cx.emit(PopoverEvent::Refresh);
                }
            }))
            .tooltip(|_, cx| {
                let tip = Tooltip {
                    title: TOOLTIP_REFRESH.to_owned(),
                    note: None,
                };
                cx.new(|_| RailTooltip(tip)).into()
            });
        div()
            .flex_none()
            .h(px(HEADER_HEIGHT))
            .mt(px(-HEADER_PULL))
            .mr(px(-HEADER_PULL))
            .flex()
            .items_center()
            .gap(px(ROW_GAP))
            .child(ui_id(
                div()
                    .font(ui_font(500))
                    .text_size(px(TITLE_SIZE))
                    .text_color(theme::FG_STRONG)
                    .child(TITLE),
                "usage.popover.title",
            ))
            .child(div().flex_1())
            .child(ui_id(
                div()
                    .font(tabular_font(400))
                    .text_size(px(SMALL_SIZE))
                    .text_color(theme::MUTED)
                    .child(self.model.ago.clone()),
                "usage.popover.ago",
            ))
            .child(ui_focus_id(
                tool,
                "usage.popover.refresh",
                self.refresh.is_focused(window),
            ))
            .into_any_element()
    }
}

fn level_color(level: Level) -> Color {
    match level {
        Level::Normal => theme::FG,
        Level::Warn => theme::BLOCKED.color,
        Level::Critical => theme::ERROR.color,
    }
}

fn block(block: &Block) -> impl IntoElement {
    let id = provider_id(block.provider);
    let title = div()
        .flex_none()
        .h(px(ROW_HEIGHT))
        .flex()
        .items_center()
        .gap(px(ROW_GAP))
        .text_color(theme::FG)
        .child(ui_id(
            div()
                .flex_none()
                .w(px(PROVIDER_ICON))
                .h(px(PROVIDER_ICON))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(PROVIDER_ICON))
                .line_height(px(PROVIDER_ICON))
                .child(provider_glyph(block.provider).to_string()),
            format!("usage.popover.icon:{id}"),
        ))
        .child(ui_id(
            div().flex_none().child(provider_name(block.provider)),
            format!("usage.popover.name:{id}"),
        ))
        .child(div().flex_1())
        .children(block.account.clone().map(|account| {
            ui_id(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(SMALL_SIZE))
                    .text_color(theme::MUTED)
                    .child(account),
                format!("usage.popover.account:{id}"),
            )
        }));
    let body: Vec<gpui::AnyElement> = match &block.body {
        Body::Lines(lines) => lines
            .iter()
            .enumerate()
            .map(|(i, line)| window_line(id, i, line).into_any_element())
            .collect(),
        Body::Reason(reason) => vec![
            ui_id(
                div()
                    .min_h(px(ROW_HEIGHT))
                    .pl(px(LINE_INDENT))
                    .flex()
                    .items_center()
                    .text_size(px(SMALL_SIZE))
                    .text_color(theme::MUTED)
                    .child(reason.clone()),
                format!("usage.popover.reason:{id}"),
            )
            .into_any_element(),
        ],
    };
    ui_id(
        div().flex().flex_col().child(title).children(body),
        format!("usage.popover.provider:{id}"),
    )
}

fn window_line(id: &str, i: usize, line: &Line) -> impl IntoElement {
    // The reset text continues the value's clause (`42% resets in 38m`, the lowercase of layout-c3): drawn with
    // its leading space like the other sentences drawn in pieces. Right-aligned, the space shows nothing.
    let reset = line.reset.as_ref().map(|r| format!(" {r}")).unwrap_or_default();
    ui_id(
        div()
            .flex_none()
            .h(px(ROW_HEIGHT))
            .pl(px(LINE_INDENT))
            .flex()
            .items_center()
            .child(ui_id(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(theme::MUTED)
                    .child(line.label.clone()),
                format!("usage.popover.label:{id}:{i}"),
            ))
            .child(
                div().flex_none().w(px(VALUE_COLUMN)).flex().justify_end().child(ui_id(
                    div()
                        .font(tabular_font(400))
                        .text_size(px(VALUE_SIZE))
                        .text_color(level_color(line.tone))
                        .child(line.value.clone()),
                    format!("usage.popover.value:{id}:{i}"),
                )),
            )
            .child(
                div().flex_none().w(px(RESET_COLUMN)).flex().justify_end().child(ui_id(
                    div()
                        .whitespace_nowrap()
                        .font(tabular_font(400))
                        .text_size(px(SMALL_SIZE))
                        .text_color(theme::MUTED)
                        .child(reset),
                    format!("usage.popover.reset:{id}:{i}"),
                )),
            ),
        format!("usage.popover.line:{id}:{i}"),
    )
}

impl Render for UsagePopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = self.header(window, cx);
        let pop = div()
            .id(SharedString::from("usage.popover"))
            .absolute()
            .left(px(LEFT))
            .bottom(px(self.bottom))
            .w(px(USAGE_WIDTH))
            .p(px(PADDING))
            .flex()
            .flex_col()
            .gap(px(SECTION_GAP))
            .bg(theme::BG)
            .border_1()
            .border_color(theme::LINE_STRONG)
            .rounded(px(theme::RADIUS_MAX))
            .font(ui_font(400))
            .occlude()
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(PopoverEvent::Dismiss)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    cx.stop_propagation();
                    cx.emit(PopoverEvent::Dismiss);
                }
            }))
            .child(header)
            .children(self.model.blocks.iter().map(block));
        ui_id(pop, "usage.popover")
    }
}
