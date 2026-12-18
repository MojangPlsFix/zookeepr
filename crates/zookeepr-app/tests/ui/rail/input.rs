//! The rail's pointer and keyboard: tooltips, clicks, the search/settings buttons, focus traversal, the activation
//! keys and hover.

use std::time::Duration;

use zookeepr_app::ui::rail::RailAction;
use zookeepr_app::vm::rail::Stop;
use zookeepr_proto::usage::Provider;

use super::{assert_ink, c3_main, fill_point, open, token};
use crate::harness::case;

#[test]
fn ac_rail_13_tooltips_appear_on_hover() {
    case(
        "ac_rail_13_tooltips_appear_on_hover",
        Some("AC-RAIL-13"),
        "c3-main",
        "interact",
        || {
            let mut opened = open("c3-main", &c3_main());
            let mut widths = Vec::new();
            for id in ["rail.env:native", "rail.env:wsl:Arch", "rail.config", "rail.search"] {
                opened.driver.hover(id);
                opened.driver.advance(Duration::from_millis(600));
                let shot = opened.driver.capture();
                assert!(shot.has_id("tooltip"), "no tooltip after hovering {id}");
                let tip = shot.bounds_of("tooltip");
                assert!(tip.w > 20.0 && tip.h > 10.0, "{id}: tooltip {tip:?}");
                // #000 with a 1 px line_strong edge, text in fg.
                let (dx, dy) = shot.device_point((tip.x + 0.5, tip.center().1));
                assert_eq!(shot.pixel(dx, dy), token("line_strong"), "{id}: tooltip edge");
                assert_ink(&shot, "tooltip", token("bg"), token("fg"));
                widths.push(tip.w);
            }
            // `Windows` < `WSL · Arch (stopped)`; `Settings` < `Go to session  Ctrl+Shift+O`.
            assert!(widths[0] < widths[1], "{widths:?}");
            assert!(widths[2] < widths[3], "{widths:?}");
        },
    );
}

/// DECISIONS 2026-12-18: an environment's tooltip names its done agents not seen yet ("1 agent done") on a second line.
#[test]
fn ac_rail_07_env_tooltip_names_the_done_count() {
    case(
        "ac_rail_07_env_tooltip_names_the_done_count",
        Some("AC-RAIL-07"),
        "c3-main",
        "interact",
        || {
            let mut heights = Vec::new();
            for done in [0, 1] {
                let mut input = c3_main();
                input.done.insert("native".into(), done);
                let mut opened = open("c3-main", &input);
                opened.driver.hover("rail.env:native");
                opened.driver.advance(Duration::from_millis(600));
                let shot = opened.driver.capture();
                heights.push(shot.bounds_of("tooltip").h);
            }
            assert!(heights[1] > heights[0] * 1.5, "no done line: {heights:?}");
        },
    );
}

#[test]
fn ac_rail_14_click_selects_the_environment() {
    case(
        "ac_rail_14_click_selects_the_environment",
        Some("AC-RAIL-14"),
        "c3-main",
        "interact",
        || {
            let mut opened = open("c3-main", &c3_main());
            opened.driver.click("rail.env:wsl:Arch");
            assert_eq!(opened.take_events(), [RailAction::SelectEnv("wsl:Arch".into())]);
            opened.driver.click("rail.env:native");
            assert_eq!(opened.take_events(), [RailAction::SelectEnv("native".into())]);
            // The root applies the selection; the fill and the ink follow.
            let mut input = c3_main();
            input.selected = Some("wsl:Arch".into());
            opened.set_input(&input);
            let shot = opened.driver.capture();
            let fill = token("fill_selected");
            shot.probe_px(fill_point(&shot, "rail.env:wsl:Arch"), fill);
            assert_ink(&shot, "rail.env.icon:wsl:Arch", fill, token("faint"));
            shot.probe_px(fill_point(&shot, "rail.env:wsl:Ubuntu"), token("bg"));
            assert_ink(&shot, "rail.env.icon:wsl:Ubuntu", token("bg"), token("muted"));
        },
    );
}

#[test]
fn ac_rail_15_search_and_settings_ask_for_their_palettes() {
    case(
        "ac_rail_15_search_and_settings_ask_for_their_palettes",
        Some("AC-RAIL-15"),
        "c3-main",
        "interact",
        || {
            let mut opened = open("c3-main", &c3_main());
            opened.driver.click("rail.config");
            assert_eq!(opened.take_events(), [RailAction::OpenSettings]);
            opened.driver.click("rail.search");
            assert_eq!(opened.take_events(), [RailAction::OpenSearch]);
            opened.driver.click("rail.usage:codex");
            assert_eq!(opened.take_events(), [RailAction::OpenUsage(Provider::Codex)]);
            // Escape in the palette returns focus here.
            opened.focus(&Stop::Config);
            assert_eq!(opened.focused(), Some(Stop::Config));
        },
    );
}

