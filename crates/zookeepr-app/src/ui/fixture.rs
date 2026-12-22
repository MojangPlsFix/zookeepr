//! `zookeepr-app --fixture <scenario>` (ui/TEST-PLAN.md §10), `ui-test` builds only.
//!
//! Opens the app's root view in a 1280×800 window with nothing persisted. `s-first-frame` stays in the
//! pre-snapshot state (the all-`bg` first frame, AC-TOK-16); every other scenario shows the layout. FakeCore and
//! the fixture data join it with the app's transport seam.
#![expect(clippy::print_stderr, reason = "a development command, which keeps no log")]

use gpui::{App, AppContext as _, Bounds, SharedString, WindowBounds, WindowOptions, px, size};

use crate::ui::{fonts, root::RootView};
use crate::vm::ui_state::{DEFAULT_WINDOW, UiState};

/// The scenario captured before the first snapshot (docs/ui/FIXTURES.md).
pub const FIRST_FRAME: &str = "s-first-frame";

/// Opens the fixture window on the real platform and runs until it is closed.
pub fn run(scenario: String) {
    crate::ui::icons::application().run(move |cx: &mut App| {
        if let Err(e) = fonts::register(cx) {
            eprintln!("zookeepr-app: embedded fonts: {e:#}");
        }
        let bounds = Bounds::centered(None, size(px(DEFAULT_WINDOW.0), px(DEFAULT_WINDOW.1)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        let title: SharedString = format!("zookeepr · fixture {scenario}").into();
        let opened = cx.open_window(options, move |window, cx| {
            window.set_window_title(&title);
            cx.new(|cx| {
                let mut root = RootView::new(UiState::default(), None, window, cx);
                if scenario != FIRST_FRAME {
                    root.show_layout(cx);
                }
                root
            })
        });
        cx.spawn(async move |cx| {
            if let Err(e) = opened.await {
                eprintln!("zookeepr-app: cannot open the fixture window: {e:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });
}
