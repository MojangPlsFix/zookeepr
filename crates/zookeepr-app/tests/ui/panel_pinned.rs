//! The panel's `Pinned` section (AC-PANEL-59): on top of everything, only while something is pinned, in the user's order.

use crate::{
    agents::core_key,
    conn::{App, Home},
    harness::{Scenario, case, fake_core::real_id, ids::IdBox, render::Shot},
    panel::focus_next,
};

const ROW: &str = "panel.pinned.row:";

fn sorted(shot: &Shot, prefix: &str) -> Vec<String> {
    let mut rows: Vec<&IdBox> = shot.ids_matching(prefix);
    rows.sort_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y));
    rows.iter()
        .filter(|b| b.visible)
        .map(|b| b.id[prefix.len()..].to_owned())
        .collect()
}

/// AC-PANEL-59 (s-pinned): the section stands below the search, above Attention; an agent and a plain terminal have a row
/// each. What is pinned stays where it stood: the agent that asks in Attention and Agents, the terminal in neither.
#[test]
fn ac_panel_59_pinned_stands_on_top_of_the_panel() {
    case(
        "ac_panel_59_pinned_stands_on_top_of_the_panel",
        Some("AC-PANEL-59"),
        "s-pinned",
        "layout",
        || {
            let none = Scenario::new("c3-main").render();
            assert!(none.ids_matching("panel.pinned").is_empty());
            let shot = Scenario::new("s-pinned").render();
            let key = core_key("s-pinned");
            let id = |tab: &str| real_id(&key, tab);
            let (asks, plain) = (id("t_update_ui_plan"), id("t_nvim"));
            let mut rows = sorted(&shot, ROW);
            rows.sort();
            let mut want = vec![asks.clone(), plain.clone()];
            want.sort();
            assert_eq!(rows, want);
            let top = |id: &str| shot.bounds_of(id).y;
            assert!(top("panel.search") < top("panel.pinned.header"));
            assert!(shot.bounds_of("panel.pinned").bottom() < top("panel.attention.header"));
            assert!(shot.has_id(&format!("panel.pinned.row.glyph:{asks}")), "its sign");
            assert!(!shot.has_id(&format!("panel.pinned.row.glyph:{plain}")));
            for section in ["panel.attention.row:", "panel.agents.row:"] {
                assert!(shot.has_id(&format!("{section}{asks}")), "{section}");
                assert_eq!(sorted(&shot, section).len(), sorted(&none, section).len(), "{section}");
            }
        },
    );
}

/// AC-PANEL-59: a click on a row shows its terminal; a row dragged, or moved with the keys, stays there, also
/// when it is pinned again.
#[test]
fn ac_panel_59_a_pinned_row_is_opened_and_moved() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    for name in ["one", "two", "three"] {
        app.new_tab_and_run(&format!("echo {name}"), name);
    }
    let ids = app.read(|r, cx| r.tab_ids(cx));
    for tab in &ids {
        home.cli(&["terminal", "pin", tab], &[]);
    }
    let shown = |app: &mut App| sorted(&app.driver.layout(), ROW);
    app.wait("three pins", |a| shown(a).len() == 3);
    let first = shown(&mut app);
    let row = |tab: &str| format!("{ROW}{tab}");
    app.driver.click(&row(&first[0]));
    let front = app.read(|r, _| r.active_tab().map(str::to_owned));
    assert_eq!(front.as_ref(), Some(&first[0]));

    // The last one to the top: the line shows where, letting go puts it there.
    let to = app.driver.layout().bounds_of(&row(&first[0]));
    let from = app.driver.hold(&row(&first[2]));
    app.driver.drag_to((from.0, from.1 - 8.0)).drag_to((from.0, to.y + 2.0));
    assert!(app.driver.layout().has_id("panel.pinned.landing"));
    app.driver.release((from.0, to.y + 2.0));
    let moved = [&first[2], &first[0], &first[1]].map(Clone::clone);
    assert_eq!(shown(&mut app), moved);
    assert!(!app.driver.layout().has_id("panel.pinned.landing"));
    let front = app.read(|r, _| r.active_tab().map(str::to_owned));
    assert_eq!(front.as_ref(), Some(&first[0]), "a drag opens nothing");

    // Down with the keys; at the end it stays.
    focus_row(&mut app, &row(&first[2]));
    app.driver
        .keys("ctrl-shift-down")
        .keys("ctrl-shift-down")
        .keys("ctrl-shift-down");
    assert_eq!(shown(&mut app), first);
    app.driver.keys("ctrl-shift-up");
    let kept = [&first[0], &first[2], &first[1]].map(Clone::clone);
    assert_eq!(shown(&mut app), kept);
    // What comes from the core later changes nothing about it.
    home.cli(&["terminal", "unpin", &first[2]], &[]);
    app.wait("two pins", |a| shown(a).len() == 2);
    home.cli(&["terminal", "pin", &first[2]], &[]);
    app.wait("three pins", |a| shown(a).len() == 3);
    assert_eq!(shown(&mut app), kept);
}

/// Tab goes on until `id` has the focus.
pub(crate) fn focus_row(app: &mut App, id: &str) {
    for _ in 0..60 {
        focus_next(&mut app.driver);
        if app.driver.layout().focus() == Some(id) {
            return;
        }
    }
    panic!("Tab never reached {id}");
}
