//! Pinned tabs in the strip (AC-TABS-43) and the tab of a file among the others (AC-FILES-06), against a real core.

use zookeepr_app::vm::tabs::PAGE;

use crate::conn::{App, Home};
use crate::harness::{Backend, Scenario};
use crate::tab_menu::choose;

/// A window whose strip has room for every tab, whatever the shell of the system calls itself: a scrolled one is drawn elsewhere.
pub(crate) fn wide(home: &Home) -> App {
    App::open_in(
        vec![home.spec()],
        None,
        Default::default(),
        Backend::NoGpu,
        (1800.0, 600.0),
    )
}

/// The strip from left to right: ids, the page as [`PAGE`].
pub(crate) fn strip(app: &mut App) -> Vec<String> {
    let drawn = app.driver.layout_as_known();
    let tabs = app.read(|r, cx| r.strip_tabs(cx));
    let ids: Vec<String> = tabs.iter().map(|tab| tab.id.clone()).collect();
    // As drawn: each begins where the one before ends.
    for pair in tabs.windows(2) {
        let [a, b] = [&pair[0], &pair[1]].map(|tab| drawn.bounds_of(&tab.element_id()));
        assert!((a.right() - b.x).abs() < 0.5, "{} {}", pair[0].id, pair[1].id);
    }
    assert!(tabs.iter().filter(|tab| tab.active).count() <= 1);
    ids
}

#[test]
fn ac_tabs_43_a_pinned_tab_stands_first_and_loses_its_place_with_the_pin() {
    let mut home = Home::new();
    let mut app = wide(&home);
    app.connected(&mut home);
    for name in ["one", "two", "three"] {
        app.new_tab_and_run(&format!("echo {name}"), name);
    }
    let ids = strip(&mut app);
    let [a, b, c] = [0, 1, 2].map(|at| ids[at].clone());
    let pin = |id: &str| format!("tabs.tab.pin:{id}");
    app.driver.right_click(&format!("tabs.tab:{b}"));
    choose(&mut app, "tab.pin");
    app.wait("the pinned one first", |x| strip(x) == [&b, &a, &c].map(String::clone));
    let layout = app.driver.layout();
    assert!(layout.has_id(&pin(&b)) && !layout.has_id(&format!("tabs.tab.close:{b}")));
    assert!(!layout.has_id(&pin(&c)));
    let listed = |home: &Home| -> Vec<String> {
        let list = home.cli(&["terminal", "list"], &[]);
        let ids = list.as_array().expect("a list").iter();
        ids.map(|t| t["id"].as_str().expect("an id").to_owned()).collect()
    };
    assert_eq!(listed(&home), strip(&mut app), "the core has the same order");
    // By an agent too, behind the one that was pinned before.
    home.cli(&["terminal", "pin", &c], &[]);
    app.wait("the second pinned one", |x| strip(x) == [&b, &c, &a].map(String::clone));

    // The pin itself takes it away; the tab stands behind those that keep theirs.
    app.driver.click(&pin(&b));
    app.wait("the pin to go", |x| strip(x) == [&c, &b, &a].map(String::clone));
    assert_eq!(listed(&home), strip(&mut app));

    // Closing the others leaves what is pinned.
    app.driver.right_click(&format!("tabs.tab:{a}"));
    choose(&mut app, "tab.close_others");
    app.wait("the others to close", |x| strip(x) == [&c, &a].map(String::clone));
}

