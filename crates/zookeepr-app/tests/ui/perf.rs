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

/// AC-PERF-08 (`s-hover-row`): pointer moves inside one tree row repaint nothing; crossing into the next row
/// repaints once. A repaint is a notification of the tree view (or the root), which is what makes GPUI redraw.
#[test]
fn ac_perf_08_hover_repaints_only_when_the_row_changes() {
    use gpui::{MouseMoveEvent, PlatformInput, Point, px};

    use crate::harness::{Backend, render::Driver};
    use crate::tree::{W_FIX, W_LOGIN, c3_app, row};

    fn move_to(driver: &mut Driver, (x, y): (f32, f32)) {
        let event = PlatformInput::MouseMove(MouseMoveEvent {
            position: Point { x: px(x), y: px(y) },
            ..Default::default()
        });
        driver
            .cx
            .update_window(driver.window, |_, window, cx| window.dispatch_event(event, cx))
            .expect("window open");
        driver.frame();
    }

    case(
        "ac_perf_08_hover_repaints_only_when_the_row_changes",
        Some("AC-PERF-08"),
        "s-hover-row",
        "perf",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-perf-08");
            let shot = app.driver.capture();
            let (fix, next) = (shot.bounds_of(&row(W_FIX)), shot.bounds_of(&row(W_LOGIN)));
            assert_eq!(next.y, fix.bottom(), "login-fix sits right below fix-pty");
            let projects = app.root.read_with(&app.driver.cx, |root, _| root.projects().clone());
            let repaints = Rc::new(Cell::new(0u32));
            let sink = repaints.clone();
            app.driver.cx.update(|cx| {
                cx.observe(&projects, move |_, _| sink.set(sink.get() + 1)).detach();
            });
            let hovered = |app: &crate::panel::App| {
                app.root.read_with(&app.driver.cx, |root, cx| {
                    root.projects().read(cx).tree().hovered().map(|k| k.ui_key())
                })
            };
            let cy = fix.center().1;
            move_to(&mut app.driver, (fix.x + 30.0, cy));
            assert_eq!(hovered(&app).as_deref(), Some(W_FIX));
            let (tree0, root0) = (repaints.get(), app.driver.perf().root_notifies);
            // Within the row: across the name, the counters and the row actions, up and down inside its height.
            for p in [
                (fix.x + 60.0, cy),
                (fix.x + 120.0, fix.y + 2.0),
                (fix.right() - 30.0, fix.bottom() - 2.0),
                (fix.right() - 8.0, cy),
                (fix.x + 4.0, cy),
            ] {
                move_to(&mut app.driver, p);
                assert_eq!(repaints.get(), tree0, "a move to {p:?} inside the row repainted");
            }
            assert_eq!(app.driver.perf().root_notifies, root0);
            assert_eq!(hovered(&app).as_deref(), Some(W_FIX));
            // Into the next row: exactly one.
            move_to(&mut app.driver, (next.x + 60.0, next.center().1));
            assert_eq!(hovered(&app).as_deref(), Some(W_LOGIN));
            assert_eq!(repaints.get(), tree0 + 1, "crossing into the next row repaints once");
            assert_eq!(app.driver.perf().root_notifies, root0, "the root is not repainted");
            move_to(&mut app.driver, (next.x + 90.0, next.center().1 + 3.0));
            assert_eq!(repaints.get(), tree0 + 1);
        },
    );
}
