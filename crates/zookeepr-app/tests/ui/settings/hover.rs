//! What the pointer changes on the settings page (AC-CONFIG-21).

use super::*;
use crate::harness::render::Shot;
use crate::harness::{ids::Rect, spec::Rgb};

/// The colour of the fill `id` draws, just inside its left edge where nothing else is.
fn fill(shot: &Shot, id: &str) -> Rgb {
    let b = shot.bounds_of(id);
    let (x, y, ..) = shot.device_rect(Rect {
        x: b.x + 3.0,
        y: b.y + 4.0,
        w: 1.0,
        h: 1.0,
    });
    shot.pixel(x, y)
}

/// Each control answers with the fill of the panel's rows, that of the list as wide as its column; nothing moves, what is
/// chosen keeps its stronger fill, and the fill goes with the pointer, or with the page that scrolls away under it.
#[test]
fn ac_config_21_hover_is_a_fill_and_moves_nothing() {
    case(
        "ac_config_21_hover_is_a_fill_and_moves_nothing",
        Some("AC-CONFIG-21"),
        "s-settings",
        "interact, probe, layout",
        || {
            let color = |token: &str| Spec::get().color(token);
            let (bg, hover, selected) = (color("bg"), color("fill_hover"), color("fill_selected"));
            let mut d = Scenario::new("s-settings").open();
            let places = |shot: &Shot| -> Vec<(String, Rect)> {
                let ids = shot.ids_matching("settings.").into_iter();
                ids.map(|b| (b.id.clone(), b.bounds)).collect()
            };
            d.hover("settings.title");
            let still = places(&d.capture());
            for id in [
                "settings.category:Log",
                "settings.about",
                "settings.control:terminal.line_height",
                "settings.reset:terminal.font_size",
                "settings.choice.0:shell.unix",
                "settings.control:shell_integration.enabled",
                "settings.close",
            ] {
                assert_eq!(fill(&d.capture(), id), bg, "{id}");
                d.hover(id);
                let shot = d.capture();
                assert_eq!(fill(&shot, id), hover, "{id}");
                assert_eq!(places(&shot), still, "{id}");
                d.hover("settings.title");
            }
            for id in ["settings.category:Terminal", "settings.choice.0:shell.windows"] {
                d.hover(id);
                assert_eq!(fill(&d.capture(), id), selected, "{id}");
            }
            let shot = d.capture();
            let list = shot.bounds_of("settings.categories");
            for id in ["settings.search", "settings.category:Log", "settings.about"] {
                let b = shot.bounds_of(id);
                assert_eq!((b.x, b.w), (list.x, list.w), "{id}");
            }

            // The rows scroll and the pointer rests.
            show(&mut d, "Keyboard shortcuts");
            let first = "settings.control:keys.tab.new_shell";
            d.hover(first);
            assert_eq!(fill(&d.capture(), first), hover);
            d.wheel(first, -64.0);
            assert_eq!(fill(&d.capture(), first), bg);
        },
    );
}
