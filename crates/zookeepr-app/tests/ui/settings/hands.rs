//! Hands on the lists of the settings (AC-CONFIG-27): keys that are held, double clicks while the list moves, parts that go
//! while the keyboard is on them, and secrets in every single frame.

use zookeepr_app::vm::settings::sheet::Kind;

use super::{read, scene};
use crate::config::{edit, file};
use crate::harness::{case, render::Driver};

const FIVE: &str = "[variables]\nA = \"1\"\nB = \"2\"\nC = \"3\"\nD = \"4\"\nMY_TOKEN = \"hunter2\"\n";

fn over(config: &str) -> Driver {
    let mut d = scene("s-rail-settings");
    edit(&mut d, config);
    d.click("settings.category:Environment variables");
    d
}

fn fields(d: &mut Driver) -> (String, String) {
    read(d, |root, cx| {
        let page = root.settings().expect("the page").read(cx);
        let fields = page.sheet(Kind::Variables).fields().expect("a chosen one");
        (fields.name.to_owned(), fields.value.to_owned())
    })
}

fn is(d: &mut Driver, name: &str, value: &str) {
    assert_eq!(fields(d), (name.to_owned(), value.to_owned()));
}

fn focus(d: &mut Driver) -> String {
    d.layout().focus().unwrap_or_default().to_owned()
}

/// A shortcut works from wherever the keyboard is.
fn shortcuts_work(d: &mut Driver, when: &str) {
    assert_ne!(focus(d), "", "{when}");
    d.keys("ctrl-shift-p");
    assert!(d.layout().has_id("palette"), "{when}");
    d.keys("escape");
}

/// The repeats of a held key are neither more of the same nor typed into the field that its press led to.
#[test]
fn ac_config_27_a_held_key_is_one_press() {
    case(
        "ac_config_27_a_held_key_is_one_press",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact, probe",
        || {
            let mut d = over(FIVE);
            let config = file(&mut d);
            d.click("variables.row:A").hold_key("delete", 20);
            assert_eq!(config.text(), FIVE.replace("A = \"1\"\n", ""));
            d.click("variables.undo").click("variables.row:A");
            for key in ["space", "enter"] {
                d.click("variables.row:A").hold_key(key, 5);
                assert_eq!(focus(&mut d), "variables.value");
                is(&mut d, "A", "1");
            }
            // A new press types.
            d.keys("end").hold_key("space", 2);
            is(&mut d, "A", "1   ");
            d.keys("escape").click("variables.value").keys("tab");
            assert_eq!(focus(&mut d), "variables.act");
            d.hold_key("space", 5);
            assert!(!config.text().contains("A = ") && config.text().contains("B = \"2\"\n"));
        },
    );
}

/// The second press belongs to what the first one was on, whatever has come under the pointer.
#[test]
fn ac_config_27_a_double_click_is_for_one() {
    case(
        "ac_config_27_a_double_click_is_for_one",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact, probe",
        || {
            let mut d = over(FIVE);
            let config = file(&mut d);
            d.double_click("variables.row:MY_TOKEN");
            assert_eq!(focus(&mut d), "variables.value");
            // The first press writes `Z` below the others, and the row of the new one above them goes.
            d.click("variables.add").type_text("Z").keys("enter");
            d.type_text("26").double_click("variables.row:D");
            assert!(config.text().contains("Z = \"26\""));
            assert_eq!(focus(&mut d), "variables.value");
            is(&mut d, "D", "4");
            d.click("variables.add").double_click("variables.row:C");
            is(&mut d, "C", "3");
            d.double_click("variables.act");
            assert_eq!(
                config.text(),
                FIVE.replace("C = \"3\"\n", "") + "Z = \"26\"\n",
                "`Remove` takes one"
            );
        },
    );
}

/// The keyboard is never on a part that is not there.
#[test]
fn ac_key_17_the_shortcuts_work_when_a_part_goes() {
    case(
        "ac_key_17_the_shortcuts_work_when_a_part_goes",
        Some("AC-KEY-17"),
        "s-rail-settings",
        "interact, probe",
        || {
            let broken = format!("{FIVE}[[[");
            for key in ["enter", "space", "delete"] {
                let mut d = over(FIVE);
                d.click("variables.row:A");
                edit(&mut d, &broken);
                d.keys(key);
                shortcuts_work(&mut d, key);
            }
            let act = |d: &mut Driver| {
                d.click("variables.value").keys("tab");
                assert_eq!(focus(d), "variables.act");
            };
            let mut d = over(FIVE);
            act(&mut d);
            edit(&mut d, &broken);
            shortcuts_work(&mut d, "`Remove` goes with a mistake in the file");
            edit(&mut d, FIVE);
            act(&mut d);
            edit(&mut d, "");
            shortcuts_work(&mut d, "`Remove` goes with the last one");
            edit(&mut d, FIVE);
            d.click("variables.row:A").click("variables.value");
            edit(&mut d, &FIVE.replace("\"1\"", "\"a\\tb\""));
            d.type_text("x");
            shortcuts_work(&mut d, "the value cannot be typed in any more");
            assert!(!file(&mut d).text().contains('x'));
        },
    );
}

/// No frame has a secret whose field he is not in, not even one that is gone at once.
#[test]
fn ac_config_27_no_frame_shows_a_secret() {
    case(
        "ac_config_27_no_frame_shows_a_secret",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "text, interact",
        || {
            let mut d = over("[variables]\nALPHA = \"1\"\nMY_TOKEN = \"hunter2\"\nURL = \"u\"\n");
            d.click("variables.row:ALPHA").click("variables.value");
            d.text_dump();
            edit(&mut d, "[variables]\nMY_TOKEN = \"hunter2\"\nURL = \"u\"\n");
            assert!(!d.was_drawn("hunter2"), "the caret was in another one");
            // One whose new name says nothing, and that is not in the file any more.
            d.click("variables.row:MY_TOKEN").click("variables.name").keys("ctrl-a");
            d.type_text("URL").click("variables.find");
            edit(&mut d, "[variables]\nURL = \"u\"\n");
            assert!(d.layout().has_id("variables.gone:MY_TOKEN"));
            assert!(!d.text_dump().has("hunter2"));
            d.click("rail.config").click("rail.config");
            d.click("settings.category:Environment variables");
            assert!(d.layout().has_id("variables.gone:MY_TOKEN"));
            assert!(!d.text_dump().has("hunter2"));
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
