//! A click lands on what was pressed. GPUI drops a click whose element is no longer under the pointer at the release,
//! so a row that appears by itself between the two (a distro connects, an agent asks) would lose it. While the left
//! button is down on the chrome, what changes the window on its own waits in [`released`]; it shows at the release, once
//! the click is handled. A drag, a long press and a press in a terminal hold nothing back.

use std::future::poll_fn;
use std::task::{Poll, Waker};
use std::time::Duration;

use gpui::{
    App, AsyncApp, DispatchPhase, Global, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Styled as _, Task, canvas,
};

use crate::vm::press::{LIMIT_MS, may_click};

struct Press {
    at: Point<Pixels>,
    /// Ends the press at [`LIMIT_MS`], also when its release never reaches the window.
    _limit: Task<()>,
}

#[derive(Default)]
struct Presses {
    held: Option<Press>,
    waiting: Vec<Waker>,
}

impl Global for Presses {}

fn begin(at: Point<Pixels>, cx: &mut App) {
    let limit = cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(LIMIT_MS)).await;
        cx.update(end);
    });
    cx.default_global::<Presses>().held = Some(Press { at, _limit: limit });
}

fn moved(event: &MouseMoveEvent, cx: &mut App) {
    let Some(at) = cx.try_global::<Presses>().and_then(|p| p.held.as_ref()).map(|p| p.at) else {
        return;
    };
    let xy = |at: Point<Pixels>| (f32::from(at.x), f32::from(at.y));
    if event.pressed_button != Some(MouseButton::Left) || !may_click(xy(at), xy(event.position)) {
        end(cx);
    }
}

/// The press is over, or was none on a control: what waits goes on after the event being handled.
pub fn end(cx: &mut App) {
    if cx.try_global::<Presses>().is_none_or(|p| p.held.is_none()) {
        return;
    }
    let presses = cx.global_mut::<Presses>();
    presses.held = None;
    presses.waiting.drain(..).for_each(Waker::wake);
}

/// The text of the field with the keyboard changes by him, and no key tells: an input method writes, or a chord of the field
/// itself pastes, cuts or deletes.
#[derive(Default)]
pub struct Composed;

impl Global for Composed {}

/// Tells who observes [`Composed`] so.
pub fn composed(cx: &mut App) {
    cx.set_global(Composed);
}

/// Resolves while no press is held: at once, or at its end. For a task about to change the window by itself.
pub async fn released(cx: &AsyncApp) {
    poll_fn(|task| {
        if cx.try_read_global::<Presses, _>(|p, _| p.held.is_some()) != Some(true) {
            return Poll::Ready(());
        }
        cx.update(|cx| cx.global_mut::<Presses>().waiting.push(task.waker().clone()));
        Poll::Pending
    })
    .await;
}

/// Follows the left button all over the window, under overlays too. The root's first child, so it hears every event
/// before a control that stops it.
pub fn watch() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, (), window, _| {
            window.on_mouse_event(|event: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    begin(event.position, cx);
                }
            });
            window.on_mouse_event(|event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    moved(event, cx);
                }
            });
            window.on_mouse_event(|event: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    end(cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
}
