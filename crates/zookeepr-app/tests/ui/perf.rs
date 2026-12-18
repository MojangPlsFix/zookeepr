//! `perf` scenes available at M1.U0 (TEST-PLAN §3.7, §11): idle quiescence on fake time and the zero-window
//! tray-only state. The app's `AppTimers` and resource counters (AC-TRAY-01, M1.U23) extend these. A hidden
//! terminal's resources (AC-PERF-12, M5.T1) use the terminal view harness.

use std::{cell::Cell, rc::Rc, time::Duration};

use futures::{StreamExt as _, channel::mpsc};
use zookeepr_app::vm::keymap::Keymap;

use crate::harness::{Scenario, case, perf::IDLE_WINDOW_S, render::Shot};
use crate::term_view::Term;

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

/// The idle repaint audit (M5.U2, TEST-PLAN §3.7 "focused ticks only"): a focused c3-main with working agents, once
/// the palette slid in and out, the Zoom pill came and went, the panel slid shut and open, a list scrolled under
/// its scrollbar and the pointer crossed rows and tabs, requests no frame (the spinner turns on the GPU), and only
/// the Agents ages' minute tick fires, every 60 s, with one frame each (every age moves on a minute); nothing else
/// draws.
#[test]
fn perf_focused_idle_only_the_minute_tick_repaints() {
    use crate::harness::Backend;
    use crate::tree::root_of;

    case(
        "perf_focused_idle_only_the_minute_tick_repaints",
        None,
        "c3-main",
        "perf, interact",
        || {
            let mut d = Scenario::new("c3-main").backend(Backend::NoGpu).open();
            crate::stat::focus(&mut d);
            d.cx.update(|cx| zookeepr_app::ui::motion::set_test_slides(cx, true));
            let run = |d: &mut crate::harness::render::Driver, action: &str| {
                let root = root_of(d);
                let ran =
                    d.cx.update_window(d.window, |_, window, cx| {
                        root.update(cx, |r, cx| r.run_action(action, window, cx))
                    })
                    .expect("window open");
                assert!(ran, "{action} runs");
                d.cx.run_until_parked();
            };
            run(&mut d, "palette.open");
            d.advance(Duration::from_millis(100));
            d.keys("escape");
            d.keys("ctrl-=");
            d.keys("ctrl-0");
            run(&mut d, "sidebar.toggle");
            d.advance(Duration::from_millis(50));
            run(&mut d, "sidebar.toggle");
            d.advance(Duration::from_secs(1));
            d.wheel("panel.tree", -40.0);
            d.hover("panel.tree").hover("panel.agents").hover("tabs").hover("term");
            // Longer than any one-shot of the scene: the slides, the pill, the `ui.json` save debounce.
            d.advance(Duration::from_secs(30));
            assert!(d.window_active(), "the window keeps focus");

            assert_eq!(d.frame_requests(), 0, "animation frames requested while idle");
            d.app_draws();
            let start = d.cx.update(|cx| cx.background_executor().now());
            let mut fires = Vec::new();
            while fires.len() < 4 && d.advance_to_next_timer() {
                let at = d.cx.update(|cx| cx.background_executor().now()).duration_since(start);
                let draws = d.app_draws();
                assert_eq!(draws, 1, "frames at the timer at +{at:?}");
                assert_eq!(d.frame_requests(), 0, "a frame requested at +{at:?}");
                fires.push(at);
            }
            assert_eq!(fires.len(), 4, "the minute tick runs while focused: {fires:?}");
            assert!(fires[0] <= Duration::from_secs(60), "first tick at {:?}", fires[0]);
            for pair in fires.windows(2) {
                assert_eq!(pair[1] - pair[0], Duration::from_secs(60), "timer fires at {fires:?}");
            }
        },
    );
}

