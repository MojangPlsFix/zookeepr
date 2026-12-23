use std::{
    cell::Cell,
    sync::{
        Arc, LazyLock, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::Thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use gpui::FrameRequestSource;
use gpui_util::ResultExt;
use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{DWM_TIMING_INFO, DwmFlush, DwmGetCompositionTimingInfo},
    System::Performance::QueryPerformanceFrequency,
};

static QPC_TICKS_PER_SECOND: LazyLock<u64> = LazyLock::new(|| {
    let mut frequency = 0;
    // On systems that run Windows XP or later, the function will always succeed and
    // will thus never return zero.
    unsafe { QueryPerformanceFrequency(&mut frequency).unwrap() };
    frequency as u64
});

/// zookeepr patch: demand-driven frames. The vsync thread parks while no window wants a frame,
/// instead of invalidating every window on every vblank; [`FrameRequest::request`] wakes it.
#[derive(Default)]
pub(crate) struct FrameWake(Mutex<Option<Thread>>);

impl FrameWake {
    /// The current vsync thread (`None` while headless).
    pub(crate) fn set_thread(&self, thread: Option<Thread>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = thread;
    }

    pub(crate) fn wake(&self) {
        if let Some(thread) = &*self.0.lock().unwrap_or_else(PoisonError::into_inner) {
            thread.unpark();
        }
    }
}

/// zookeepr patch: one window's frame demand, shared with the vsync thread, which invalidates the
/// window at the next vblank once [`request`](Self::request)ed. GPUI asks through
/// `PlatformWindow::schedule_frame` and `frame_waker`; the platform asks wherever it relied on
/// the per-vblank invalidation (deferred draws, restore, resize, device recovery, touchpad).
pub(crate) struct FrameRequest {
    wanted: AtomicBool,
    wake: Arc<FrameWake>,
}

impl FrameRequest {
    pub(crate) fn new(wake: Arc<FrameWake>) -> Arc<Self> {
        Arc::new(Self {
            wanted: AtomicBool::new(false),
            wake,
        })
    }

    pub(crate) fn request(&self) {
        if !self.wanted.swap(true, Ordering::AcqRel) {
            self.wake.wake();
        }
    }

    pub(crate) fn is_wanted(&self) -> bool {
        self.wanted.load(Ordering::Acquire)
    }

    /// Consumes the request: true if the window asked for a frame since the last take.
    pub(crate) fn take(&self) -> bool {
        self.wanted.swap(false, Ordering::AcqRel)
    }
}

const VSYNC_INTERVAL_THRESHOLD: Duration = Duration::from_millis(1);
const DEFAULT_VSYNC_INTERVAL: Duration = Duration::from_micros(16_666); // ~60Hz

pub(crate) struct VSyncProvider {
    interval: Duration,
    f: Box<dyn Fn() -> bool>,
    /// zookeepr patch: `std::thread::sleep`, counted by the tests.
    sleep: Box<dyn Fn(Duration)>,
    /// zookeepr patch: when the last wait ended.
    last: Cell<Option<Instant>>,
}

impl VSyncProvider {
    pub(crate) fn new() -> Self {
        let interval = get_dwm_interval()
            .context("Failed to get DWM interval")
            .log_err()
            .unwrap_or(DEFAULT_VSYNC_INTERVAL);
        let f = Box::new(|| unsafe { DwmFlush().is_ok() });
        Self {
            interval,
            f,
            sleep: Box::new(std::thread::sleep),
            last: Cell::new(None),
        }
    }

    pub(crate) fn wait_for_vsync(&self) -> FrameRequestSource {
        let vsync_start = Instant::now();
        let wait_succeeded = (self.f)();
        let elapsed = vsync_start.elapsed();
        // DwmFlush and DCompositionWaitForCompositorClock returns very early
        // instead of waiting until vblank when the monitor goes to sleep or is
        // unplugged (nothing to present due to desktop occlusion). We use 1ms as
        // a threshold for the duration of the wait functions and fallback to
        // Sleep() if it returns before that. This could happen during normal
        // operation for the first call after the vsync thread becomes non-idle,
        // but it shouldn't happen often.
        //
        // zookeepr patch: it happens often here, since the thread parks between frames and a wait
        // starts at any point of the interval. An early return about an interval or more after the
        // last wait is therefore taken for a vblank. Only a sooner one sleeps, so a sleeping monitor
        // still gets no more than one frame per interval, however often the thread parks.
        let too_soon = || {
            self.last
                .get()
                .is_some_and(|last| last.elapsed() + VSYNC_INTERVAL_THRESHOLD < self.interval)
        };
        let source = if !wait_succeeded || (elapsed < VSYNC_INTERVAL_THRESHOLD && too_soon()) {
            log::trace!("VSyncProvider::wait_for_vsync() took less time than expected");
            (self.sleep)(self.interval);
            FrameRequestSource::LocalSchedule
        } else {
            FrameRequestSource::NativeCallback
        };
        self.last.set(Some(Instant::now()));
        source
    }
}

fn get_dwm_interval() -> Result<Duration> {
    let mut timing_info = DWM_TIMING_INFO {
        cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut timing_info) }?;
    let interval = retrieve_duration(timing_info.qpcRefreshPeriod, *QPC_TICKS_PER_SECOND);
    // Check for interval values that are impossibly low. A 29 microsecond
    // interval was seen (from a qpcRefreshPeriod of 60).
    if interval < VSYNC_INTERVAL_THRESHOLD {
        Ok(retrieve_duration(
            timing_info.rateRefresh.uiDenominator as u64,
            timing_info.rateRefresh.uiNumerator as u64,
        ))
    } else {
        Ok(interval)
    }
}

