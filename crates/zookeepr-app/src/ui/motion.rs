//! A running slide (`vm::motion`): its start on the app clock and the display's frames it asks for until it ends, as the
//! side panes (`root/panes.rs`) and the scrolling terminal do. Reduced motion (the OS setting or `ui.reduce_motion`) starts none, so the view draws its end
//! state at once. Overlays (the palette, the dialogs, the Edit modal, the Agents page) slide in when they open
//! and back out when they close ([`OverlaySlide`], [`Leaving`]).

use std::panic::Location;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, AnyView, App, Bounds, ContentMask, Element, ElementId, Entity, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, Render, Styled, Window, px,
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

/// Set by the UI harness: whether slides start.
#[cfg(feature = "ui-test")]
struct TestSlides(bool);

#[cfg(feature = "ui-test")]
impl gpui::Global for TestSlides {}

/// Under the UI harness: whether slides start (they do unless turned off here).
#[cfg(feature = "ui-test")]
pub fn set_test_slides(cx: &mut App, on: bool) {
    cx.set_global(TestSlides(on));
}

/// Whether something may move on the way to its end now.
pub fn moves(cx: &App) -> bool {
    #[cfg(feature = "ui-test")]
    if cx.try_global::<TestSlides>().is_some_and(|slides| !slides.0) {
        return false;
    }
    !reduced(cx)
}

pub struct Slide {
    zero: Instant,
    ms: u64,
}

impl Slide {
    /// Starts a slide of `ms`; `None` under reduced motion.
    pub fn start(ms: u64, cx: &App) -> Option<Self> {
        moves(cx).then(|| Self {
            zero: cx.background_executor().now(),
            ms,
        })
    }

    /// In every frame that draws it, before it is drawn: the display's next one follows until it ends. Read after that, the
    /// clock could have it ended where it was drawn on its way.
    pub fn follow(&self, window: &Window, cx: &App) {
        if self.elapsed(cx) < self.ms {
            window.request_animation_frame();
        }
    }

    /// What is left of `distance` px now.
    pub fn remaining(&self, distance: f32, cx: &App) -> f32 {
        motion::remaining(distance, self.elapsed(cx), self.ms)
    }

    /// How far `distance` px has been covered now (a box going back out).
    pub fn covered(&self, distance: f32, cx: &App) -> f32 {
        motion::covered(distance, self.elapsed(cx), self.ms)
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
/// ([`Leaving`]). While it slides out it is gone for input: no scrim, and its box is drawn [`Inert`], so the pointer
/// reaches the app under it at once.
#[derive(Default)]
pub struct OverlaySlide {
    slide: Option<Slide>,
    leaving: bool,
}

impl OverlaySlide {
    /// The overlay opened: it slides in.
    pub fn open(&mut self, cx: &App) {
        self.slide = Slide::start(motion::OPEN_SLIDE_MS, cx);
    }

    /// The overlay closed: it slides back out, until the returned instant; `None` under reduced motion (it goes at
    /// once).
    fn close(&mut self, cx: &App) -> Option<Instant> {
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

    /// The overlay's box (`relative`) at its slide's offset.
    pub fn place<E: Styled>(&self, boxed: E, window: &Window, cx: &App) -> E {
        // The host asks for the frames of one that leaves.
        if let Some(slide) = self.slide.as_ref().filter(|_| !self.leaving) {
            slide.follow(window, cx);
        }
        boxed.top(px(-self.offset(cx)))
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
        let ends = view.update(cx, |v, cx| {
            cx.notify();
            v.slides().close(cx)
        })?;
        Some(Self {
            view: view.into(),
            ends,
        })
    }

    /// The views of `leaving` still sliding out, paint-only ([`Inert`]); those whose slide ended are dropped. What is drawn
    /// here is looked at again in the display's next frame, whatever a clock says by then: one that had ended before its view
    /// was drawn would stay on the window.
    pub fn drawn(leaving: &mut Vec<Leaving>, window: &Window, cx: &App) -> Vec<Inert> {
        let now = cx.background_executor().now();
        leaving.retain(|l| now < l.ends);
        if !leaving.is_empty() {
            window.request_animation_frame();
        }
        leaving
            .iter()
            .map(|l| Inert(l.view.clone().into_any_element()))
            .collect()
    }
}

/// A subtree that paints and takes no pointer input: a closed overlay sliding out. Its hitboxes are inserted under
/// an empty content mask, so none is ever hit: the pointer, hover, cursor, tooltips and the wheel reach whatever
/// lies under it from the moment the close starts (DECISIONS 2026-12-17, "the leaving box takes no clicks"). Its
/// paint keeps the window's mask; its recorded ids read as not visible.
pub struct Inert(AnyElement);

impl Element for Inert {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let none = ContentMask {
            bounds: Bounds::default(),
        };
        window.with_content_mask(Some(none), |window| self.0.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.paint(window, cx);
    }
}

fn elapsed_ms(zero: Instant, now: Instant) -> u64 {
    u64::try_from(now.saturating_duration_since(zero).as_millis()).unwrap_or(u64::MAX)
}
