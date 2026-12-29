//! `Undo` after something was taken off the list (AC-PROJ-42), against a real core of its own.

use std::time::Duration;

use crate::{
    conn::{App, Home},
    tree::row_keys,
};

/// The project goes with its tab; the notice says so for ten seconds and brings both back, the tab in its place in the strip,
/// and the palette can still do it after that.
#[test]
fn ac_proj_42_a_removed_project_comes_back() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    let rows = row_keys(&mut app.driver);
    let tabs = |a: &mut App| a.read(|r, cx| r.tab_ids(cx)).len();
    let remove = |app: &mut App| {
        app.driver
            .keys("ctrl-shift-p")
            .type_text("remove project")
            .keys("enter");
        app.driver.click("dialog.btn:action");
        app.wait("the project to go", |a| {
            row_keys(&mut a.driver).is_empty() && tabs(a) == 0
        });
    };
    let undo = "term.notice.action:Undo";

    remove(&mut app);
    app.wait("the notice", |a| a.driver.layout().has_id(undo));
    app.driver.click(undo);
    app.wait("both to come back", |a| row_keys(&mut a.driver) == rows && tabs(a) == 1);
    assert!(!app.driver.layout().has_id("term.notice"));

    remove(&mut app);
    app.wait("the notice", |a| a.driver.layout().has_id(undo));
    app.driver.advance(Duration::from_secs(11));
    assert!(!app.driver.layout().has_id("term.notice"), "it goes by itself");
    app.driver
        .keys("ctrl-shift-p")
        .type_text("undo last removal")
        .keys("enter");
    app.wait("both to come back", |a| row_keys(&mut a.driver) == rows && tabs(a) == 1);
    // Done once: there is nothing left to undo.
    app.driver.keys("ctrl-shift-p").type_text("undo last removal");
    assert!(!app.driver.layout().has_id("palette.row:project.undo_remove"));
}