#[inline]
fn retrieve_duration(counts: u64, ticks_per_second: u64) -> Duration {
    let ticks_per_microsecond = ticks_per_second / 1_000_000;
    Duration::from_micros(counts / ticks_per_microsecond)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    /// zookeepr patch: a provider whose waits all return at once with `succeeded`, and how often it slept.
    fn early(interval: Duration, succeeded: bool) -> (VSyncProvider, Rc<Cell<usize>>) {
        let sleeps = Rc::new(Cell::new(0));
        let counted = sleeps.clone();
        let provider = VSyncProvider {
            interval,
            f: Box::new(move || succeeded),
            last: Cell::new(None),
            sleep: Box::new(move |_| counted.set(counted.get() + 1)),
        };
        (provider, sleeps)
    }

    /// zookeepr patch: a frame asked for after a pause is drawn at the vblank that comes at once.
    #[test]
    fn an_early_vblank_after_a_pause_is_not_slept_over() {
        let interval = Duration::from_millis(5);
        let (provider, sleeps) = early(interval, true);
        for _ in 0..5 {
            assert_eq!(
                provider.wait_for_vsync(),
                FrameRequestSource::NativeCallback
            );
            std::thread::sleep(interval);
        }
        assert_eq!(sleeps.get(), 0);
    }

    /// zookeepr patch: a sleeping monitor returns every wait at once; only the first can be a vblank.
    #[test]
    fn repeated_early_returns_sleep() {
        let (provider, sleeps) = early(Duration::from_secs(3600), true);
        provider.wait_for_vsync();
        let first = sleeps.get();
        for _ in 0..5 {
            assert_eq!(provider.wait_for_vsync(), FrameRequestSource::LocalSchedule);
        }
        assert_eq!(sleeps.get() - first, 5);
    }

    /// zookeepr patch: a failed wait is no vblank, whenever it comes.
    #[test]
    fn a_failed_wait_after_a_pause_sleeps() {
        let (provider, sleeps) = early(Duration::ZERO, false);
        assert_eq!(provider.wait_for_vsync(), FrameRequestSource::LocalSchedule);
        assert_eq!(sleeps.get(), 1);
    }

    #[test]
    fn successful_compositor_wait_reports_native_callback() {
        let provider = VSyncProvider {
            sleep: Box::new(std::thread::sleep),
            last: Cell::new(None),
            interval: Duration::ZERO,
            f: Box::new(|| {
                std::thread::sleep(VSYNC_INTERVAL_THRESHOLD * 2);
                true
            }),
        };

        assert_eq!(
            provider.wait_for_vsync(),
            FrameRequestSource::NativeCallback
        );
    }

    #[test]
    fn failed_compositor_wait_reports_local_schedule_even_after_threshold() {
        let provider = VSyncProvider {
            sleep: Box::new(std::thread::sleep),
            last: Cell::new(None),
            interval: Duration::ZERO,
            f: Box::new(|| {
                std::thread::sleep(VSYNC_INTERVAL_THRESHOLD * 2);
                false
            }),
        };

        assert_eq!(provider.wait_for_vsync(), FrameRequestSource::LocalSchedule);
    }
}
