//! The `perf` method (TEST-PLAN §3.7): counts on fake time only, never wall time.
//!
//! Counters available now: root-view notifications, armed timers on the test scheduler and open windows. The
//! app's `AppTimers` per-purpose counts and resource counters (seam 9) join when the app grows them.

use std::time::Duration;

use zookeepr_app::ui::{motion, test_ids::UiIds};

use super::{render::Driver, spec::Spec};

/// A snapshot of the counters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerfCounters {
    pub root_notifies: u64,
    pub windows: usize,
}

/// Fake time of the AC-PERF-05 harness part.
pub const IDLE_WINDOW_S: u64 = 180;

impl Driver {
    pub fn perf(&mut self) -> PerfCounters {
        PerfCounters {
            root_notifies: self.root_notifies.get(),
            windows: self.window_count(),
        }
    }

    /// Animation frames requested since the last frame (`Window::request_animation_frame` and other
    /// `on_next_frame` callbacks); delivering them is the test platform's stand-in for the next vsync.
    pub fn frame_requests(&mut self) -> usize {
        self.cx
            .update_window(self.window, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap_or(0)
    }

    /// From here on a test looks at what moves frame by frame, or nothing moves at all. Every other test has motion on, as
    /// users do: a key goes to the window as it is just then, and a frame it looks at shows what has come to rest.
    pub fn slides(&mut self, on: bool) {
        self.by_frame = true;
        self.cx.update(|cx| motion::set_test_slides(cx, on));
    }

    /// What moves comes to rest, unless the test looks at each frame.
    pub(super) fn rest(&mut self) {
        self.cx.run_until_parked();
        if !self.by_frame && self.frame_requests() > 0 {
            self.deliver_frames();
        }
    }

    /// Delivers the display's frames, 60 a second, as long as the app asks for one: what moves has come to rest then.
    pub fn deliver_frames(&mut self) {
        for _ in 0..100 {
            self.advance(Duration::from_micros(16_667));
            if self.frame_requests() == 0 {
                return;
            }
        }
        panic!("{}: it asks for frames for ever", self.scenario);
    }

    /// Frames the app drew on its own since the last call or capture: the test platform draws a dirty window once
    /// its effects settle, as a platform redraws an invalidated one, and every frame records `window.root` once.
    pub fn app_draws(&mut self) -> usize {
        self.cx.update(|cx| {
            let frames = UiIds::take(cx)
                .iter()
                .filter(|r| r.id.as_ref() == "window.root")
                .count();
            UiIds::clear(cx);
            frames
        })
    }

    /// Whether the scenario window has OS focus.
    pub fn window_active(&mut self) -> bool {
        self.cx
            .update_window(self.window, |_, window, _| window.is_window_active())
            .unwrap_or(false)
    }

    /// `idle_quiescent`: after `run_until_parked`, no timer is armed (`limits.idle_app_timers`), no animation
    /// frame is requested, and `secs` of fake time produce no root-view notification.
    pub fn assert_idle_quiescent(&mut self, secs: u64) {
        self.cx.run_until_parked();
        if self.window_count() > 0 {
            let frames = self.frame_requests();
            assert_eq!(
                frames, 0,
                "{}: {frames} animation frame(s) requested while idle",
                self.scenario
            );
        }
        let allowed = Spec::get().limits.idle_app_timers;
        let mut armed = 0;
        while self.advance_to_next_timer() {
            armed += 1;
            assert!(
                armed <= allowed,
                "{}: more than {allowed} timer(s) armed while idle",
                self.scenario
            );
        }
        let before = self.root_notifies.get();
        self.advance(Duration::from_secs(secs));
        let notifies = self.root_notifies.get() - before;
        assert_eq!(
            notifies, 0,
            "{}: {notifies} root notifications over {secs} s of idle fake time",
            self.scenario
        );
    }
}
