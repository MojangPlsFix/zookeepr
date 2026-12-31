//! `Undo` after something was taken off the list (AC-PROJ-42), against a real core of its own.

use std::time::Duration;

use crate::{
    conn::{App, Home},
    state::{Bridge, spec_through},
    targets::{act, lose},
    tree::row_keys,
};

/// AC-MODAL-30: `Remove group` asks nothing, and `Undo` puts the group back with its worktrees.
#[test]
fn a_removed_group_comes_back() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    home.add_project();
    app.wait("the worktree", |a| a.read(crate::conn::has_worktree));
    home.cli(&["group", "create", "Later", "--project", "project"], &[]);
    let groups = |a: &mut App| {
        let keys = row_keys(&mut a.driver);
        keys.into_iter()
            .filter(|key| key.ends_with("/Later"))
            .collect::<Vec<_>>()
    };
    app.wait("the group", |a| groups(a).len() == 1);
    let row = groups(&mut app).remove(0);
    app.driver
        .right_click(&format!("panel.tree.row:{row}"))
        .click("menu.row:group.remove");
    app.wait("it to go", |a| groups(a).is_empty());
    let undo = "term.notice.action:Undo";
    app.wait("the notice", |a| a.driver.layout().has_id(undo));
    app.driver.click(undo);
    app.wait("it to come back", |a| groups(a) == [row.clone()]);
}

/// The project goes with its tab; the notice says so for ten seconds and brings both back, the tab in its place in the strip,
/// and the palette can still do it after that.
#[test]
fn a_removed_project_comes_back() {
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

/// AC-PROJ-42: what a command took off the list has the `Undo` of his own removals, says who it was, stays, and leaves the
/// keyboard where he writes.
#[test]
fn what_a_command_removed_comes_back() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    let rows = row_keys(&mut app.driver);
    let tab = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("a tab");
    home.cli(&["terminal", "rename", &tab, "Tidy up"], &[]);
    app.wait("its name", |a| {
        a.read(|r, _| r.terminals().iter().any(|t| t.title == "Tidy up"))
    });
    let listed = home.cli(&["project", "list"], &[]);
    let (project, name) = (&listed[0]["id"], &listed[0]["name"]);
    let project = project.as_str().expect("an id");
    // He writes meanwhile.
    app.driver.keys("ctrl-shift-s").type_text("w");
    let focus = app.driver.layout().focus().map(str::to_owned);
    home.cli(&["project", "remove", project], &[("ZOOKEEPR_TERMINAL_ID", &tab)]);
    let undo = "term.notice.action:Undo";
    app.wait("the notice", |a| a.driver.layout().has_id(undo));
    let told = app.read(|r, _| r.notice().map(|n| n.text.clone()));
    let name = name.as_str().expect("a name");
    let want = format!("The terminal “Tidy up” removed the project “{name}” from the list. Its tab was closed.");
    assert_eq!(told, Some(want));
    app.wait("the project to go", |a| row_keys(&mut a.driver).is_empty());
    app.driver.advance(Duration::from_secs(60));
    assert!(app.driver.layout().has_id(undo), "until he dismisses it");
    assert!(focus.is_some_and(|focus| focus != undo));
    app.driver.click(undo);
    let tabs = |a: &mut App| a.read(|r, cx| r.tab_ids(cx)).len();
    app.wait("both to come back", |a| {
        row_keys(&mut a.driver).len() == rows.len() && tabs(a) == 1
    });
    assert!(!app.driver.layout().has_id("term.notice"));
    assert!(!app.read(|r, cx| r.handles("project.undo_remove", cx)), "done once");
}

/// `Undo` pressed while the connection is away is not used up: with the core back the palette can still do it.
#[test]
fn undo_without_a_connection_can_be_done_later() {
    let mut home = Home::new();
    let bridge = Bridge::new();
    let mut app = App::open_envs(vec![spec_through(&home, &bridge)], None);
    app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    let rows = row_keys(&mut app.driver);
    app.driver
        .keys("ctrl-shift-p")
        .type_text("remove project")
        .keys("enter")
        .click("dialog.btn:action");
    let undo = "term.notice.action:Undo";
    app.wait("the notice", |a| a.driver.layout().has_id(undo));
    lose(&mut app, &bridge);
    app.driver.click(undo);
    let told = app.read(|r, _| r.notice().map(|n| n.text.clone())).expect("a notice");
    assert!(told.contains("is not connected"), "{told}");
    bridge.restore();
    app.driver.advance(Duration::from_secs(5));
    app.connected(&mut home);
    assert!(act(&mut app, "project.undo_remove"));
    app.wait("it to come back", |a| row_keys(&mut a.driver) == rows);
}
