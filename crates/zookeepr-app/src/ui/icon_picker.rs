//! The Edit modal's Icon and Colour rows (M2.U5; D31, R6, `layout-c3.html` c3-edit-project, c3-edit-custom-icon,
//! c3-edit-custom-color; AC-MODAL-05 – 08, 11, 13, 17, 19).
//!
//! Icon: a `metrics.modal.icon_columns`-column grid of `icon_cell_height` cells, `icon_grid_gap` apart, listing
//! `icons.curated` (animals first) and ending with `Custom…` over `custom_cell_span` columns; or, after `Custom…`,
//! the Custom icon view: the back chevron label, the glyph search field, `glyph_row_height` hit rows (16 px glyph ·
//! name with its R4 match · mono codepoint) and `Choose image…`. Colour: None, the eight swatch dots and `Custom`
//! in `swatch_cell` cells; with a custom colour, the flat SV square and hue strip (white 1 px handles) beside the hex
//! field with its preview dot. The current choice has a 1 px inset `fg_strong` outline; the keyboard-focused cell
//! a 1 px `muted` one inside it (AC-MODAL-07, AC-MODAL-11). Nothing here decides: `vm/edit.rs` does.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledText, Window, canvas, div, linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px,
};

use crate::icons::Icon;
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    edit_modal::{Drag, EditModal, FIELD_HEIGHT, ICON_BOX, SMALL_SIZE, own_icon},
    fonts::{mono_font, ui_font},
    icons::{glyph, icon},
    tabs::tooltip,
    test_ids::{ui_focus_id, ui_id},
    theme::{self, Color},
};
use crate::vm::edit::{Hsv, Outcome, Own, Stop, no_icon};

/// `metrics.modal.*` of the rows.
const LABEL_HEIGHT: f32 = 24.0;
const LABEL_MARGIN_TOP: f32 = 16.0;
const LABEL_GAP: f32 = 4.0;
const GRID_GAP: f32 = 4.0;
const CELL_HEIGHT: f32 = 32.0;
const CELL_GLYPH: f32 = 16.0;
const CUSTOM_SPAN: u16 = 2;
const SWATCH_CELL: f32 = 28.0;
const SWATCH_DOT: f32 = 14.0;
const SWATCH_GAP: f32 = 4.0;
const CUSTOM_PADDING_X: f32 = 8.0;
const GLYPH_ROW_HEIGHT: f32 = 28.0;
const GLYPH_ROW_PADDING_X: f32 = 16.0;
const GLYPH_GAP: f32 = 8.0;
const ROWS_MARGIN_TOP: f32 = 4.0;
/// `metrics.modal.error_padding_top`, `error_line_height`: the hex field's error line (AC-MODAL-18).
const ERROR_PADDING_TOP: f32 = 4.0;
const ERROR_LINE: f32 = 16.0;
/// `metrics.icon_small`: the back chevron.
const ICON_SMALL: f32 = 12.0;
/// `metrics.picker.*`.
const PICKER_GAP: f32 = 16.0;
const PICKER_MARGIN_TOP: f32 = 12.0;
const SV_WIDTH: f32 = 200.0;
const SV_HEIGHT: f32 = 120.0;
const HUE_HEIGHT: f32 = 8.0;
/// The hex field goes under the square where it would be narrower.
const HEX_MIN_WIDTH: f32 = 96.0;
const HUE_MARGIN_TOP: f32 = 8.0;
const RING: f32 = 10.0;
const BAR_WIDTH: f32 = 4.0;
const BAR_HEIGHT: f32 = 12.0;
/// `type.roles.match` weight (R4).
const MATCH_WEIGHT: f32 = 600.0;
/// `copy.*`.
pub const ICON_LABEL: &str = "Icon";
pub const COLOUR_LABEL: &str = "Colour";
pub const CUSTOM_ICON: &str = "Custom…";
/// The own icon of an environment or a tab.
pub const DEFAULT_ICON: &str = "Default";
/// No icon, no colour.
const NONE: &str = "None";
pub const CUSTOM_ICON_LABEL: &str = "Custom icon";
pub const CHOOSE_IMAGE: &str = "Choose image…";
pub const CUSTOM_COLOUR: &str = "Custom";
pub const BACK_TOOLTIP: &str = "Back to icons";