#[test]
fn ac_files_06_the_tab_of_a_file_stands_beside_the_terminal_it_was_opened_from() {
    let mut home = Home::new();
    let mut app = wide(&home);
    app.connected(&mut home);
    for name in ["one", "two", "three"] {
        app.new_tab_and_run(&format!("echo {name} > {name}.txt; echo {name}"), name);
    }
    let ids = strip(&mut app);
    let [a, b, c] = [0, 1, 2].map(|at| ids[at].clone());
    app.driver.keys("ctrl-shift-g");
    let open = |app: &mut App, from: &str, file: &str| {
        app.driver.click(&format!("tabs.tab:{from}"));
        let row = format!("files.tree.row:{file}");
        app.wait("the file", |x| x.driver.layout().has_id(&row));
        app.driver.click(&row);
        app.wait("the page", |x| x.driver.layout().has_id("page"));
    };
    open(&mut app, &a, "one.txt");
    assert_eq!(strip(&mut app), [&a, PAGE, &b, &c].map(str::to_owned));
    let close = |app: &mut App| app.driver.layout().has_id("tabs.page.close");
    app.driver.hover("page");
    assert!(close(&mut app), "it is in front");
    app.driver.click(&format!("tabs.tab:{c}"));
    app.driver.hover("term");
    assert!(!close(&mut app), "another one is");
    app.driver.hover("tabs.page");
    assert!(close(&mut app));

    // `Ctrl+Tab` passes it where it stands.
    app.driver.click(&format!("tabs.tab:{a}")).keys("ctrl-tab");
    assert!(app.driver.layout().has_id("page"));
    app.driver.keys("ctrl-tab");
    assert_eq!(
        app.read(|r, _| r.active_tab().map(str::to_owned)).as_deref(),
        Some(b.as_str())
    );
    assert!(!app.driver.layout().has_id("page"));

    // Its menu is its file's, and closes it; right-click and `Enter` do not.
    app.driver.right_click("tabs.page");
    let drawn = app.driver.layout();
    let mut rows: Vec<_> = drawn
        .ids
        .iter()
        .filter(|row| row.id.starts_with("palette.row:"))
        .collect();
    rows.sort_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y));
    let ids: Vec<&str> = rows
        .iter()
        .map(|row| row.id.trim_start_matches("palette.row:"))
        .collect();
    assert!(ids.contains(&"file.copy_path"), "{ids:?}");
    assert_eq!(ids.last(), Some(&"tab.close"));
    choose(&mut app, "tab.close");
    assert_eq!(strip(&mut app), [&a, &b, &c].map(String::clone));

    open(&mut app, &c, "two.txt");
    assert_eq!(strip(&mut app), [&a, &b, &c, PAGE].map(str::to_owned));
    app.driver.click("tabs.page.close");
    assert_eq!(strip(&mut app), [&a, &b, &c].map(String::clone));
}

#[test]
fn ac_tabs_43_the_number_stands_at_the_edge_and_pinned_tabs_before_what_scrolls() {
    let mut driver = Scenario::new("s-tab-pinned").open();
    let shot = driver.layout();
    let [pinned, viewport, more, add] =
        ["tabs.pinned", "tabs.viewport", "tabs.more.right", "tabs.add"].map(|id| shot.bounds_of(id));
    assert_eq!((pinned.right(), more.right()), (viewport.x, viewport.right()));
    assert!(add.x >= more.right());
    shot.assert_absent("tabs.more.left");
    let nvim = shot.strip_tabs()[0].id.clone();
    shot.assert_inside(&nvim, "tabs.pinned");

    // Scrolled to the end nothing is to the right, but the number stays there for those to the left.
    for _ in 0..12 {
        driver.wheel("tabs.viewport", -400.0);
    }
    let end = driver.layout();
    end.assert_absent("tabs.more.left");
    assert_eq!(end.bounds_of("tabs.more.right").right(), viewport.right());
    assert_eq!(end.bounds_of(&nvim), shot.bounds_of(&nvim));
}

#[test]
fn ac_files_06_the_tab_of_a_file_behind_another_is_muted_and_has_no_cross() {
    let shot = Scenario::new("s-tab-page").open().layout();
    let (agent, page) = (shot.strip_tabs()[0].bounds, shot.bounds_of("tabs.page"));
    assert!((agent.right() - page.x).abs() < 0.5);
    shot.assert_absent("tabs.page.close");
}
