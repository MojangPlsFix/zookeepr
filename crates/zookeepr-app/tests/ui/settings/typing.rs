//! A value that was refused in its field (AC-CONFIG-11): it is there until he ends it, and holds nothing.

use super::{FONT, GEAR, focus, label, open, over_template, show};
use crate::config::file;
use crate::harness::{case, render::Driver};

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
