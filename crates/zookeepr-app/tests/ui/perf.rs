//! `perf` scenes available at M1.U0 (TEST-PLAN §3.7, §11): idle quiescence on fake time and the zero-window
//! tray-only state. The app's `AppTimers` and resource counters (AC-TRAY-01, M1.U23) extend these.

use std::{cell::Cell, rc::Rc};

use futures::{StreamExt as _, channel::mpsc};

use crate::harness::{Scenario, case, perf::IDLE_WINDOW_S};

#[test]
fn ac_perf_01_idle_unfocused_arms_no_timers_or_frames() {
    case(
        "ac_perf_01_idle_unfocused_arms_no_timers_or_frames",
        Some("AC-PERF-01"),
        "s-unfocused",
        "perf",
        || {
            let mut driver = Scenario::new("s-unfocused").open();
            assert!(!driver.window_active(), "s-unfocused needs an unfocused window");
            driver.capture();
            driver.assert_idle_quiescent(60);
        },
    );
}

/// Harness part of AC-PERF-05: renders and timers. App-initiated transport writes join with the app's
/// `CoreTransport` seam; the real wakeup count is the release `bench` (AC-BUD-02).
#[test]
fn ac_perf_05_idle_180s_fake_time_no_renders() {
    case(
        "ac_perf_05_idle_180s_fake_time_no_renders",
        Some("AC-PERF-05"),
        "s-unfocused",
        "perf",
        || {
            let mut driver = Scenario::new("s-unfocused").open();
            driver.capture();
            driver.assert_idle_quiescent(IDLE_WINDOW_S);
        },
    );
}

#[test]
fn perf_app_fixture_idle_quiescent() {
    case("perf_app_fixture_idle_quiescent", None, "s-first-frame", "perf", || {
        let mut driver = Scenario::new("s-first-frame").open();
        driver.capture();
        driver.assert_idle_quiescent(60);
    });
}

#[test]
fn perf_tray_only_zero_windows_and_events_still_flow() {
    case(
        "perf_tray_only_zero_windows_and_events_still_flow",
        None,
        "s-tray-only",
        "perf, interact",
        || {
            let mut driver = Scenario::new("s-tray-only")
                .step("close window", |d| d.close_window())
                .open();
            assert_eq!(driver.perf().windows, 0, "the window must be gone after the close step");

            // A real OS thread stands in for a `core connect` reader (docs/spikes/b-gpui.md §5); a foreground task
            // receives while no window exists.
            let (tx, mut rx) = mpsc::unbounded::<u32>();
            let received = Rc::new(Cell::new(0u32));
            let sink = received.clone();
            driver
                .cx
                .foreground_executor()
                .spawn(async move {
                    while let Some(n) = rx.next().await {
                        sink.set(sink.get() + n);
                    }
                })
                .detach();
            let sender = std::thread::spawn(move || {
                for n in [1, 2, 4] {
                    tx.unbounded_send(n).expect("receiver alive");
                }
            });
            sender.join().expect("sender thread");
            driver.cx.run_until_parked();
            assert_eq!(received.get(), 7, "events sent after the window closed must arrive");
            assert_eq!(driver.window_count(), 0);
            driver.assert_idle_quiescent(60);
        },
    );
}
