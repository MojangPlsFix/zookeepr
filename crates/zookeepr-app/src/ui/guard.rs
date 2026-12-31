//! A file on the page is anybody's: what its text does to the code that lays it out or draws it is no end of the app. The page
//! calls that code through [`caught`]; whatever is on the way there and has to be put in order again goes on with the panic
//! ([`masked`], [`held`]), as GPUI does neither. What reads or draws a file on another thread is started with [`aside`]: a panic
//! there would end the app, on Windows from within a callback of the system.

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use gpui::{App, BackgroundExecutor, Bounds, ContentMask, Context, Entity, Pixels, Task, Window};

/// What `act` gives; `None` when it panicked, which the log has then.
pub fn caught<R>(act: impl FnOnce() -> R) -> Option<R> {
    catch_unwind(AssertUnwindSafe(act)).ok()
}

/// What `read` makes of a file, on a background thread; `None` when it panicked, which the log has then. `what` it makes is for
/// the UI harness, which has it break ([`fault`]).
pub fn aside<R: Send + 'static>(
    executor: &BackgroundExecutor,
    what: &'static str,
    read: impl FnOnce() -> R + Send + 'static,
) -> Task<Option<R>> {
    executor.spawn(async move {
        caught(|| {
            #[cfg(feature = "ui-test")]
            fault::strike(what);
            #[cfg(not(feature = "ui-test"))]
            let _ = what;
            read()
        })
    })
}

/// A reader that fails, for the UI harness, whose background threads are the test's own.
#[cfg(feature = "ui-test")]
pub mod fault {
    use std::cell::Cell;

    thread_local! {
        static BREAKS: Cell<Option<&'static str>> = const { Cell::new(None) };
        static BROKE: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn strike(what: &str) {
        if BREAKS.get() == Some(what) {
            BROKE.set(true);
            panic!("asked for by the test");
        }
    }

    /// Whether one broke since the last call.
    pub fn broke() -> bool {
        BROKE.take()
    }

    /// What [`super::aside`] makes breaks from now on.
    pub fn set(what: Option<&'static str>) {
        BREAKS.set(what);
    }
}

/// Paints with `paint` what of it is in `bounds`. The mask would stay over the whole window after a panic.
pub fn masked(bounds: Bounds<Pixels>, window: &mut Window, paint: impl FnOnce(&mut Window)) {
    let mask = Some(ContentMask { bounds });
    let painted = window.with_content_mask(mask, |window| catch_unwind(AssertUnwindSafe(|| paint(window))));
    painted.unwrap_or_else(|panic| resume_unwind(panic));
}

/// Changes `entity` with `act`. It would be gone after a panic.
pub fn held<T: 'static, R>(entity: &Entity<T>, cx: &mut App, act: impl FnOnce(&mut T, &mut Context<T>) -> R) -> R {
    let done = entity.update(cx, |of, cx| catch_unwind(AssertUnwindSafe(|| act(of, cx))));
    done.unwrap_or_else(|panic| resume_unwind(panic))
}

/// What marking the text of a file costs, counted in glyphs, rows and boxes gone through, for the UI harness: a file that holds
/// up the window is told by it on every machine.
#[cfg(feature = "ui-test")]
pub mod work {
    use std::cell::Cell;

    thread_local!(static DONE: Cell<usize> = const { Cell::new(0) });

    pub(in crate::ui) fn add(some: usize) {
        DONE.set(DONE.get() + some);
    }

    /// That since the last call.
    pub fn take() -> usize {
        DONE.take()
    }
}
