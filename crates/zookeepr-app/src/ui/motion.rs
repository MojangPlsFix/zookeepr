//! A running slide (`vm::motion`): its start on the app clock and the timer that repaints its view once per frame
//! until it ends. Reduced motion (the OS setting or `ui.reduce_motion`) starts none, so the view draws its end
//! state at once.

use std::time::{Duration, Instant};

use gpui::{App, Context, Global, Task};

use crate::{
    ui::window::AppConfig,
    vm::{motion, status as status_vm},
};

/// Whether motion is reduced: the OS setting or `ui.reduce_motion` (`motion.reduce_motion_sources`).
pub fn reduced(cx: &App) -> bool {
    let config = cx
        .try_global::<AppConfig>()
        .is_some_and(|c| c.config().ui.reduce_motion);
    status_vm::reduce_motion(cx.reduce_motion(), config)
}

/// Set by the UI harness: slides start only in the tests that ask for them, so every other capture right after
/// an open or a toggle reads the end state.
struct NoSlides;

impl Global for NoSlides {}

/// Under the UI harness: whether slides start (they do unless turned off here).
#[cfg(feature = "ui-test")]
pub fn set_test_slides(cx: &mut App, on: bool) {
    if on {
        cx.remove_global::<NoSlides>();
    } else {
        cx.set_global(NoSlides);
    }
}

pub struct Slide {
    zero: Instant,
    ms: u64,
    _frames: Task<()>,
}

impl Slide {
    /// Starts a slide of `ms` that repaints the view each frame until it ends; `None` under reduced motion.
    pub fn start<V: 'static>(ms: u64, cx: &mut Context<V>) -> Option<Self> {
        if reduced(cx) || cx.has_global::<NoSlides>() {
            return None;
        }
        let executor = cx.background_executor().clone();
        let zero = executor.now();
        let frames = cx.spawn(async move |this, cx| {
            while let Some(wait) = motion::next_frame_in(elapsed_ms(zero, executor.now()), ms) {
                executor.timer(Duration::from_millis(wait)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        Some(Self {
            zero,
            ms,
            _frames: frames,
        })
    }

    /// What is left of `distance` px now.
    pub fn remaining(&self, distance: f32, cx: &App) -> f32 {
        motion::remaining(distance, self.elapsed(cx), self.ms)
    }

    /// Whether the slide is still under way.
    pub fn running(&self, cx: &App) -> bool {
        self.elapsed(cx) < self.ms
    }

    fn elapsed(&self, cx: &App) -> u64 {
        elapsed_ms(self.zero, cx.background_executor().now())
    }
}

/// The open slide's offset of an overlay box: how far above its place it is drawn (0 without a slide).
pub fn open_offset(slide: Option<&Slide>, cx: &App) -> f32 {
    slide.map_or(0.0, |s| s.remaining(motion::OPEN_SLIDE_PX, cx))
}

fn elapsed_ms(zero: Instant, now: Instant) -> u64 {
    u64::try_from(now.saturating_duration_since(zero).as_millis()).unwrap_or(u64::MAX)
}
