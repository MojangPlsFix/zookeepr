//! The driven app's pointer: clicks and hovers at the middle of what is in sight of a `ui_id`, through the window's hit testing.
//!
//! The button is aimed at and pressed in one frame: no work of the app runs in between. A distro that listed its
//! projects between the two moved `Add project…` down, and the press landed on the line above it (E2E-18 on CI).

use gpui::{
    AnyWindowHandle, HeadlessAppContext, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformInput, Point,
};
use serde_json::Value;

use super::Driver;
use crate::ui::test_ids::{UiIdRecord, UiIds};

/// The `ui_id`s of a frame drawn now; `None` when the window is gone.
pub(super) fn drawn(cx: &mut HeadlessAppContext, window: AnyWindowHandle) -> Option<Vec<UiIdRecord>> {
    cx.update_window(window, |_, window, cx| {
        UiIds::clear(cx);
        window.refresh();
        window.draw(cx).clear(cx);
        UiIds::take(cx)
    })
    .ok()
}

fn send(cx: &mut HeadlessAppContext, window: AnyWindowHandle, event: PlatformInput) -> Result<(), String> {
    cx.update_window(window, |_, window, cx| {
        window.dispatch_event(event, cx);
    })
    .map_err(|e| format!("dispatch: {e:#}"))
}

/// Moves the pointer to the first visible `ui_id` of a frame drawn now, to the middle of what is in sight of it: a tab half
/// beyond the strip's end has its own middle under the `+`. Returns where that is.
fn aim(cx: &mut HeadlessAppContext, window: AnyWindowHandle, ui_id: &str) -> Result<Point<Pixels>, String> {
    let ids = drawn(cx, window).unwrap_or_default();
    let record = ids
        .iter()
        .find(|r| r.visible && r.id.as_ref() == ui_id)
        .ok_or_else(|| format!("no visible ui_id {ui_id:?}"))?;
    let position = record.seen.center();
    let over = ids.iter().find(|r| {
        let number = ui_id.starts_with("tabs.tab") && r.id.starts_with("tabs.more.");
        number && r.visible && r.bounds.contains(&position)
    });
    if let Some(over) = over {
        return Err(format!("{ui_id:?} lies under {:?}", over.id));
    }
    let to = MouseMoveEvent {
        position,
        ..Default::default()
    };
    send(cx, window, PlatformInput::MouseMove(to))?;
    Ok(position)
}

/// [`aim`], then the left button goes down in the frame it aimed at.
fn press(cx: &mut HeadlessAppContext, window: AnyWindowHandle, ui_id: &str) -> Result<Point<Pixels>, String> {
    let position = aim(cx, window, ui_id)?;
    let down = MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    send(cx, window, PlatformInput::MouseDown(down))?;
    Ok(position)
}

impl Driver {
    pub(super) fn click(&mut self, window: AnyWindowHandle, ui_id: &str) -> Result<Value, String> {
        let position = press(&mut self.cx, window, ui_id)?;
        // As under a finger, the app goes on between the press and the release.
        self.pump();
        let up = MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        };
        send(&mut self.cx, window, PlatformInput::MouseUp(up))?;
        self.pump();
        Ok(Value::Null)
    }

    pub(super) fn hover(&mut self, window: AnyWindowHandle, ui_id: &str) -> Result<Value, String> {
        aim(&mut self.cx, window, ui_id)?;
        self.pump();
        Ok(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{
        AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Task,
        Window, div, px,
    };

    use super::*;
    use crate::ui::test_ids::ui_id;
    use crate::vm::e2e_control::Backend;

    /// A button that a row above it moves down as soon as the app gets to run.
    struct Moving {
        row: bool,
        pressed: bool,
        _row: Task<()>,
    }

    impl Render for Moving {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let button = div()
                .id("button")
                .size(px(24.0))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.pressed = true));
            div()
                .size_full()
                .flex()
                .flex_col()
                .children(self.row.then(|| div().h(px(32.0)).flex_none()))
                .child(ui_id(button, "button"))
        }
    }

    #[test]
    fn a_press_lands_in_the_frame_it_was_aimed_at() {
        let mut cx = super::super::context(Backend::NoGpu);
        let window = cx
            .open_window(gpui::size(px(200.0), px(200.0)), |_, cx| {
                cx.new(|cx| Moving {
                    row: false,
                    pressed: false,
                    _row: cx.spawn(async |this, cx| {
                        let _ = this.update(cx, |this: &mut Moving, cx| {
                            this.row = true;
                            cx.notify();
                        });
                    }),
                })
            })
            .expect("a window");
        let state = |cx: &mut HeadlessAppContext| {
            window
                .update(cx, |view, _, _| (view.row, view.pressed))
                .expect("the window is open")
        };
        press(&mut cx, window.into(), "button").expect("drawn");
        assert_eq!(state(&mut cx), (false, true));
        cx.run_until_parked();
        assert_eq!(state(&mut cx), (true, true), "the row was about to come");
    }

    /// A strip that ends amid its button, with another one right behind it.
    struct Cut(Option<&'static str>);

    impl Render for Cut {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let button = |id: &'static str, cx: &mut Context<Self>| {
                let pressed = cx.listener(move |this: &mut Self, _: &MouseDownEvent, _, _| this.0 = Some(id));
                let button = div().id(id).flex_none().size(px(100.0));
                ui_id(button.on_mouse_down(MouseButton::Left, pressed), id)
            };
            let strip = div().flex().flex_none().w(px(30.0)).overflow_hidden();
            div()
                .flex()
                .child(strip.child(button("cut", cx)))
                .child(button("behind", cx))
        }
    }

    #[test]
    fn a_press_lands_on_what_is_in_sight() {
        let mut cx = super::super::context(Backend::NoGpu);
        let size = gpui::size(px(200.0), px(200.0));
        let window = cx.open_window(size, |_, cx| cx.new(|_| Cut(None))).expect("a window");
        for id in ["cut", "behind"] {
            press(&mut cx, window.into(), id).expect("drawn");
            let pressed = window.update(&mut cx, |view, _, _| view.0).expect("the window is open");
            assert_eq!(pressed, Some(id));
        }
    }
}
