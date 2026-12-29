//! Titlebar (M1.U5, PLAN §Tab strip): the tab strip is the window caption.
//!
//! Windows: the system titlebar is hidden ([`titlebar_options`]) and the strip's regions are GPUI window-control
//! areas, so Windows answers the hit-test itself: dragging and double-clicking the gaps, Snap Layouts over the
//! maximize button, minimize and close. Linux: the window asks the compositor for server-side decorations
//! ([`REQUESTED_DECORATIONS`]); when it leaves them to the client (GNOME always does), the strip draws the caption
//! buttons, the gaps move and maximize the window ([`CaptionDrag`]), and [`resize_frame`] resizes from the edges.
//! Which region is what comes from `vm::tabs` ([`Hit`], [`Chrome`]); this file only binds it to the platform.
//!
//! Derived from herdr-app src/window/titlebar.rs, Apache-2.0; modified: the caption is the tab strip rather than a
//! separate strip, regions come from the strip layout, Windows relies on GPUI's own non-client handling of the
//! control areas instead of posting `WM_SYSCOMMAND`, and the macOS paths are dropped.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, App, Div, InteractiveElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels,
    Point, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, TitlebarOptions, Window,
    WindowControlArea, WindowDecorations, div, px,
};

use crate::{
    icons::Icon,
    ui::{icons::icon, test_ids::ui_id, theme},
    vm::tabs::{CAPTION_BUTTON_WIDTH, Chrome, Hit, ICON_SMALL},
};

/// The decorations the main window asks for on Linux; the compositor may answer with client-side ones.
pub const REQUESTED_DECORATIONS: WindowDecorations = WindowDecorations::Server;

/// How far the pointer moves before a press in a caption gap moves the window (Linux CSD).
const DRAG_START: f32 = 4.0;

/// The grab band along the window edges when the client resizes the window (Linux CSD).
#[cfg(not(windows))]
const EDGE: f32 = 6.0;

/// The main window's titlebar: on Windows the OS frame's caption is hidden and the strip replaces it; the title
/// stays on the OS window for the taskbar and Alt-Tab, and the strip paints none (AC-TABS-07, AC-TRAY-23).
pub fn titlebar_options(title: SharedString) -> TitlebarOptions {
    TitlebarOptions {
        title: Some(title),
        appears_transparent: cfg!(windows),
        traffic_light_position: None,
    }
}

/// The main window's minimum size (AC-TABS-27): the rail and the work column's minimum with custom chrome (the
/// caption buttons, the drag gap, `+` and one tab) by `metrics.window.min_height`. The OS stops a resize there;
/// the panel has collapsed before that.
pub fn min_size() -> gpui::Size<Pixels> {
    use crate::vm::panel;
    let width = panel::window_min_width(panel::work_min_width(Chrome::Windows));
    gpui::size(px(width), px(panel::WINDOW_MIN_HEIGHT))
}

/// The decorations the UI harness's fixture says the compositor granted (`[window] titlebar`), which GPUI's test
/// window cannot report: it always answers server-side.
#[cfg(not(windows))]
struct GrantedChrome(Chrome);

#[cfg(not(windows))]
impl gpui::Global for GrantedChrome {}

/// Who draws the frame of `window` now: nobody in full screen, else on Linux whatever the compositor granted, re-read every frame since
/// it can change at runtime.
pub fn chrome(window: &Window, cx: &App) -> Chrome {
    if window.is_fullscreen() {
        return Chrome::FullScreen;
    }
    #[cfg(windows)]
    {
        let _ = (window, cx);
        Chrome::Windows
    }
    #[cfg(not(windows))]
    {
        if let Some(GrantedChrome(chrome)) = cx.try_global::<GrantedChrome>() {
            return *chrome;
        }
        match window.window_decorations() {
            gpui::Decorations::Server => Chrome::LinuxServer,
            gpui::Decorations::Client { .. } => Chrome::LinuxClient,
        }
    }
}