/// The bounds of the SV square and hue strip as last painted, for drags.
#[derive(Clone, Default)]
pub struct PickerBounds {
    pub sv: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub hue: Rc<Cell<Option<Bounds<Pixels>>>>,
}

fn label(id: &str, content: impl IntoElement) -> impl IntoElement {
    ui_id(
        div()
            .h(px(LABEL_HEIGHT))
            .mt(px(LABEL_MARGIN_TOP))
            .flex()
            .items_center()
            .gap(px(LABEL_GAP))
            .font(ui_font(500))
            .text_size(px(SMALL_SIZE))
            .text_color(theme::MUTED)
            .child(content),
        id.to_owned(),
    )
}

/// A choice cell: `fg_strong` 1 px inset outline when current; a `muted` one inside it when focused.
fn outlined(
    cell: gpui::Stateful<gpui::Div>,
    current: bool,
    focused: bool,
    window: &Window,
) -> gpui::Stateful<gpui::Div> {
    let ring = |inset: f32, color: Color| {
        div()
            .absolute()
            .top(px(inset))
            .left(px(inset))
            .right(px(inset))
            .bottom(px(inset))
            .border(theme::hairline(window))
            .border_color(color)
            .rounded(px(theme::RADIUS_MAX))
    };
    cell.relative()
        .rounded(px(theme::RADIUS_MAX))
        .text_color(if current { theme::FG_STRONG } else { theme::MUTED })
        .when(current, |d| d.child(ring(0.0, theme::FG_STRONG)))
        .when(focused, |d| {
            d.child(ring(if current { 1.0 } else { 0.0 }, theme::MUTED))
        })
}

/// The place of the grid or the glyph list, the swatches and the picker among [`rows`].
pub const ICONS_ROW: usize = 2;
pub const COLOURS_ROW: usize = 4;
pub const PICKER_ROW: usize = 5;

/// The Icon and Colour rows: a label, the glyph search (nothing beside the grid), the icons, a label, the swatches and the
/// open picker.
pub fn rows(modal: &EditModal, window: &Window, cx: &mut Context<EditModal>) -> Vec<AnyElement> {
    let edit = modal.edit();
    // (ring, focused): the keyboard ring is drawn, the row holds keyboard focus (the walk records it).
    let has = modal.focus_handle_for_rows().is_focused(window);
    let keyboard = has && window.last_input_was_keyboard();
    let on = |stop: Stop| (keyboard && edit.focus() == stop, has && edit.focus() == stop);
    let [title, search, icons] = match edit.glyphs() {
        Some(_) => glyph_view(modal, window, cx),
        None => icon_grid(modal, on(Stop::Icons), window, cx),
    };
    let colours = colour_row(modal, on(Stop::Colors), window, cx);
    let picker = edit.picker().map(|hsv| colour_picker(modal, hsv, window, cx));
    let colour = label("modal.label:colour", COLOUR_LABEL).into_any_element();
    let mut rows = vec![title, search, icons, colour, colours];
    rows.extend(picker);
    rows
}

