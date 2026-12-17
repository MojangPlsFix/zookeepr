//! The strip's keyboard (AC-A11Y-04, FIXTURES §7.2.1) with the caption buttons Linux CSD draws: the tabs are one
//! Tab stop entered at the active tab, ←/→/`Home`/`End` move the focus along the strip without activating, `Enter`
//! activates, and Tab goes on to `+`, min, max and close, each with its 1 px ring. (The root walk on the test
//! platform has server decorations, so it never reaches the caption buttons: `a11y/walk.rs`.)

use zookeepr_app::ui::tabs::TabsEvent;

use super::{Opened, c3_main, open, token};
use crate::harness::case;

impl Opened {
    /// `Tab` / `Shift+Tab` as the root runs them outside the terminal (`window.focus_next/prev`).
    pub(super) fn walk(&mut self, forward: bool) -> Option<String> {
        self.driver
            .cx
            .update_window(self.driver.window, |_, window, cx| {
                if forward {
                    window.focus_next(cx)
                } else {
                    window.focus_prev(cx)
                }
            })
            .unwrap_or_else(|e| panic!("focus: {e:#}"));
        self.focused()
    }

    pub(super) fn focused(&mut self) -> Option<String> {
        self.driver.capture().focus().map(str::to_owned)
    }
}

#[test]
fn strip_keys_rove_the_tabs_then_walk_the_buttons() {
    case(
        "strip_keys_rove_the_tabs_then_walk_the_buttons",
        Some("AC-A11Y-04"),
        "s-keyboard-walk",
        "interact, probe",
        || {
            let mut opened = open("c3-main", c3_main());
            assert_eq!(
                opened.walk(true).as_deref(),
                Some("tabs.tab:t_update_ui_plan"),
                "entered at the active tab"
            );
            opened.driver.keys("right");
            assert_eq!(opened.focused().as_deref(), Some("tabs.tab:t_zsh"));
            opened.driver.keys("end");
            assert_eq!(opened.focused().as_deref(), Some("tabs.tab:t_nvim"));
            opened.driver.keys("right");
            assert_eq!(
                opened.focused().as_deref(),
                Some("tabs.tab:t_nvim"),
                "no wrap at the end"
            );
            opened.driver.keys("home");
            assert_eq!(opened.focused().as_deref(), Some("tabs.tab:t_update_ui_plan"));
            opened.driver.keys("right");
            assert!(opened.take_events().is_empty(), "arrows move the focus only");
            opened.driver.keys("enter");
            assert_eq!(opened.take_events(), [TabsEvent::Activate("t_zsh".into())]);
            // One stop for the tabs: Tab leaves them from zsh; with no tab focused the stop is the active tab again.
            let order: Vec<Option<String>> = (0..5).map(|_| opened.walk(true)).collect();
            assert_eq!(
                order,
                [
                    "tabs.add",
                    "tabs.ctl:min",
                    "tabs.ctl:max",
                    "tabs.ctl:close",
                    "tabs.tab:t_update_ui_plan"
                ]
                .map(|id| Some(id.to_owned()))
            );
            for _ in 0..4 {
                opened.walk(true);
            }
            assert_eq!(opened.focused().as_deref(), Some("tabs.ctl:close"));
            // The ring: a 1 px `muted` loop that ends above the strip's bottom hairline.
            let shot = opened.driver.capture();
            if shot.backend.has_pixels() {
                let b = shot.bounds_of("tabs.ctl:close");
                let muted = token("muted");
                for (x, y) in [
                    (b.x + 0.5, b.center().1),
                    (b.right() - 0.5, b.center().1),
                    (b.center().0, b.y + 0.5),
                    (b.center().0, b.bottom() - 1.5),
                ] {
                    let (dx, dy) = shot.device_point((x, y));
                    assert_eq!(shot.pixel(dx, dy), muted, "ring pixel at ({x}, {y})");
                }
                let (dx, dy) = shot.device_point((b.center().0, b.bottom() - 0.5));
                assert_eq!(
                    shot.pixel(dx, dy),
                    token("line"),
                    "the strip hairline stays under the ring"
                );
            }
            opened.driver.keys("enter");
            assert_eq!(
                opened.take_events(),
                [TabsEvent::CloseWindow],
                "Enter presses the focused close"
            );
        },
    );
}

/// Only the keyboard focuses the strip's stops: a click on a tab, its close, `+` or a caption button leaves focus
/// where it was (the terminal, in the window), so an overlay the click opens returns focus there (AC-TERM-08).
#[test]
fn strip_clicks_leave_the_focus_where_it_was() {
    case(
        "strip_clicks_leave_the_focus_where_it_was",
        Some("AC-TERM-08"),
        "c3-main",
        "interact, probe",
        || {
            let mut opened = open("c3-main", c3_main());
            for id in [
                "tabs.tab.title:t_zsh",
                "tabs.tab.close:t_update_ui_plan",
                "tabs.add",
                "tabs.ctl:close",
            ] {
                opened.driver.click(id);
                assert_eq!(opened.focused(), None, "{id} took the focus");
            }
            assert_eq!(opened.take_events().len(), 4, "each click still acts");
        },
    );
}
