//! The line that finds: over the top right of a terminal and of the page of the files. Whoever has it says what was found
//! and does what a key or a button asks for.

use gpui::{
    AnyElement, App, ClickEvent, Entity, FocusHandle, Focusable as _, InteractiveElement as _, IntoElement as _,
    KeyDownEvent, MouseButton, ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use super::button;
use super::fonts::ui_font;
use super::icons::icon;
use super::root::UiZoom;
use super::tabs::{keep_focus, tooltip};
use super::test_ids::{ui_focus_id, ui_id};
use super::text_input::TextInput;
use super::theme::{self, Hairlines as _};
use crate::icons::Icon;
use crate::vm::a11y::{Name, activates};

/// The project filter's line (`ui/panel_filter.rs`): its height and text; the search row's glyph and gap.
pub const HEIGHT: f32 = 28.0;
const TEXT_SIZE: f32 = 13.0;
const ICON_BOX: f32 = 14.0;
const GAP: f32 = 8.0;
/// `metrics.panel.tool` and its icon: the buttons beside the count.
const TOOL: f32 = 24.0;
const TOOL_ICON: f32 = 16.0;
/// `metrics.panel.head_padding_right`: from the last button to the edge, as in the panel head.
const TOOL_END: f32 = 4.0;
/// The tooltips' width, less in a narrow terminal.
const WIDTH: f32 = 360.0;

/// The ids of a line and its parts.
pub struct Ids {
    pub line: &'static str,
    pub icon: &'static str,
    pub input: &'static str,
    pub count: &'static str,
    pub up: &'static str,
    pub down: &'static str,
}

/// The field and the two buttons of an open line.
pub struct Stops {
    pub input: Entity<TextInput>,
    pub up: FocusHandle,
    pub down: FocusHandle,
}

impl Stops {
    pub fn new(input: Entity<TextInput>, cx: &App) -> Stops {
        Stops {
            input,
            up: cx.focus_handle(),
            down: cx.focus_handle(),
        }
    }

    /// Whether the keyboard is in the line.
    pub fn focused(&self, window: &Window, cx: &App) -> bool {
        let stops = [&self.input.focus_handle(cx), &self.up, &self.down];
        stops.into_iter().any(|stop| stop.is_focused(window))
    }
}

/// What a line shows.
pub struct Line<'a> {
    pub ids: &'static Ids,
    pub stops: &'a Stops,
    pub count: &'a str,
    /// There is a match to step to.
    pub matched: bool,
    /// What the buttons do, with their keys.
    pub tips: [&'static str; 2],
}

/// The button that steps up or down, drawn like the panel head's; off without a match, and no stop then.
fn step_button(
    line: &Line<'_>,
    up: bool,
    window: &Window,
    step: impl Fn(bool, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let (id, tip, glyph, handle) = match up {
        true => (line.ids.up, line.tips[0], Icon::ChevronUp, &line.stops.up),
        false => (line.ids.down, line.tips[1], Icon::ChevronDown, &line.stops.down),
    };
    let focused = handle.is_focused(window);
    let name = Name::of(tip);
    if !line.matched {
        let off = button::Off {
            id: id.into(),
            focus: Some(handle.clone()),
            sign: glyph,
            size: (TOOL, TOOL_ICON),
            label: tip.into(),
        };
        return button::off(off, window, move |_, cx| tooltip(tip, cx));
    }
    let click = step.clone();
    let el = div()
        .id(id)
        .role(Role::Button)
        .aria_label(name.label)
        .when_some(name.chord, |d, keys| d.aria_keyshortcuts(keys.replace(',', "")))
        .track_focus(&handle.clone().tab_stop(true))
        .relative()
        .flex_none()
        .size(px(TOOL))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(theme::RADIUS_MAX))
        .child(icon(glyph, TOOL_ICON, theme::MUTED))
        .when(focused && window.last_input_was_keyboard(), |d| {
            d.child(theme::focus_ring(window))
        })
        .tooltip(move |_, cx| tooltip(tip, cx))
        .hover(|s| s.bg(theme::FILL_HOVER))
        // Enter and Space act on key down; GPUI's key-up click for them is ignored.
        .on_click(move |event: &ClickEvent, window, cx| {
            if !event.is_keyboard() {
                click(up, window, cx);
            }
        })
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if activates(&event.keystroke.key, !event.keystroke.modifiers.modified()) {
                cx.stop_propagation();
                step(up, window, cx);
            }
        });
    ui_focus_id(keep_focus(el), id, focused).into_any_element()
}

/// The line at the top right of what it is over, `top` px below its top and `inset` from its sides: it covers as little of it
/// as a field can.
/// `step` is asked to go up (true) or down, `key` hears every key pressed in it first.
pub fn find_line(
    line: &Line<'_>,
    (top, inset): (f32, f32),
    window: &Window,
    cx: &App,
    key: impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static,
    step: impl Fn(bool, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let (zoom, ids) = (UiZoom::get(cx), line.ids);
    let focused = line.stops.input.focus_handle(cx).is_focused(window);
    let count = div()
        .flex_none()
        .whitespace_nowrap()
        .text_color(theme::MUTED)
        .child(line.count.to_owned());
    // A popover's edges to the text beside it, and the search fields' one line below.
    let edges = theme::Sides {
        top: false,
        bottom: false,
        ..theme::Sides::ALL
    };
    let below = if focused { theme::FG } else { theme::LINE_STRONG };
    let buttons = [true, false].map(|up| step_button(line, up, window, step.clone()));
    let field = div()
        .relative()
        .h(px(zoom.scaled(HEIGHT)))
        .pl(px(GAP))
        .pr(px(TOOL_END))
        .flex()
        .items_center()
        .gap(px(GAP))
        .bg(theme::BG)
        .font(ui_font(400))
        .text_size(px(zoom.scaled(TEXT_SIZE)))
        .occlude()
        // A press here is not one in what is behind it.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_key_down(key)
        .child(ui_id(icon(Icon::Search, ICON_BOX, theme::MUTED), ids.icon))
        .child(ui_focus_id(
            div().flex_1().min_w_0().child(line.stops.input.clone()),
            ids.input,
            focused,
        ))
        .child(ui_id(count, ids.count))
        .child(div().flex().flex_none().children(buttons))
        .hairlines(edges, theme::LINE_STRONG, window)
        .hairlines(theme::Sides::BOTTOM, below, window);
    div()
        .absolute()
        .top(px(top))
        .right(px(inset))
        .left(px(inset))
        .flex()
        .justify_end()
        .child(ui_id(div().w(px(WIDTH)).max_w_full().child(field), ids.line))
        .into_any_element()
}
