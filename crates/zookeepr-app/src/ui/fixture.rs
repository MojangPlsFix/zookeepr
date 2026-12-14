//! `zookeepr-app --fixture <scenario>` (ui/TEST-PLAN.md §10), `ui-test` builds only.
//!
//! Until the real window lands (M1.U3) the fixture root is a `#000` window (`colors.bg`, D27) so the harness
//! and the manual checklists have something to render. FakeCore and the fixture data join it with the app's
//! transport seam.

use gpui::{
    App, AppContext as _, Bounds, Context, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window,
    WindowBounds, WindowOptions, div, px, rgb, size,
};

use crate::ui::test_ids::ui_id;

/// `colors.bg` (D27 "true #000 everywhere").
const BG: u32 = 0x000000;

/// Default fixture window, logical px (docs/ui/FIXTURES.md: 1280×800 at scale 1 unless stated).
pub const WINDOW_W: f32 = 1280.0;
pub const WINDOW_H: f32 = 800.0;

/// The root view of a fixture window.
pub struct FixtureRoot {
    pub scenario: SharedString,
}

impl FixtureRoot {
    pub fn new(scenario: impl Into<SharedString>) -> Self {
        Self {
            scenario: scenario.into(),
        }
    }
}

impl Render for FixtureRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(BG))
            .child(ui_id(div().size_full(), "window.root"))
    }
}

/// Opens the fixture window on the real platform and runs until it is closed.
pub fn run(scenario: String) {
    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(WINDOW_W), px(WINDOW_H)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        let title: SharedString = format!("zookeepr · fixture {scenario}").into();
        cx.open_window(options, move |window, cx| {
            window.set_window_title(&title);
            cx.new(|_| FixtureRoot::new(scenario))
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
