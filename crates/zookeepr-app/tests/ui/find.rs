//! Find and links through the real root: the chord, the palette, what the core gets, and the pictures (AC-TERM-14 to
//! AC-TERM-21).

use gpui::Modifiers;

use crate::conn::{App, Home};
use crate::harness::{Scenario, case, fake_core, render::Driver};
use crate::splitter::move_to;

fn count(app: &mut App) -> Option<String> {
    app.driver.capture();
    app.read(|r, cx| {
        let view = r
            .active_tab()
            .and_then(|id| r.terminal_view(id))
            .expect("a visible terminal");
        view.read(cx).find_count().map(str::to_owned)
    })
}

/// AC-TERM-17 through the root and a real core: the chord and the palette open the line, its keys stay the app's, and
/// after Escape the shell gets them again. Over the settings page the chord opens nothing.
#[test]
fn ac_term_17_the_chord_and_the_palette_open_the_line() {
    let mut home = Home::new();
    let mut app = App::open_with_config(&home, Some(fake_core::config(Vec::new())));
    app.connected(&mut home);
    // The shells echo what is typed as they like, so the text sought is one only the output has.
    app.new_tab_and_run("echo needle$((1+1))x; echo end", "end");
    app.driver.keys("ctrl-shift-f");
    app.driver.type_text("needle2x");
    assert_eq!(count(&mut app).as_deref(), Some("1 match"));
    app.driver.keys("enter");
    assert_eq!(count(&mut app).as_deref(), Some("1 of 1"));
    app.driver.keys("escape");
    assert_eq!(count(&mut app), None);
    app.driver.type_text("echo back").keys("enter");
    app.wait("the shell's answer", |a| {
        a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == "back"))
    });

    app.driver.keys("ctrl-shift-p");
    app.driver.type_text("find in terminal").keys("enter");
    assert_eq!(count(&mut app).as_deref(), Some(""));
    app.driver.type_text("needle2x");
    assert_eq!(count(&mut app).as_deref(), Some("1 match"));
    app.driver.keys("escape");

    app.driver.capture();
    app.driver.click("rail.config");
    app.driver.keys("ctrl-shift-f");
    assert_eq!(count(&mut app), None);
}

/// AC-TERM-15: while the root floats something over the terminal (here the zoom pill), an address that shows itself is
/// told all the same.
#[test]
fn ac_term_15_an_address_under_the_zoom_pill_is_told() {
    case(
        "ac_term_15_an_address_under_the_zoom_pill_is_told",
        Some("AC-TERM-15"),
        "s-link",
        "interact",
        || {
            let mut driver = Scenario::new("s-link").open();
            let told = |driver: &mut Driver| {
                driver.ctrl_hover(45, 6);
                tells(driver, "https://github.com/zookeepr/zookeepr/actions")
            };
            assert!(!told(&mut driver));
            driver.keys("ctrl--");
            assert!(told(&mut driver));
        },
    );
}

const HINT: &str = "Ctrl+click to open";

/// Whether a tooltip on the screen says `text` (the terminal's own text is not in the dump).
fn tells(driver: &mut Driver, text: &str) -> bool {
    driver.capture().has_id("tooltip") && driver.text_dump().flow().iter().any(|l| l.contains(text))
}

/// AC-TERM-14 through the root: hovering plain text and one link draws nothing in the whole window, and what opens over
/// the terminal ends the hint, also when the terminal does not have the focus.
#[test]
fn ac_term_14_the_hint_never_stands_over_what_opens() {
    case(
        "ac_term_14_the_hint_never_stands_over_what_opens",
        Some("AC-TERM-14"),
        "s-link",
        "interact",
        || {
            let mut driver = Scenario::new("s-link").open();
            let plain = Modifiers::default();
            let draws = |driver: &mut Driver, cols: std::ops::Range<u16>, row| {
                driver.app_draws();
                for col in cols {
                    let at = driver.cell_at(col, row);
                    move_to(driver, (f32::from(at.x), f32::from(at.y)), false);
                }
                driver.app_draws()
            };
            driver.cell_hover(2, 0, plain);
            assert_eq!(draws(&mut driver, 3..40, 0), 0, "over plain text");
            driver.cell_hover(50, 6, plain);
            assert!(tells(&mut driver, HINT));
            assert_eq!(draws(&mut driver, 45..60, 6), 0, "within the link");
            for keys in ["ctrl-shift-p", "ctrl-shift-e ctrl-shift-p"] {
                driver.cell_hover(50, 6, plain);
                assert!(tells(&mut driver, HINT));
                driver.keys(keys);
                assert!(driver.capture().has_id("palette.query"));
                assert!(!tells(&mut driver, HINT), "{keys}");
                driver.keys("escape");
            }
        },
    );
}

fn golden(name: &str, ac: &str, scenario: &'static str) {
    case(name, Some(ac), scenario, "golden", || {
        Scenario::new(scenario).render().golden();
    });
}

#[test]
fn ac_term_16_golden_s_link() {
    golden("ac_term_16_golden_s_link", "AC-TERM-16", "s-link");
}

#[test]
fn ac_term_21_golden_s_link_hover() {
    golden("ac_term_21_golden_s_link_hover", "AC-TERM-21", "s-link-hover");
}

#[test]
fn ac_term_20_golden_s_find() {
    golden("ac_term_20_golden_s_find", "AC-TERM-20", "s-find");
}