fn icon_grid(
    modal: &EditModal,
    (focused, has): (bool, bool),
    window: &Window,
    cx: &mut Context<EditModal>,
) -> [AnyElement; 3] {
    let edit = modal.edit();
    let current = edit.current_cell();
    let cursor = edit.grid_cursor();
    let mut grid = div()
        .mt(px(ROWS_MARGIN_TOP))
        .grid()
        .grid_cols(crate::vm::edit::ICON_COLUMNS as u16)
        .gap(px(GRID_GAP));
    for (at, (name, c)) in edit.curated().iter().enumerate() {
        let id = format!("modal.icon:{name}");
        let ink = if at == current { theme::FG_STRONG } else { theme::MUTED };
        // How it looks without a choice of the user.
        let own = edit.own_icon().filter(|_| no_icon(name));
        let label = match own {
            Some(Own::Nothing) => NONE,
            Some(_) => DEFAULT_ICON,
            None => name,
        };
        let cell = div()
            .id(SharedString::from(id.clone()))
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(at == current)
            .h(px(CELL_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .hover(|s| s.bg(theme::FILL_HOVER))
            .child(match own {
                Some(own) => own_icon(own, CELL_GLYPH, ink, window),
                None => glyph(*c, CELL_GLYPH, ink).into_any_element(),
            })
            .tooltip(move |_, cx| tooltip(label, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                let outcome = this.edit.click_icon(at);
                this.after(outcome, window, cx);
            }));
        let cell = outlined(cell, at == current, focused && at == cursor, window);
        grid = grid.child(ui_focus_id(cell, id, has && at == cursor));
    }
    let custom = edit.custom_cell();
    let cell = div()
        .id("modal.icon.custom")
        .role(Role::Button)
        .aria_label(CUSTOM_ICON)
        .aria_selected(current == custom)
        .col_span(CUSTOM_SPAN)
        .h(px(CELL_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .hover(|s| s.bg(theme::FILL_HOVER))
        .child(CUSTOM_ICON)
        .on_click(cx.listener(move |this, _, window, cx| {
            let outcome = this.edit.click_icon(custom);
            this.after(outcome, window, cx);
        }));
    grid = grid.child(ui_focus_id(
        outlined(cell, current == custom, focused && cursor == custom, window),
        "modal.icon.custom",
        has && cursor == custom,
    ));
    [
        label("modal.label:icon", ICON_LABEL).into_any_element(),
        div().into_any_element(),
        ui_id(grid, "modal.icons").into_any_element(),
    ]
}

/// `name` with the matched range bright (R4); no background.
fn highlighted(name: &str, range: Option<std::ops::Range<usize>>) -> StyledText {
    let style = HighlightStyle {
        color: Some(theme::FG_STRONG.into()),
        font_weight: Some(FontWeight(MATCH_WEIGHT)),
        ..Default::default()
    };
    let range = range.filter(|r| name.get(r.clone()).is_some());
    StyledText::new(SharedString::from(name.to_owned())).with_highlights(range.map(|r| (r, style)))
}

fn glyph_view(modal: &EditModal, window: &Window, cx: &mut Context<EditModal>) -> [AnyElement; 3] {
    let edit = modal.edit();
    let (hits, selected) = edit.glyphs().unwrap_or_default();
    let back = div()
        .id("modal.glyph.back")
        .role(Role::Button)
        .aria_label(BACK_TOOLTIP)
        .flex()
        .items_center()
        .gap(px(LABEL_GAP))
        .child(icon(Icon::ChevronLeft, ICON_SMALL, theme::MUTED))
        .child(CUSTOM_ICON_LABEL)
        .tooltip(|_, cx| tooltip(BACK_TOOLTIP, cx))
        .on_click(cx.listener(|this, _, window, cx| {
            this.edit.back();
            this.after(Outcome::Stay, window, cx);
        }));
    let query = modal.query_input();
    let focused = edit.focus() == Stop::Glyphs && gpui::Focusable::focus_handle(query.read(cx), cx).is_focused(window);
    let search = div()
        .id("modal.glyph_search")
        .relative()
        .h(px(FIELD_HEIGHT))
        .flex()
        .items_center()
        .gap(px(GLYPH_GAP))
        .child(icon(Icon::Search, ICON_BOX, theme::MUTED))
        .child(div().flex_1().min_w_0().child(query))
        .hairlines(
            theme::Sides::BOTTOM,
            if focused { theme::FG } else { theme::LINE },
            window,
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.edit.set_focus(Stop::Glyphs);
                this.after(Outcome::Stay, window, cx);
            }),
        );
    let row = |id: String, name: SharedString, at: usize, cx: &mut Context<EditModal>| {
        div()
            .id(SharedString::from(id))
            .role(Role::Button)
            .aria_label(name)
            .aria_selected(at == selected)
            .h(px(GLYPH_ROW_HEIGHT))
            .mx(px(-GLYPH_ROW_PADDING_X))
            .px(px(GLYPH_ROW_PADDING_X))
            .flex()
            .items_center()
            .gap(px(GLYPH_GAP))
            .whitespace_nowrap()
            .on_click(cx.listener(move |this, _, window, cx| {
                let outcome = this.edit.click_glyph(at);
                this.after(outcome, window, cx);
            }))
    };
    let mut list = div().mt(px(ROWS_MARGIN_TOP)).flex().flex_col();
    for at in edit.glyph_window() {
        let Some(hit) = hits.get(at) else { continue };
        let current = at == selected;
        let id = format!("modal.glyph:{}", hit.name);
        let el = row(id.clone(), hit.name.to_string().into(), at, cx)
            .text_color(if current { theme::FG_STRONG } else { theme::FG })
            .map(|d| {
                if current {
                    d.bg(theme::FILL_SELECTED)
                } else {
                    d.hover(|s| s.bg(theme::FILL_HOVER))
                }
            })
            .child(glyph(
                hit.glyph,
                CELL_GLYPH,
                if current { theme::FG_STRONG } else { theme::FG },
            ))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(highlighted(&hit.name, hit.matched.clone())),
            )
            .child(
                div()
                    .ml_auto()
                    .flex_none()
                    .font(mono_font(false))
                    .text_size(px(SMALL_SIZE))
                    .text_color(theme::MUTED)
                    .child(format!("{:x}", u32::from(hit.glyph))),
            );
        list = list.child(ui_id(el, id));
    }
    let image = || {
        let image = row("modal.glyph.image".into(), CHOOSE_IMAGE.into(), hits.len(), cx)
            .mt(px(ROWS_MARGIN_TOP))
            .map(|d| {
                if selected == hits.len() {
                    d.bg(theme::FILL_SELECTED).text_color(theme::FG_STRONG)
                } else {
                    d.hover(|s| s.bg(theme::FILL_HOVER))
                }
            })
            .child(icon(Icon::Image, CELL_GLYPH, theme::MUTED))
            .child(CHOOSE_IMAGE);
        ui_id(image, "modal.glyph.image")
    };
    list = list.children(edit.images().then(image));
    [
        label("modal.label:icon", back).into_any_element(),
        ui_focus_id(search, "modal.glyph_search", focused).into_any_element(),
        ui_id(list, "modal.glyphs").into_any_element(),
    ]
}