#[test]
fn rail_tab_visits_buttons_in_visual_order() {
    case(
        "rail_tab_visits_buttons_in_visual_order",
        Some("AC-A11Y-04"),
        "s-keyboard-walk",
        "interact",
        || {
            let mut opened = open("s-keyboard-walk", &c3_main());
            opened.driver.capture();
            let mut visited = Vec::new();
            for _ in 0..8 {
                opened.tab(true);
                visited.push(opened.focused().map(|s| s.element_id()).unwrap_or_default());
            }
            assert_eq!(
                visited,
                [
                    "rail.env:native",
                    "rail.env:wsl:Ubuntu",
                    "rail.env:wsl:Arch",
                    "rail.search",
                    "rail.usage:claude",
                    "rail.usage:codex",
                    "rail.usage:copilot",
                    "rail.config",
                ]
            );
            opened.tab(false);
            assert_eq!(opened.focused(), Some(Stop::Usage(Provider::Copilot)));
        },
    );
}

#[test]
fn rail_arrow_keys_move_focus_and_show_a_one_pixel_ring() {
    case(
        "rail_arrow_keys_move_focus_and_show_a_one_pixel_ring",
        Some("AC-A11Y-04"),
        "s-keyboard-walk",
        "interact, probe",
        || {
            let mut opened = open("s-keyboard-walk", &c3_main());
            opened.driver.capture();
            opened.focus(&Stop::Env("native".into()));
            opened.driver.keys("down");
            assert_eq!(opened.focused(), Some(Stop::Env("wsl:Ubuntu".into())));
            opened.driver.keys("down down");
            assert_eq!(opened.focused(), Some(Stop::Search));
            opened.driver.keys("up");
            assert_eq!(opened.focused(), Some(Stop::Env("wsl:Arch".into())));
            opened.driver.keys("end");
            assert_eq!(opened.focused(), Some(Stop::Config));
            opened.driver.keys("down");
            assert_eq!(opened.focused(), Some(Stop::Config), "no wrap at the bottom");
            opened.driver.keys("home");
            assert_eq!(opened.focused(), Some(Stop::Env("native".into())));
            opened.driver.keys("up");
            assert_eq!(opened.focused(), Some(Stop::Env("native".into())), "no wrap at the top");

            // The ring is a 1 px inset `muted` outline on the focused button only.
            let shot = opened.driver.capture();
            let muted = token("muted");
            let b = shot.bounds_of("rail.env:native");
            for (x, y) in [
                (b.x + 0.5, b.center().1),
                (b.right() - 0.5, b.center().1),
                (b.center().0, b.y + 0.5),
            ] {
                let (dx, dy) = shot.device_point((x, y));
                assert_eq!(shot.pixel(dx, dy), muted, "ring pixel at ({x}, {y})");
            }
            // One ring: the pixel just inside it is the button's own bg, and no other button has an edge.
            let (dx, dy) = shot.device_point((b.x + 1.5, b.center().1));
            assert_eq!(shot.pixel(dx, dy), token("bg"));
            let other = shot.bounds_of("rail.env:wsl:Arch");
            let (dx, dy) = shot.device_point((other.x + 0.5, other.center().1));
            assert_eq!(shot.pixel(dx, dy), token("bg"));

            // A mouse click focuses but draws no ring (R3).
            opened.driver.click("rail.env:wsl:Arch");
            let shot = opened.driver.capture();
            let other = shot.bounds_of("rail.env:wsl:Arch");
            let (dx, dy) = shot.device_point((other.x + 0.5, other.center().1));
            assert_ne!(shot.pixel(dx, dy), token("muted"), "no ring after a click");
        },
    );
}

#[test]
fn rail_enter_space_and_brackets_act_once() {
    case(
        "rail_enter_space_and_brackets_act_once",
        Some("AC-RAIL-14"),
        "c3-main",
        "interact",
        || {
            let mut opened = open("c3-main", &c3_main());
            opened.driver.capture();
            opened.focus(&Stop::Env("wsl:Arch".into()));
            opened.driver.keys("enter");
            assert_eq!(opened.take_events(), [RailAction::SelectEnv("wsl:Arch".into())]);
            opened.focus(&Stop::Config);
            opened.driver.keys("space");
            assert_eq!(opened.take_events(), [RailAction::OpenSettings]);
            opened.focus(&Stop::Search);
            opened.driver.keys("enter");
            assert_eq!(opened.take_events(), [RailAction::OpenSearch]);
            // `[` and `]` select the neighbour of the selected environment (Ubuntu), wherever focus is.
            opened.driver.keys("]");
            assert_eq!(opened.take_events(), [RailAction::SelectEnv("wsl:Arch".into())]);
            opened.driver.keys("[");
            assert_eq!(opened.take_events(), [RailAction::SelectEnv("native".into())]);
            opened.driver.keys("escape");
            assert_eq!(opened.take_events(), [RailAction::Leave]);
            // Modified chords are the global keymap's, not the rail's.
            opened.driver.keys("ctrl-shift-]");
            assert_eq!(opened.take_events(), []);
        },
    );
}

#[test]
fn rail_hover_fills_an_unselected_button_only() {
    case(
        "rail_hover_fills_an_unselected_button_only",
        Some("AC-RAIL-04"),
        "c3-main",
        "interact, probe",
        || {
            let mut opened = open("c3-main", &c3_main());
            opened.driver.hover("rail.env:native");
            let shot = opened.driver.capture();
            shot.probe_px(fill_point(&shot, "rail.env:native"), token("fill_hover"));
            opened.driver.hover("rail.env:wsl:Ubuntu");
            let shot = opened.driver.capture();
            shot.probe_px(fill_point(&shot, "rail.env:wsl:Ubuntu"), token("fill_selected"));
            shot.probe_px(fill_point(&shot, "rail.env:native"), token("bg"));
        },
    );
}