/// Under the UI harness on Linux: the compositor left the decorations to the client (`true`, the fixtures'
/// default custom titlebar) or drew its own (`s-linux-ssd`). Windows always draws its custom titlebar.
#[cfg(feature = "ui-test")]
pub fn set_test_client_decorations(cx: &mut App, client: bool) {
    #[cfg(not(windows))]
    cx.set_global(GrantedChrome(if client {
        Chrome::LinuxClient
    } else {
        Chrome::LinuxServer
    }));
    #[cfg(windows)]
    let _ = (cx, client);
}

/// The platform control area of a strip region: Windows maps it to `HTCAPTION`/`HTMINBUTTON`/`HTMAXBUTTON`/
/// `HTCLOSE` (AC-TABS-09); other platforms ignore it.
pub fn control_area(hit: Hit) -> Option<WindowControlArea> {
    match hit {
        Hit::Client => None,
        Hit::Caption => Some(WindowControlArea::Drag),
        Hit::Min => Some(WindowControlArea::Min),
        Hit::Max => Some(WindowControlArea::Max),
        Hit::Close => Some(WindowControlArea::Close),
    }
}

/// Marks `el` as the platform region of `hit`.
fn with_area<E: InteractiveElement>(el: E, hit: Hit) -> E {
    match control_area(hit) {
        Some(area) => el.window_control_area(area),
        None => el,
    }
}

/// A press in a caption gap on Linux CSD: moves the window once the pointer travels [`DRAG_START`] px, and a
/// double-click toggles maximize; a right press opens the window menu. On Windows the OS does all of this from
/// the control area, so the gap carries no handlers.
#[derive(Clone, Default)]
pub struct CaptionDrag(Rc<Cell<Option<Point<Pixels>>>>);

impl CaptionDrag {
    /// Makes `el` a caption gap for `chrome`.
    pub fn region(&self, el: Div, chrome: Chrome) -> Div {
        let el = with_area(el, Hit::Caption);
        if !chrome.client_caption() {
            return el;
        }
        let (down, moved) = (self.0.clone(), self.0.clone());
        el.on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, _| {
            if ev.click_count == 2 {
                down.set(None);
                window.zoom_window();
            } else {
                down.set(Some(ev.position));
            }
        })
        .on_mouse_down(MouseButton::Right, |ev: &MouseDownEvent, window, _| {
            window.show_window_menu(ev.position)
        })
        .on_mouse_move(move |ev: &MouseMoveEvent, window, _| {
            let Some(from) = moved.get() else {
                return;
            };
            if ev.pressed_button != Some(MouseButton::Left) {
                moved.set(None);
                return;
            }
            let d = ev.position - from;
            if d.x.abs() > px(DRAG_START) || d.y.abs() > px(DRAG_START) {
                moved.set(None);
                window.start_window_move();
            }
        })
    }
}

/// One caption button (`tabs.ctl:min|max|close`): `CAPTION_BUTTON_WIDTH` wide and `height` tall (the strip's:
/// `CAPTION_BUTTON_HEIGHT` at 100 % UI zoom), a `metrics.icon_small` icon in `muted`, `fill_hover` under the
/// pointer. On Windows the OS presses it (control area); on Linux CSD a click minimizes, toggles maximize, or
/// calls `on_close`.
pub fn caption_button(
    hit: Hit,
    glyph: Icon,
    chrome: Chrome,
    height: f32,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let key = caption_key(hit);
    let button = with_area(
        div()
            .id(SharedString::from(format!("tabs.ctl:{key}")))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(CAPTION_BUTTON_WIDTH))
            .h(px(height))
            .hover(|s| s.bg(theme::FILL_HOVER))
            .child(ui_id(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(ICON_SMALL))
                    .child(icon(glyph, ICON_SMALL, theme::MUTED)),
                format!("tabs.ctl.icon:{key}"),
            )),
        hit,
    );
    if !chrome.client_caption() {
        return button;
    }
    // Enter and Space press a focused caption button on key down (`ui::tabs`); GPUI's key-up click is ignored.
    button.on_click(move |event, window, cx| match hit {
        _ if event.is_keyboard() => {}
        Hit::Min => window.minimize_window(),
        Hit::Max => window.zoom_window(),
        _ => on_close(window, cx),
    })
}

