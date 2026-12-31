//! A click lands on what was pressed. GPUI drops a click whose element is no longer under the pointer at the release,
//! so a row that appears by itself between the two (a distro connects, an agent asks) would lose it. While the left
//! button is down on the chrome, what changes the window on its own waits in [`released`]; it shows at the release, once
//! the click is handled. A drag, a long press and a press in a terminal hold nothing back.
//!
//! Likewise the second press of a double click belongs to what the first one was on: another row that has come under the
//! pointer by then does not get it ([`means`]).

use std::future::poll_fn;
use std::task::{Poll, Waker};
use std::time::Duration;

use gpui::{
    App, AsyncApp, DispatchPhase, FocusHandle, Global, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, SharedString, Styled as _, Task, canvas,
};

use crate::vm::palette::Mode;
use crate::vm::press::{LIMIT_MS, may_click};

struct Press {
    at: Point<Pixels>,
    /// Ends the press at [`LIMIT_MS`], also when its release never reaches the window.
    _limit: Task<()>,
}

/// What is open over the window: by its focus, with the step of the palette.
pub type Over = Option<(FocusHandle, Option<Mode>)>;

#[derive(Default)]
struct Presses {
    held: Option<Press>,
    waiting: Vec<Waker>,
    /// What the first press of a double click was on, as that says it: a button, and the row it is in.
    first: Vec<SharedString>,
    /// What was open over the window then.
    over: Over,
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

/// Whether a press is the second one of a double click. The third begins anew.
pub fn is_second(clicks: usize) -> bool {
    clicks > 0 && clicks.is_multiple_of(2)
}

/// Whether the press number `clicks` at one place is for `id`, which is there now: a second one is only where the first one
/// was. Asked by whatever can come under a pointer that stands still: the rows of a list, the crosses of the tabs.
pub fn means(id: &str, clicks: usize, cx: &mut App) -> bool {
    let first = &mut cx.default_global::<Presses>().first;
    if is_second(clicks) {
        return first.iter().any(|known| known == id);
    }
    first.push(SharedString::from(id.to_owned()));
    true
}

/// The left button went down with `over` open over the window. False for the second press of a double click when the first one
/// opened, closed or replaced that: what is there now was not there to be pressed.
pub fn went_down(clicks: usize, over: Over, cx: &mut App) -> bool {
    let presses = cx.default_global::<Presses>();
    if is_second(clicks) {
        return presses.over == over;
    }
    presses.first.clear();
    presses.over = over;
    true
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
/// before a control that stops it. `over` tells what is open over the window.
pub fn watch(over: impl Fn(&App) -> Over + 'static) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, (), window, _| {
            window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    let over = over(cx);
                    if went_down(event.click_count, over, cx) {
                        begin(event.position, cx);
                    } else {
                        cx.stop_propagation();
                    }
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
