//! The strip's terminal zoom label (AC-TABS-26, user 2026-12-17): shown only while the terminal zoom is not 100 %,
//! its text following the zoom steps, muted and brighter under the pointer, right of `+` and left of the caption
//! buttons, a click or key press asks the host to reset the zoom, and it is a stop of the strip's keyboard walk.

use std::time::Duration;

use zookeepr_app::{
    ui::tabs::TabsEvent,
    vm::{metrics::ZoomStep, tabs::HEIGHT},
};

use super::{Opened, assert_ink, c3_main, open, token};
use crate::harness::case;

fn set_zoom(opened: &mut Opened, step: i32) {
    opened.update(|tabs, cx| tabs.set_zoom(ZoomStep::new(step), cx));
}

#[test]
fn ac_tabs_26_the_zoom_label_shows_off_100_and_follows_the_steps() {
    case(
        "ac_tabs_26_the_zoom_label_shows_off_100_and_follows_the_steps",
        Some("AC-TABS-26"),
        "c3-main",
        "layout, probe",
        || {
            let mut opened = open("c3-main", c3_main());
            opened.driver.capture().assert_absent("tabs.zoom");
            let mut widths = Vec::new();
            for step in ZoomStep::all().map(ZoomStep::step) {
                set_zoom(&mut opened, step);
                let shot = opened.driver.capture();
                if step == 0 {
                    shot.assert_absent("tabs.zoom");
                    continue;
                }
                let percent = ZoomStep::new(step).percent();
                assert!(opened.driver.text_dump().has(&format!("{percent}%")), "step {step}");
                // Right end of the strip: right of `+`, flush with the first caption button, strip-high.
                let (zoom, add, min) = (
                    shot.bounds_of("tabs.zoom"),
                    shot.bounds_of("tabs.add"),
                    shot.bounds_of("tabs.ctl:min"),
                );
                let tolerance = shot.layout_tolerance();
                assert!(
                    (zoom.right() - min.x).abs() <= tolerance,
                    "{percent}%: {zoom:?} vs {min:?}"
                );
                assert!(zoom.x >= add.right() - tolerance, "{percent}%: {zoom:?} vs {add:?}");
                assert!((zoom.h - HEIGHT).abs() <= tolerance && (zoom.y - min.y).abs() <= tolerance);
                widths.push(zoom.w);
                if shot.backend.has_pixels() {
                    // Short texts (`50%`) never reach the full ink of a tab title: muted, not `fg_strong`.
                    let ink = super::peak(&shot, zoom, token("bg"));
                    assert!(ink.max_channel_delta(token("muted")) <= 8, "{percent}%: peak ink {ink}");
                }
            }
            assert_eq!(widths.len(), 12, "every step but 100 % shows the label");
            assert!(
                widths[0] < widths[11],
                "the label is as wide as its text: {widths:?} ('50%' is narrower than '300%')"
            );
            // Back at 100 % it is gone, and the tabs get their room back.
            set_zoom(&mut opened, 0);
            opened.driver.capture().assert_absent("tabs.zoom");
        },
    );
}

#[test]
fn ac_tabs_26_hover_brightens_and_the_tooltip_offers_the_reset() {
    case(
        "ac_tabs_26_hover_brightens_and_the_tooltip_offers_the_reset",
        Some("AC-TABS-26"),
        "c3-main",
        "interact, probe",
        || {
            let mut opened = open("c3-main", c3_main());
            set_zoom(&mut opened, 2);
            opened.driver.hover("tabs.zoom");
            let shot = opened.driver.capture();
            if shot.backend.has_pixels() {
                assert_ink(&shot, "tabs.zoom", token("fg_strong"));
            }
            opened.driver.advance(Duration::from_millis(600));
            let shot = opened.driver.capture();
            assert!(shot.has_id("tooltip"), "no tooltip after hovering the label");
            let dump = opened.driver.text_dump();
            assert!(
                dump.has("Reset zoom  Ctrl+0"),
                "tooltip not painted: {:?}",
                dump.strings()
            );
        },
    );
}

#[test]
fn ac_tabs_26_a_click_asks_for_the_reset_and_leaves_the_focus() {
    case(
        "ac_tabs_26_a_click_asks_for_the_reset_and_leaves_the_focus",
        Some("AC-TABS-26"),
        "c3-main",
        "interact",
        || {
            let mut opened = open("c3-main", c3_main());
            set_zoom(&mut opened, -3);
            opened.driver.click("tabs.zoom");
            assert_eq!(opened.take_events(), [TabsEvent::ResetZoom]);
            assert_eq!(opened.focused(), None, "a click leaves the focus where it was");
        },
    );
}

#[test]
fn ac_tabs_26_the_label_is_a_stop_between_add_and_the_caption_buttons() {
    case(
        "ac_tabs_26_the_label_is_a_stop_between_add_and_the_caption_buttons",
        Some("AC-TABS-26"),
        "s-keyboard-walk",
        "interact, probe",
        || {
            let mut opened = open("c3-main", c3_main());
            let without: Vec<Option<String>> = (0..3).map(|_| opened.walk(true)).collect();
            assert_eq!(
                without,
                ["tabs.tab:t_update_ui_plan", "tabs.add", "tabs.ctl:min"].map(|id| Some(id.to_owned())),
                "no stop for an absent label"
            );
            set_zoom(&mut opened, 1);
            let order: Vec<Option<String>> = (0..4).map(|_| opened.walk(true)).collect();
            assert_eq!(
                order,
                [
                    "tabs.ctl:max",
                    "tabs.ctl:close",
                    "tabs.tab:t_update_ui_plan",
                    "tabs.add"
                ]
                .map(|id| Some(id.to_owned()))
            );
            assert_eq!(opened.walk(true).as_deref(), Some("tabs.zoom"));
            assert_eq!(opened.walk(true).as_deref(), Some("tabs.ctl:min"));
            assert_eq!(opened.walk(false).as_deref(), Some("tabs.zoom"));
            // The 1 px `muted` ring ends above the strip's bottom hairline, as `+`'s does; a key (one the label
            // ignores) makes the last input the keyboard's.
            opened.driver.keys("left");
            assert_eq!(opened.focused().as_deref(), Some("tabs.zoom"));
            let shot = opened.driver.capture();
            if shot.backend.has_pixels() {
                let b = shot.bounds_of("tabs.zoom");
                for (x, y) in [
                    (b.x + 0.5, b.center().1),
                    (b.right() - 0.5, b.center().1),
                    (b.center().0, b.y + 0.5),
                    (b.center().0, b.bottom() - 1.5),
                ] {
                    let (dx, dy) = shot.device_point((x, y));
                    assert_eq!(shot.pixel(dx, dy), token("muted"), "ring pixel at ({x}, {y})");
                }
            }
            opened.take_events();
            opened.driver.keys("enter");
            assert_eq!(opened.take_events(), [TabsEvent::ResetZoom], "Enter presses the label");
            opened.driver.keys("space");
            assert_eq!(opened.take_events(), [TabsEvent::ResetZoom], "Space presses it too");
        },
    );
}
