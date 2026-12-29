//! The project tree in the user's order by dragging (AC-TREE-27), the project's name that stays on top while its rows
//! scroll by (AC-TREE-26), and full screen (AC-KEY-19).

use crate::{
    agents::core_key,
    conn::{App, Home},
    harness::{Scenario, case, fake_core::real_id, render::Driver},
    tree::row_keys,
};

/// AC-TREE-27: a project dragged below another stays there; the line shows where before it is let go, and a drag folds nothing.
#[test]
fn ac_tree_27_a_project_is_dragged_to_its_place() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    let ids = ["one", "two", "three"].map(|name| {
        let dir = home.state().join(name);
        std::fs::create_dir_all(&dir).expect("a folder");
        let made = home.cli(&["project", "add", "--folder", dir.to_str().expect("UTF-8")], &[]);
        made["id"].as_str().unwrap_or_else(|| panic!("{made}")).to_owned()
    });
    let projects = |a: &mut App| {
        let mut keys = row_keys(&mut a.driver);
        keys.retain(|key| ids.contains(key));
        keys
    };
    app.wait("three projects", |a| projects(a).len() == 3);
    assert_eq!(projects(&mut app), ids);
    let rows = row_keys(&mut app.driver);

    let row = |id: &str| format!("panel.tree.row:{id}");
    let last = app.driver.layout().bounds_of(&row(rows.last().expect("rows")));
    let from = app.driver.hold(&row(&ids[0]));
    let to = (from.0, last.bottom() - 2.0);
    app.driver.drag_to((from.0, from.1 + 8.0)).drag_to(to);
    assert!(app.driver.layout().has_id("panel.tree.landing"));
    app.driver.release(to);
    app.wait("the new order", |a| {
        projects(a) == [ids[1].clone(), ids[2].clone(), ids[0].clone()]
    });
    assert_eq!(row_keys(&mut app.driver).len(), rows.len(), "nothing folded");
    let listed = home.cli(&["project", "list"], &[]);
    let order: Vec<&str> = listed
        .as_array()
        .expect("projects")
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect();
    assert_eq!(order, [&ids[1], &ids[2], &ids[0]]);
}

/// AC-TREE-26 (s-panel-sections): scrolled into zookeepr's worktrees its name stands on top; a click there folds it, which shows
/// its row where it is, and at the start of the list there is no second one.
#[test]
fn ac_tree_26_the_projects_name_stays_on_top() {
    case(
        "ac_tree_26_the_projects_name_stays_on_top",
        Some("AC-TREE-26"),
        "s-panel-sections",
        "interact",
        || {
            let mut d = Scenario::new("s-panel-sections").open();
            let key = core_key("s-panel-sections");
            assert!(!d.layout().has_id("panel.tree.on_top"));
            d.wheel("panel.tree", -60.0);
            let shot = d.layout();
            let (list, name) = (shot.bounds_of("panel.tree.list"), shot.bounds_of("panel.tree.on_top"));
            assert!((list.y - name.y).abs() <= 1.0, "{name:?} on top of {list:?}");
            let before = row_keys(&mut d).len();
            d.click("panel.tree.on_top");
            assert!(row_keys(&mut d).len() < before, "folded");
            let project = format!("panel.tree.row:{}", real_id(&key, "p_zookeepr"));
            assert!(d.layout().has_id(&project));
        },
    );
}

/// AC-KEY-19 (c3-main): F11 fills the screen and gives it back; there are no caption buttons meanwhile.
#[test]
fn ac_key_19_f11_fills_the_screen() {
    case(
        "ac_key_19_f11_fills_the_screen",
        Some("AC-KEY-19"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let full = |d: &mut Driver| {
                let full = d.cx.update_window(d.window, |_, window, _| window.is_fullscreen());
                (full.expect("window open"), d.layout().has_id("tabs.ctl:close"))
            };
            assert_eq!(full(&mut d), (false, true));
            d.keys("f11");
            assert_eq!(full(&mut d), (true, false));
            d.keys("f11");
            assert_eq!(full(&mut d), (false, true));
        },
    );
}