fn colour_row(
    modal: &EditModal,
    (focused, has): (bool, bool),
    window: &Window,
    cx: &mut Context<EditModal>,
) -> AnyElement {
    let edit = modal.edit();
    let current = edit.current_swatch();
    let cursor = edit.swatch_cursor();
    let cell = |id: String, name: SharedString, at: usize, cx: &mut Context<EditModal>| {
        div()
            .id(SharedString::from(id))
            .role(Role::Button)
            .aria_label(name)
            .aria_selected(at == current)
            .h(px(SWATCH_CELL))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.edit.click_color(at);
                this.after(Outcome::Stay, window, cx);
            }))
    };
    let mut row = div().mt(px(ROWS_MARGIN_TOP)).flex().flex_wrap().gap(px(SWATCH_GAP));
    let none = cell("modal.color:none".into(), NONE.into(), 0, cx)
        .w(px(SWATCH_CELL))
        .child(icon(Icon::NoneColor, ICON_BOX, theme::MUTED))
        .tooltip(|_, cx| tooltip(NONE, cx));
    row = row.child(ui_focus_id(
        outlined(none, current == 0, focused && cursor == 0, window),
        "modal.color:none",
        has && cursor == 0,
    ));
    for (i, (name, rgb)) in theme::SWATCHES.iter().enumerate() {
        let at = i + 1;
        let id = format!("modal.color:{name}");
        let title = format!("{}{}", name[..1].to_ascii_uppercase(), &name[1..]);
        let dot = div()
            .w(px(SWATCH_DOT))
            .h(px(SWATCH_DOT))
            .rounded_full()
            .bg(Color::hex(*rgb));
        let el = cell(id.clone(), title.clone().into(), at, cx)
            .w(px(SWATCH_CELL))
            .child(dot)
            .tooltip(move |_, cx| tooltip(&title, cx));
        let el = outlined(el, current == at, focused && cursor == at, window);
        row = row.child(ui_focus_id(el, id, has && cursor == at));
    }
    let at = theme::SWATCHES.len() + 1;
    let custom = cell("modal.color:custom".into(), CUSTOM_COLOUR.into(), at, cx)
        .px(px(CUSTOM_PADDING_X))
        .whitespace_nowrap()
        .child(CUSTOM_COLOUR);
    row = row.child(ui_focus_id(
        outlined(custom, current == at, focused && cursor == at, window),
        "modal.color:custom",
        has && cursor == at,
    ));
    ui_id(row, "modal.colors").into_any_element()
}

