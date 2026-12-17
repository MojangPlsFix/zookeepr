//! A running slide (`vm::motion`): its start on the app clock and the timer that repaints its view once per frame
//! until it ends. Reduced motion (the OS setting or `ui.reduce_motion`) starts none, so the view draws its end
//! state at once. Overlays (the palette, the dialogs, the Edit modal, the Agent skills page) slide in when they open
//! and back out when they close ([`OverlaySlide`], [`Leaving`]).

use std::time::{Duration, Instant};

use gpui::{
    AnyView, App, Context, Entity, Global, InteractiveElement as _, ParentElement, Render, Styled, Task, div, px,
};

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

    /// How far `distance` px has been covered now (a box going back out).
    pub fn covered(&self, distance: f32, cx: &App) -> f32 {
        motion::covered(distance, self.elapsed(cx), self.ms)
    }

    /// Whether the slide is still under way.
    pub fn running(&self, cx: &App) -> bool {
        self.elapsed(cx) < self.ms
    }

    /// When it ends on the app clock.
    pub fn ends(&self) -> Instant {
        self.zero + Duration::from_millis(self.ms)
    }

    fn elapsed(&self, cx: &App) -> u64 {
        elapsed_ms(self.zero, cx.background_executor().now())
    }
}

/// The open slide's offset of a box: how far above its place it is drawn (0 without a slide).
pub fn open_offset(slide: Option<&Slide>, cx: &App) -> f32 {
    slide.map_or(0.0, |s| s.remaining(motion::OPEN_SLIDE_PX, cx))
}

/// An overlay's slides: in from `motion.open_slide_px` above over `motion.open_slide_ms` when it opens, and back up
/// that far over `motion.close_slide_ms` once it closed (user 2026-12-17), drawn by its host meanwhile
/// ([`Leaving`]). While it slides out it is gone for input: no scrim (the app under it takes the pointer at once),
/// and a cover over its box keeps the pointer from its controls.
#[derive(Default)]
pub struct OverlaySlide {
    slide: Option<Slide>,
    leaving: bool,
}

impl OverlaySlide {
    /// The overlay opened: it slides in.
    pub fn open<V: 'static>(&mut self, cx: &mut Context<V>) {
        self.slide = Slide::start(motion::OPEN_SLIDE_MS, cx);
    }

    /// The overlay closed: it slides back out, until the returned instant; `None` under reduced motion (it goes at
    /// once).
    fn close<V: 'static>(&mut self, cx: &mut Context<V>) -> Option<Instant> {
        self.slide = Slide::start(motion::CLOSE_SLIDE_MS, cx);
        self.leaving = self.slide.is_some();
        self.slide.as_ref().map(Slide::ends)
    }

    /// How far above its place the box is drawn now.
    fn offset(&self, cx: &App) -> f32 {
        match &self.slide {
            None => 0.0,
            Some(slide) if self.leaving => slide.covered(motion::OPEN_SLIDE_PX, cx),
            Some(slide) => open_offset(Some(slide), cx),
        }
    }

    /// The overlay's box (`relative`, its children added) at its slide's offset, covered while it slides out.
    pub fn place<E: Styled + ParentElement>(&self, boxed: E, cx: &App) -> E {
        let boxed = boxed.top(px(-self.offset(cx)));
        if self.leaving {
            boxed.child(div().absolute().inset_0().occlude())
        } else {
            boxed
        }
    }

    /// The overlay's scrim, except while it slides out.
    pub fn scrim<E>(&self, scrim: E) -> Option<E> {
        (!self.leaving).then_some(scrim)
    }
}

/// An overlay view with an [`OverlaySlide`].
pub trait Slides: Render {
    fn slides(&mut self) -> &mut OverlaySlide;
}

/// A closed overlay sliding out: its host draws it, under any open overlay, until the slide ends.
pub struct Leaving {
    view: AnyView,
    ends: Instant,
}

impl Leaving {
    /// `view` closed: it slides out; `None` under reduced motion, when it goes at once.
    pub fn start<V: Slides>(view: Entity<V>, cx: &mut App) -> Option<Self> {
        let ends = view.update(cx, |v, cx| v.slides().close(cx))?;
        Some(Self {
            view: view.into(),
            ends,
        })
    }

    /// The views of `leaving` still sliding out; those whose slide ended are dropped.
    pub fn drawn(leaving: &mut Vec<Leaving>, cx: &App) -> Vec<AnyView> {
        let now = cx.background_executor().now();
        leaving.retain(|l| now < l.ends);
        leaving.iter().map(|l| l.view.clone()).collect()
    }
}

fn elapsed_ms(zero: Instant, now: Instant) -> u64 {
    u64::try_from(now.saturating_duration_since(zero).as_millis()).unwrap_or(u64::MAX)
}
