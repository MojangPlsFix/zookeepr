//! `zookeepr-app --smoke` (M5.B4, AC-BUILD-12): the release smoke test of the GUI.
//!
//! Opens the main window with its real options (title, `app_id`, decorations, opaque background) and the root view
//! showing the empty layout, waits until GPUI has drawn a frame, and exits 0. It reads no state, takes no
//! `app.lock`, starts no tray icon and connects to no core, so it runs on a clean machine without side effects.
//! No display server (Linux), a window that cannot open, embedded fonts that do not load, or no frame within
//! [`TIMEOUT`] exit 1. The success line names the display server GPUI connected to (X11 or Wayland on Linux).
#![expect(
    clippy::print_stderr,
    clippy::print_stdout,
    reason = "a command: its output is its result"
)]

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{App, AppContext as _};

use crate::ui::{fonts, root::RootView, window};
use crate::vm::ui_state::UiState;

/// The whole smoke run, software rendering on a cold runner included.
pub const TIMEOUT: Duration = Duration::from_secs(60);

/// Runs the smoke test; the process exit code.
pub fn run() -> i32 {
    let started = Instant::now();
    std::thread::spawn(|| {
        std::thread::sleep(TIMEOUT);
        eprintln!(
            "zookeepr-app: smoke FAILED: no frame drawn within {} s",
            TIMEOUT.as_secs()
        );
        std::process::exit(1);
    });
    let drawn = Rc::new(Cell::new(false));
    let done = drawn.clone();
    let compositor = Rc::new(Cell::new(""));
    let connected = compositor.clone();
    crate::ui::icons::application().run(move |cx: &mut App| {
        // Without DISPLAY or WAYLAND_DISPLAY, GPUI on Linux starts headless and a window would never open.
        connected.set(cx.compositor_name());
        if cx.compositor_name() == "headless" {
            eprintln!("zookeepr-app: smoke FAILED: no display server (set DISPLAY or WAYLAND_DISPLAY)");
            cx.quit();
            return;
        }
        if let Err(e) = fonts::register(cx) {
            eprintln!("zookeepr-app: smoke FAILED: embedded fonts: {e:#}");
            cx.quit();
            return;
        }
        let opened = cx.open_window(window::window_options(&UiState::default(), cx), move |window, cx| {
            // A next-frame callback runs as a frame starts: the second one runs once the first frame is drawn.
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |_, cx| {
                    done.set(true);
                    cx.quit();
                });
            });
            cx.new(|cx| {
                let mut root = RootView::new(UiState::default(), None, window, cx);
                root.show_layout(cx);
                root
            })
        });
        cx.spawn(async move |cx| {
            if let Err(e) = opened.await {
                eprintln!("zookeepr-app: smoke FAILED: cannot open the window: {e:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    if !drawn.get() {
        eprintln!("zookeepr-app: smoke FAILED: the app quit before a frame was drawn");
        return 1;
    }
    let on = match compositor.get() {
        "" => String::new(),
        name => format!(", {name}"),
    };
    println!(
        "zookeepr-app {}: smoke ok (first frame drawn in {} ms{on})",
        env!("CARGO_PKG_VERSION"),
        started.elapsed().as_millis()
    );
    0
}