/// Records the painted bounds of its parent into `cell`.
fn measure(cell: Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement {
    canvas(move |bounds, _, _| cell.set(Some(bounds)), |_, _, _, _| {})
        .absolute()
        .size_full()
}

/// The fraction (`x`, `y`) of `bounds` at `position`.
fn fraction(bounds: Option<Bounds<Pixels>>, position: gpui::Point<Pixels>) -> Option<(f32, f32)> {
    let b = bounds?;
    let w = f32::from(b.size.width).max(1.0);
    let h = f32::from(b.size.height).max(1.0);
    Some((
        f32::from(position.x - b.origin.x) / w,
        f32::from(position.y - b.origin.y) / h,
    ))
}

/// A mouse listener of the picker.
type Listener<E> = Box<dyn Fn(&E, &mut Window, &mut gpui::App)>;

/// A press in the SV square or hue strip starts a drag there.
fn press(drag: Drag, cell: Rc<Cell<Option<Bounds<Pixels>>>>, cx: &mut Context<EditModal>) -> Listener<MouseDownEvent> {
    Box::new(
        cx.listener(move |this: &mut EditModal, event: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            if let Some((x, y)) = fraction(cell.get(), event.position) {
                this.drag_to(drag, x, y, window, cx);
            }
        }),
    )
}

/// A move with the button held continues that drag.
fn moved(drag: Drag, cell: Rc<Cell<Option<Bounds<Pixels>>>>, cx: &mut Context<EditModal>) -> Listener<MouseMoveEvent> {
    Box::new(
        cx.listener(move |this: &mut EditModal, event: &MouseMoveEvent, window, cx| {
            if this.drag == Some(drag)
                && event.pressed_button == Some(MouseButton::Left)
                && let Some((x, y)) = fraction(cell.get(), event.position)
            {
                this.drag_to(drag, x, y, window, cx);
            }
        }),
    )
}

/// The six hue segments of the strip, red → yellow → green → cyan → blue → magenta → red.
const HUE_STOPS: [u32; 7] = [0xff0000, 0xffff00, 0x00ff00, 0x00ffff, 0x0000ff, 0xff00ff, 0xff0000];

