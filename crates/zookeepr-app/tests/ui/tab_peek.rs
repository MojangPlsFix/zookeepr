//! The last lines of a terminal in the tooltip of its tab (AC-TABS-44), against a real core.

use std::time::Duration;

use crate::conn::{App, Home};

/// Longer than a tooltip waits.
const RESTED: Duration = Duration::from_millis(600);

#[test]
fn ac_tabs_44_the_tooltip_of_a_tab_shows_the_end_of_its_terminal_once() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo peeked", "peeked");
    app.new_tab_and_run("echo other", "other");
    let ids = app.read(|r, cx| r.tab_ids(cx));
    let tab = |at: usize| format!("tabs.tab:{}", ids[at]);
    app.driver.hover(&tab(0)).advance(RESTED);
    app.wait("the lines of the tab", |app| app.driver.layout().has_id("tooltip.peek"));
    assert!(app.driver.text_dump().has("peeked"));

    // As it was when the tooltip came: what is printed later does not move it.
    home.cli(&["terminal", "send", &ids[0], "echo later"], &[]);
    home.cli(&["terminal", "wait", &ids[0], "--for", "later"], &[]);
    app.driver.advance(RESTED);
    assert!(!app.driver.text_dump().has("later"));

    // The one in front shows itself.
    app.driver.hover(&tab(1)).advance(RESTED);
    let shot = app.driver.layout();
    assert!(shot.has_id("tooltip") && !shot.has_id("tooltip.peek"));
}
