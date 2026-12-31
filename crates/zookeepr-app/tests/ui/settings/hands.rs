//! Hands on the lists of the settings (AC-CONFIG-27): keys that are held, double clicks, and parts that go while the keyboard is
//! on them.

use zookeepr_app::vm::settings::sheet::Kind;

use super::variables::{chosen, focus, over, window};
use crate::config::{edit, file};
use crate::harness::{case, render::Driver};

const V: Kind = Kind::Variables;
const FIVE: &str = "[variables]\nA = \"1\"\nB = \"2\"\nC = \"3\"\nD = \"4\"\nMY_TOKEN = \"hunter2\"\n";

/// A shortcut works from wherever the keyboard is.
fn shortcuts_work(d: &mut Driver, when: &str) {
    assert_ne!(focus(d), "", "{when}");
    d.keys("ctrl-shift-p");
    assert!(d.layout().has_id("palette"), "{when}");
    d.keys("escape");
}

/// The repeats of a held key are neither more of the same nor typed into the window that its press led to.
#[test]
fn ac_config_27_a_held_key_is_one_press() {
    case(
        "ac_config_27_a_held_key_is_one_press",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact, probe",
        || {
            let mut d = over(V, FIVE);
            let config = file(&mut d);
            d.click("variables.row:A").hold_key("delete", 20);
            assert_eq!(config.text(), FIVE.replace("A = \"1\"\n", ""));
            d.click("variables.undo").click("variables.row:A");
            let before = config.text();
            d.hold_key("enter", 5);
            assert_eq!(
                (focus(&mut d).as_str(), window(&mut d)),
                ("modal.name", Some(["Edit variable", "A", "1"].map(str::to_owned)))
            );
            // A new press is another one, and one again: it saves, and does not open the next window.
            d.type_text("A").hold_key("enter", 5);
            assert_eq!(window(&mut d), None);
            assert_ne!(config.text(), before);
            // Of one of a wider place it opens the window, and does not press `Change it here`.
            super::variables::choose_place(&mut d, 1);
            d.click("variables.row:B").hold_key("enter", 5);
            assert_eq!(window(&mut d).expect("the window")[0], "Edit variable");
        },
    );
}

/// `Shift+Enter` types, so it goes on while it is held.
#[test]
fn ac_config_27_a_held_line_break_goes_on() {
    case(
        "ac_config_27_a_held_line_break_goes_on",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over(V, FIVE);
            d.double_click("variables.row:A")
                .keys("tab end")
                .hold_key("shift-enter", 3);
            assert_eq!(window(&mut d).expect("the window")[2], "1\n\n\n\n");
        },
    );
}

/// What was done, with its `Undo`, is in view in a window as low as it gets.
#[test]
fn ac_config_27_what_was_done_is_in_view() {
    case(
        "ac_config_27_what_was_done_is_in_view",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "layout, interact",
        || {
            let mut d = over(V, FIVE);
            crate::narrow::resize_to(&mut d, (700.0, 480.0));
            d.click("variables.row:A").keys("delete");
            let shot = d.layout();
            let (page, undo) = (shot.bounds_of("settings.page"), shot.bounds_of("variables.undo"));
            assert!(
                undo.y >= page.y && undo.bottom() <= page.bottom().min(480.0),
                "{undo:?} {page:?}"
            );
        },
    );
}

/// A double click opens the one it was on, and the button of the window adds one.
#[test]
fn ac_config_27_a_double_click_is_for_one() {
    case(
        "ac_config_27_a_double_click_is_for_one",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact, probe",
        || {
            let mut d = over(V, FIVE);
            let config = file(&mut d);
            d.click("variables.row:A").double_click("variables.row:C");
            assert_eq!(window(&mut d).expect("the window")[1], "C");
            d.keys("escape").click("variables.add").type_text("Z");
            d.double_click(super::variables::ADD);
            assert_eq!(config.text(), format!("{FIVE}Z = \"\"\n"));
            assert_eq!((window(&mut d), chosen(&mut d, V).as_str()), (None, "Z"));
            // On `Add` it is one window, whose field keeps the keyboard.
            d.double_click("variables.add");
            assert_eq!(focus(&mut d), "modal.name");
        },
    );
}

/// The keyboard is never on a part that is not there: `key` on a row of a file that got a mistake. A case for each key, which
/// starts with a page of its own.
fn a_row_went(name: &str, key: &str) {
    case(name, Some("AC-KEY-17"), "s-rail-settings", "interact, probe", || {
        let mut d = over(V, FIVE);
        d.click("variables.row:A");
        edit(&mut d, &format!("{FIVE}[[["));
        d.keys(key);
        shortcuts_work(&mut d, key);
    });
}

#[test]
fn ac_key_17_the_shortcuts_work_after_enter_on_a_row_that_went() {
    a_row_went("ac_key_17_the_shortcuts_work_after_enter_on_a_row_that_went", "enter");
}

#[test]
fn ac_key_17_the_shortcuts_work_after_space_on_a_row_that_went() {
    a_row_went("ac_key_17_the_shortcuts_work_after_space_on_a_row_that_went", "space");
}

#[test]
fn ac_key_17_the_shortcuts_work_after_delete_on_a_row_that_went() {
    a_row_went("ac_key_17_the_shortcuts_work_after_delete_on_a_row_that_went", "delete");
}

/// `Add`, whose window closes over a file with a mistake, and `Undo`.
#[test]
fn ac_key_17_the_shortcuts_work_when_a_button_goes() {
    case(
        "ac_key_17_the_shortcuts_work_when_a_button_goes",
        Some("AC-KEY-17"),
        "s-rail-settings",
        "interact, probe",
        || {
            let broken = format!("{FIVE}[[[");
            let mut d = over(V, FIVE);
            d.click("variables.add");
            edit(&mut d, &broken);
            d.keys("escape");
            shortcuts_work(&mut d, "`Add` went");
            edit(&mut d, FIVE);
            d.click("variables.row:A").keys("delete tab");
            assert_eq!(focus(&mut d), "variables.undo");
            edit(&mut d, &broken);
            shortcuts_work(&mut d, "`Undo` went");
        },
    );
}

/// AC-CONFIG-11: likewise in the field of a value, which a click opens.
#[test]
fn a_double_click_takes_a_typed_value() {
    let mut d = super::over_template();
    for open in [false, true] {
        super::go_to(&mut d, "Terminal", super::FONT);
        if open {
            d.keys("enter ctrl-a").type_text("13");
        }
        let at = d.bounds_now(super::FONT);
        d.double_click_at((at.x + 14.0, at.center().1));
        d.type_text("21").keys("enter");
        assert_eq!(super::label(&mut d, super::FONT), "21 px");
    }
}