/// AC-BUD-02 (the release run counts a focused idle window's wakeups; on llvmpipe one frame wakes every rasterizer
/// thread): a minute tick that moves no drawn age redraws nothing. Past 3 h every age in c3-main reads in hours, so
/// of the next 60 ticks only those where an agent's hour turns redraw: once for each of WSL · Ubuntu's 5 agents
/// (their statuses changed at different minutes). A redraw is a notification of the lists' model, which is what
/// makes GPUI draw the window; window frames would also count the FakeCore's git refresh after the focus, which
/// lands at whatever fake time the test has reached.
#[test]
fn perf_focused_minute_tick_draws_only_when_an_age_moves() {
    use crate::harness::Backend;
    use crate::tree::root_of;

    case(
        "perf_focused_minute_tick_draws_only_when_an_age_moves",
        None,
        "c3-main",
        "perf",
        || {
            let mut d = Scenario::new("c3-main").backend(Backend::NoGpu).open();
            let model = {
                let root = root_of(&mut d);
                d.cx.update(|cx| root.read(cx).agents_model().clone())
            };
            let notified = Rc::new(Cell::new(0usize));
            let count = notified.clone();
            let _counting =
                d.cx.update(|cx| cx.observe(&model, move |_, _| count.set(count.get() + 1)));
            crate::stat::focus(&mut d);
            d.advance(Duration::from_secs(30));
            let now = |d: &mut crate::harness::render::Driver| d.cx.update(|cx| cx.background_executor().now());
            let (mut redraws, mut fires) = (Vec::new(), vec![now(&mut d)]);
            notified.set(0);
            while redraws.len() < 4 * 60 && d.advance_to_next_timer() {
                redraws.push(notified.replace(0));
                fires.push(now(&mut d));
            }
            assert_eq!(redraws.len(), 4 * 60, "the minute tick runs while focused");
            let gaps: Vec<Duration> = fires[1..].windows(2).map(|w| w[1] - w[0]).collect();
            assert!(
                gaps.iter().all(|&g| g == Duration::from_secs(60)),
                "only the minute tick fires: {gaps:?}"
            );
            assert!(
                redraws[..3].iter().all(|&n| n == 1),
                "minute ages move each tick: {redraws:?}"
            );
            let last_hour: Vec<usize> = redraws[3 * 60..].iter().copied().filter(|&n| n > 0).collect();
            assert_eq!(last_hour, [1; 5], "one redraw per agent whose hour turns: {redraws:?}");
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

/// AC-PERF-12: a tab hidden for more than 10 s (fake clock) frees its render state while it keeps parsing; shown
/// again, it paints the same screen as before it was hidden, its scrollback intact. A show within the 10 s keeps it,
/// and the next hide starts the 10 s over.
#[test]
fn ac_perf_12_a_tab_hidden_over_10_s_frees_its_render_state_and_comes_back_intact() {
    case(
        "ac_perf_12_a_tab_hidden_over_10_s_frees_its_render_state_and_comes_back_intact",
        Some("AC-PERF-12"),
        "term-view",
        "perf",
        || {
            let mut t = Term::open(1.0, (800.0, 200.0), Keymap::defaults(), true);
            let hidden = t.hidden.clone().expect("hidden");
            let set_visible = |t: &mut Term, visible: bool| {
                let hidden = hidden.clone();
                t.driver
                    .cx
                    .update(|cx| hidden.update(cx, |v, cx| v.set_visible(visible, cx)));
                t.driver.capture()
            };
            let state = |t: &mut Term| {
                let hidden = hidden.clone();
                t.driver.cx.update(|cx| {
                    let v = hidden.read(cx);
                    (v.holds_render(), v.paints(), v.text(1000).expect("text"))
                })
            };
            let history: String = (1..=300)
                .map(|n| format!("\x1b[3{}mline {n}\x1b[0m\r\n", n % 8))
                .collect();
            t.feed_to(1, history.as_bytes());
            t.feed_to(1, b"\x1b[1;35mshown before the hide\x1b[0m");
            let right = |shot: &Shot| {
                shot.image.as_ref().map(|image| {
                    let (w, h) = image.dimensions();
                    image::imageops::crop_imm(image, w / 2, 0, w / 2, h).to_image()
                })
            };
            let before_hide = right(&set_visible(&mut t, true));
            let (held, painted, text) = state(&mut t);
            assert!(held && painted > 0, "the shown tab paints");
            assert!(text.contains("line 1\n") && text.contains("line 300"), "{text}");

            // A show within the 10 s keeps the render state; the next hide starts them over.
            set_visible(&mut t, false);
            t.driver.advance(Duration::from_secs(9));
            set_visible(&mut t, true);
            set_visible(&mut t, false);
            t.driver.advance(Duration::from_secs(9));
            assert!(
                state(&mut t).0,
                "hidden 9 s since the last hide: the render state stays"
            );

            // Past 10 s it is freed, while the mirror keeps parsing.
            t.driver.advance(Duration::from_secs(2));
            let (held, paints, freed_text) = state(&mut t);
            assert!(!held, "hidden 11 s: the render state is freed");
            assert_eq!(freed_text, text, "the mirror keeps its screen and scrollback");

            // Shown again: a fresh render state paints the same screen, the scrollback is unchanged.
            let returned = right(&set_visible(&mut t, true));
            let (held, painted, returned_text) = state(&mut t);
            assert!(held, "shown, the tab builds a render state");
            assert!(painted > paints, "shown, the tab paints ({paints} → {painted})");
            assert_eq!(returned_text, text, "screen and scrollback intact");
            if let (Some(before), Some(after)) = (before_hide, returned) {
                assert!(
                    before == after,
                    "the returned tab paints the screen it showed before the hide"
                );
            }
        },
    );
}
