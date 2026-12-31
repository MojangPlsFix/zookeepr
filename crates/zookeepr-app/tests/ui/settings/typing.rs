//! A value that was refused in its field (AC-CONFIG-11): it is there until he ends it, and holds nothing.

use super::{FONT, GEAR, focus, label, open, over_template, show};
use crate::config::{edit, file};
use crate::harness::{case, render::Driver};
use zookeepr_app::vm::config::TEMPLATE;

const ERROR: &str = "settings.error:terminal.font_size";
const SHELL: &str = "settings.control:shell_integration.enabled";

/// `text` stands refused in the field of the font size.
fn stands(d: &mut Driver, text: &str) {
    let dump = d.text_dump();
    assert!(dump.has(text), "{text}: {:?}", dump.strings());
    assert!(d.layout().has_id(ERROR), "{text} has its reason");
}

#[test]
fn ac_config_11_a_wrong_value_stays_when_its_field_is_left() {
    case(
        "ac_config_11_a_wrong_value_stays_when_its_field_is_left",
        Some("AC-CONFIG-11"),
        "s-rail-settings",
        "interact, text",
        || {
            let mut d = over_template();
            let config = file(&mut d);
            show(&mut d, "Terminal");
            // Left with the pointer: the other control does what it does.
            d.click(FONT).type_text("2077").click(SHELL);
            assert_eq!(label(&mut d, SHELL), "Off");
            assert_eq!(focus(&mut d).as_deref(), Some(SHELL));
            stands(&mut d, "2077");
            assert!(!config.text().contains("2077"));
            // By the keys, and over another category.
            d.click(FONT).keys("end").type_text("1").keys("tab");
            assert_ne!(focus(&mut d).as_deref(), Some(FONT));
            stands(&mut d, "20771");
            show(&mut d, "General");
            show(&mut d, "Terminal");
            stands(&mut d, "20771");
            // The arrows go past it, and Escape in it brings the old value back, not the page away.
            d.click(SHELL).click(FONT).keys("down");
            assert_ne!(focus(&mut d).as_deref(), Some(FONT));
            stands(&mut d, "20771");
            d.click(FONT).keys("escape");
            assert!(open(&mut d) && !d.layout().has_id(ERROR));
            assert_eq!(label(&mut d, FONT), "13 px");
            assert_eq!(focus(&mut d).as_deref(), Some(FONT));
        },
    );
}

#[test]
fn ac_config_11_a_right_value_reset_or_closing_ends_a_wrong_one() {
    case(
        "ac_config_11_a_right_value_reset_or_closing_ends_a_wrong_one",
        Some("AC-CONFIG-11"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over_template();
            let config = file(&mut d);
            show(&mut d, "Terminal");
            d.click(FONT)
                .type_text("999")
                .click(SHELL)
                .click(FONT)
                .keys("ctrl-a")
                .type_text("20");
            d.click(SHELL);
            assert!(!d.layout().has_id(ERROR));
            assert_eq!(label(&mut d, FONT), "20 px");
            // `Reset`, pressed from the field and later on.
            for between in [false, true] {
                d.click(FONT).type_text("x");
                if between {
                    d.click(SHELL);
                }
                d.click("settings.reset:terminal.font_size");
                assert!(!d.layout().has_id(ERROR));
                assert_eq!(label(&mut d, FONT), "13 px");
                d.click(FONT).type_text("20").keys("enter");
            }
            // Closing goes at once, and drops it.
            d.click(FONT).type_text("999").click(SHELL).click(SHELL).click(GEAR);
            assert!(!open(&mut d));
            d.click(GEAR);
            assert!(!d.layout().has_id(ERROR));
            assert_eq!(label(&mut d, FONT), "20 px");
            assert!(config.text().contains("font_size = 20") && !config.text().contains("999"));
        },
    );
}

/// A reason under a row that comes or goes moves the rows below it: not while the button is down on one of them.
#[test]
fn ac_config_11_a_click_lands_whatever_goes_with_it() {
    case(
        "ac_config_11_a_click_lands_whatever_goes_with_it",
        Some("AC-CONFIG-11"),
        "s-rail-settings",
        "interact, layout",
        || {
            let mut d = over_template();
            let config = file(&mut d);
            show(&mut d, "Terminal");
            let click = |d: &mut Driver, when: &str| {
                let (was, before) = (d.bounds_now(SHELL), label(d, SHELL));
                let at = d.hold(SHELL);
                assert_eq!(d.bounds_now(SHELL).y, was.y, "{when}: it stays under the press");
                d.release(at);
                assert_ne!(label(d, SHELL), before, "{when}");
            };
            d.click(FONT).type_text("999");
            click(&mut d, "the reason comes");
            d.click(FONT).keys("ctrl-a").type_text("17");
            click(&mut d, "the reason goes");
            assert_eq!(label(&mut d, FONT), "17 px");
            // The next field opens, and has what is typed then.
            let lines = "settings.control:terminal.scrollback_max_bytes";
            d.click(FONT).type_text("999").click(SHELL);
            d.click(FONT)
                .keys("ctrl-a")
                .type_text("18")
                .click(lines)
                .type_text("9")
                .keys("enter");
            assert_eq!(label(&mut d, FONT), "18 px");
            assert_eq!(label(&mut d, lines), "9 MB");

            // What somebody else changes waits too.
            let at = d.hold(SHELL);
            let (was, before) = (d.bounds_now(SHELL).y, label(&mut d, SHELL));
            edit(&mut d, &config.text().replace("font_size = 18", "font_size = \"x\""));
            assert_eq!(d.bounds_now(SHELL).y, was);
            d.release(at);
            assert_ne!(label(&mut d, SHELL), before);
            assert!(d.layout().has_id(ERROR), "and is there afterwards");
        },
    );
}

/// The same for a shortcut whose keys were taken: the reason goes as the next click leaves it.
#[test]
fn ac_config_12_a_click_lands_after_a_taken_shortcut() {
    case(
        "ac_config_12_a_click_lands_after_a_taken_shortcut",
        Some("AC-CONFIG-12"),
        "s-rail-settings",
        "interact, layout",
        || {
            let mut d = over_template();
            show(&mut d, "Keyboard shortcuts");
            let shot = d.layout();
            let rows = shot.ids_matching("settings.control:keys.");
            let (first, below) = (rows[0].id.clone(), rows[2].id.clone());
            d.click(&first).keys("ctrl-shift-w");
            assert!(!d.layout().ids_matching("settings.error:").is_empty());
            let at = d.hold(&below);
            let was = d.bounds_now(&below).y;
            d.release(at);
            assert!(d.bounds_now(&below).y < was, "the reason is gone");
            assert!(d.text_dump().has("Press the keys"));
        },
    );
}

/// The file changed while a wrong value stood: the value from before is another one then.
#[test]
fn ac_config_11_the_value_from_before_counts_again() {
    case(
        "ac_config_11_the_value_from_before_counts_again",
        Some("AC-CONFIG-11"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over_template();
            show(&mut d, "Terminal");
            d.click(FONT).type_text("999").click(SHELL);
            edit(&mut d, &TEMPLATE.replace("#font_size = 13", "font_size = 20"));
            d.click(FONT).keys("ctrl-a").type_text("13").keys("enter");
            assert_eq!(label(&mut d, FONT), "13 px");
            assert!(!d.layout().has_id(ERROR));
        },
    );
}