fn colour_picker(modal: &EditModal, hsv: Hsv, window: &Window, cx: &mut Context<EditModal>) -> AnyElement {
    let bounds = modal.picker_bounds();
    let pure = Hsv { s: 1.0, v: 1.0, ..hsv }.to_rgb();
    let (rx, ry) = hsv.ring();
    let ring = div()
        .absolute()
        .left(px(rx - RING / 2.0))
        .top(px(ry - RING / 2.0))
        .w(px(RING))
        .h(px(RING))
        .rounded_full()
        .border(theme::hairline(window))
        .border_color(theme::PICKER_HANDLE);
    let sv = div()
        .id("modal.picker.sv")
        .relative()
        .w(px(SV_WIDTH))
        .h(px(SV_HEIGHT))
        .bg(Color::hex(pure))
        .child(div().absolute().size_full().bg(linear_gradient(
            90.0,
            linear_color_stop(Color::hex(0xffffff), 0.0),
            linear_color_stop(Color::hex(0xffffff).alpha(0.0), 1.0),
        )))
        .child(div().absolute().size_full().bg(linear_gradient(
            0.0,
            linear_color_stop(Color::hex(0x000000), 0.0),
            linear_color_stop(Color::hex(0x000000).alpha(0.0), 1.0),
        )))
        .child(ring)
        .child(measure(bounds.sv.clone()))
        .on_mouse_down(MouseButton::Left, press(Drag::Sv, bounds.sv.clone(), cx))
        .on_mouse_move(moved(Drag::Sv, bounds.sv.clone(), cx));
    // Whole-pixel segment edges: six 33.3 px segments are each snapped to 33 px and leave the strip 2 px short.
    let edge = |k: usize| (k as f32 * SV_WIDTH / 6.0).round();
    let mut hue = div()
        .id("modal.picker.hue")
        .relative()
        .mt(px(HUE_MARGIN_TOP))
        .w(px(SV_WIDTH))
        .h(px(HUE_HEIGHT))
        .flex();
    for (k, pair) in HUE_STOPS.windows(2).enumerate() {
        hue = hue.child(div().w(px(edge(k + 1) - edge(k))).h_full().bg(linear_gradient(
            90.0,
            linear_color_stop(Color::hex(pair[0]), 0.0),
            linear_color_stop(Color::hex(pair[1]), 1.0),
        )));
    }
    let bar = div()
        .absolute()
        .left(px(hsv.bar() - BAR_WIDTH / 2.0))
        .top(px((HUE_HEIGHT - BAR_HEIGHT) / 2.0))
        .w(px(BAR_WIDTH))
        .h(px(BAR_HEIGHT))
        .border(theme::hairline(window))
        .border_color(theme::PICKER_HANDLE);
    let hue = hue
        .child(bar)
        .child(measure(bounds.hue.clone()))
        .on_mouse_down(MouseButton::Left, press(Drag::Hue, bounds.hue.clone(), cx))
        .on_mouse_move(moved(Drag::Hue, bounds.hue, cx));
    let hex = modal.hex_input();
    let focused =
        modal.edit().focus() == Stop::Hex && gpui::Focusable::focus_handle(hex.read(cx), cx).is_focused(window);
    let tint = modal.edit().tint().unwrap_or(0);
    let hex_error = modal.edit().hex_error().map(|e| {
        ui_id(
            div()
                .pt(px(ERROR_PADDING_TOP))
                .text_size(px(SMALL_SIZE))
                .line_height(px(ERROR_LINE))
                .text_color(theme::ERROR.color)
                .child(e.to_owned()),
            "modal.picker.error",
        )
    });
    let line = if hex_error.is_some() {
        theme::ERROR.color
    } else if focused {
        theme::FG
    } else {
        theme::LINE
    };
    let field = div()
        .id("modal.picker.hex")
        .relative()
        .h(px(FIELD_HEIGHT))
        .flex()
        .items_center()
        .gap(px(GLYPH_GAP))
        .child(
            div()
                .w(px(SWATCH_DOT))
                .h(px(SWATCH_DOT))
                .flex_none()
                .rounded_full()
                .bg(Color::hex(tint)),
        )
        .child(div().flex_1().min_w_0().child(hex))
        .hairlines(theme::Sides::BOTTOM, line, window)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.edit.set_focus(Stop::Hex);
                this.after(Outcome::Stay, window, cx);
            }),
        );
    div()
        .mt(px(PICKER_MARGIN_TOP))
        .flex()
        .flex_wrap()
        .gap(px(PICKER_GAP))
        .child(
            div()
                .w(px(SV_WIDTH))
                .flex_none()
                .child(ui_id(sv, "modal.picker.sv"))
                .child(ui_id(hue, "modal.picker.hue")),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(HEX_MIN_WIDTH))
                .child(ui_focus_id(field, "modal.picker.hex", focused))
                .children(hex_error),
        )
        .into_any_element()
}