/// The `tabs.ctl:<key>` key of a caption button.
pub fn caption_key(hit: Hit) -> &'static str {
    match hit {
        Hit::Min => "min",
        Hit::Max => "max",
        _ => "close",
    }
}

/// Wraps the window's content in the edge grips a client-decorated Linux window resizes from; returns `tree`
/// unchanged on Windows, with server decorations, and while maximized or fullscreen.
pub fn resize_frame(tree: AnyElement, window: &Window) -> AnyElement {
    #[cfg(windows)]
    {
        let _ = window;
        tree
    }
    #[cfg(not(windows))]
    {
        use gpui::{CursorStyle, Decorations, IntoElement as _, ResizeEdge};

        let Decorations::Client { tiling } = window.window_decorations() else {
            return tree;
        };
        if window.is_maximized() || window.is_fullscreen() {
            return tree;
        }
        let e = px(EDGE);
        let grip =
            |id: &'static str, edge: ResizeEdge, cursor: CursorStyle| {
                div().id(id).absolute().occlude().cursor(cursor).on_mouse_down(
                    MouseButton::Left,
                    move |_, window, cx| {
                        cx.stop_propagation();
                        window.start_window_resize(edge);
                    },
                )
            };
        let (top, bottom, left, right) = (!tiling.top, !tiling.bottom, !tiling.left, !tiling.right);
        let mut grips: Vec<AnyElement> = Vec::new();
        if top {
            grips.push(
                grip("window.resize.t", ResizeEdge::Top, CursorStyle::ResizeUpDown)
                    .top_0()
                    .left(e)
                    .right(e)
                    .h(e)
                    .into_any_element(),
            );
        }
        if bottom {
            grips.push(
                grip("window.resize.b", ResizeEdge::Bottom, CursorStyle::ResizeUpDown)
                    .bottom_0()
                    .left(e)
                    .right(e)
                    .h(e)
                    .into_any_element(),
            );
        }
        if left {
            grips.push(
                grip("window.resize.l", ResizeEdge::Left, CursorStyle::ResizeLeftRight)
                    .left_0()
                    .top(e)
                    .bottom(e)
                    .w(e)
                    .into_any_element(),
            );
        }
        if right {
            grips.push(
                grip("window.resize.r", ResizeEdge::Right, CursorStyle::ResizeLeftRight)
                    .right_0()
                    .top(e)
                    .bottom(e)
                    .w(e)
                    .into_any_element(),
            );
        }
        let corner = |id, edge, cursor| grip(id, edge, cursor).w(e * 2.).h(e * 2.);
        if top && left {
            grips.push(
                corner(
                    "window.resize.tl",
                    ResizeEdge::TopLeft,
                    CursorStyle::ResizeUpLeftDownRight,
                )
                .top_0()
                .left_0()
                .into_any_element(),
            );
        }
        if top && right {
            grips.push(
                corner(
                    "window.resize.tr",
                    ResizeEdge::TopRight,
                    CursorStyle::ResizeUpRightDownLeft,
                )
                .top_0()
                .right_0()
                .into_any_element(),
            );
        }
        if bottom && left {
            grips.push(
                corner(
                    "window.resize.bl",
                    ResizeEdge::BottomLeft,
                    CursorStyle::ResizeUpRightDownLeft,
                )
                .bottom_0()
                .left_0()
                .into_any_element(),
            );
        }
        if bottom && right {
            grips.push(
                corner(
                    "window.resize.br",
                    ResizeEdge::BottomRight,
                    CursorStyle::ResizeUpLeftDownRight,
                )
                .bottom_0()
                .right_0()
                .into_any_element(),
            );
        }
        div()
            .size_full()
            .relative()
            .flex()
            .child(tree)
            .children(grips)
            .into_any_element()
    }
}
