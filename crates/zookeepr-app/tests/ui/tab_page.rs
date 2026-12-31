//! The tab of a file is a tab to the hands as well (AC-FILES-06): it goes where the user puts it and stays there. Against a real
//! core, whose order of the terminals it never changes.

use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, Point, px};
use zookeepr_app::vm::tabs::PAGE;

use crate::conn::{App, Home};
use crate::harness::Backend;
use crate::menus;
use crate::tab_menu::choose;
use crate::tab_pins::{strip, wide};

const FILE: &str = "files.tree.row:one.txt";

/// Reads `one.txt` from the sidebar.
fn read(app: &mut App) {
    if !app.driver.layout().has_id("files") {
        app.driver.keys("ctrl-shift-g");
    }
    app.wait("the file", |x| x.driver.layout().has_id(FILE));
    app.driver.click(FILE);
    app.wait("the page", |x| x.driver.layout().has_id("page"));
}

/// Three terminals, the file read from the first.
fn opened(home: &mut Home) -> (App, [String; 3]) {
    let mut app = wide(home);
    app.connected(home);
    app.in_project();
    for name in ["one", "two"] {
        let file = home.root.join("fakehome/work").join(name).with_extension("txt");
        std::fs::write(file, name).expect("a file");
    }
    // Nothing runs in them: the sign of a command that ended would widen a tab in the middle of a drag.
    for count in 1..=3 {
        app.driver.keys("ctrl-shift-t");
        app.wait("the tab", |x| {
            let tabs = strip(x);
            tabs.len() == count && tabs.iter().all(|id| id.starts_with("t_"))
        });
    }
    let ids = strip(&mut app);
    let [a, b, c] = [0, 1, 2].map(|at| ids[at].clone());
    app.driver.click(&format!("tabs.tab:{a}"));
    read(&mut app);
    assert_eq!(
        strip(&mut app),
        [&a, PAGE, &b, &c].map(str::to_owned),
        "beside its terminal"
    );
    (app, [a, b, c])
}

fn element(tab: &str) -> String {
    match tab {
        PAGE => "tabs.page".to_owned(),
        tab => format!("tabs.tab:{tab}"),
    }
}

/// Drags tab `tab` onto the place of tab `to`.
fn drag(app: &mut App, tab: &str, to: &str) {
    let (from, to) = (
        app.driver.bounds_now(&element(tab)),
        app.driver.bounds_now(&element(to)),
    );
    let y = from.y + from.h / 2.0;
    let grab = 20.0;
    // Its left edge onto the other's where it goes left, the right ones onto each other where it goes right.
    let x = if to.x < from.x { to.x } else { to.right() - from.w } + grab;
    app.driver.hold_at((from.x + grab, y));
    for step in [from.x + grab + 8.0, (from.x + x) / 2.0, x] {
        app.driver.drag_to((step, y));
    }
    app.driver.release((x, y));
}

fn listed(home: &Home) -> Vec<String> {
    let list = home.cli(&["terminal", "list"], &[]);
    let ids = list.as_array().expect("a list").iter();
    ids.map(|t| t["id"].as_str().expect("an id").to_owned()).collect()
}

fn close(app: &mut App, home: &Home, tab: &str) {
    home.cli(&["terminal", "close", tab, "--force"], &[]);
    app.wait("the tab to go", |x| !strip(x).iter().any(|id| id == tab));
}

#[test]
fn ac_files_06_the_page_is_dragged_and_stays_where_it_is_put() {
    let mut home = Home::new();
    let (mut app, [a, b, c]) = opened(&mut home);
    let is = |app: &mut App, want: &[&str]| assert_eq!(strip(app), want);

    drag(&mut app, PAGE, &c);
    is(&mut app, &[&a, &b, &c, PAGE]);
    drag(&mut app, PAGE, &a);
    is(&mut app, &[PAGE, &a, &b, &c]);
    drag(&mut app, PAGE, &b);
    is(&mut app, &[&a, &b, PAGE, &c]);
    assert!(app.driver.layout().has_id("page"), "it is still in front");
    // Others go past it, and past each other.
    drag(&mut app, &c, &a);
    is(&mut app, &[&c, &a, &b, PAGE]);
    drag(&mut app, &c, PAGE);
    is(&mut app, &[&a, &b, PAGE, &c]);
    app.wait("the core's order", |_| listed(&home) == [&a, &b, &c].map(String::clone));

    // One that is pinned goes past it, which stays beside its neighbour.
    drag(&mut app, PAGE, &b);
    is(&mut app, &[&a, PAGE, &b, &c]);
    home.cli(&["terminal", "pin", &c], &[]);
    app.wait("the pinned one first", |x| strip(x) == [&c, &a, PAGE, &b]);
    drag(&mut app, PAGE, &c);
    is(&mut app, &[&c, PAGE, &a, &b]);
    home.cli(&["terminal", "unpin", &c], &[]);
    app.wait("no pin", |x| !x.driver.layout().has_id(&format!("tabs.tab.pin:{c}")));
    is(&mut app, &[&c, PAGE, &a, &b]);

    // The one beside it closes: the next one on the left counts, and it was the last then.
    drag(&mut app, PAGE, &a);
    is(&mut app, &[&c, &a, PAGE, &b]);
    close(&mut app, &home, &a);
    is(&mut app, &[&c, PAGE, &b]);
    close(&mut app, &home, &c);
    is(&mut app, &[PAGE, &b]);
    app.driver.click(&element(&b));
    app.new_tab_and_run("echo four", "four");
    let four = listed(&home)[1].clone();
    is(&mut app, &[PAGE, &b, &four]);

    // Another file takes its place there, whichever terminal is in front.
    app.driver.click("files.tree.row:two.txt");
    app.wait("the other file", |x| x.driver.layout().has_id("page"));
    is(&mut app, &[PAGE, &b, &four]);
}

/// Without a terminal it was behind every one that came later.
#[test]
fn ac_files_06_a_page_opened_without_a_terminal_is_not_pushed_to_the_end() {
    let mut home = Home::new();
    let mut app = wide(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo one > one.txt; echo one", "one");
    let one = strip(&mut app)[0].clone();
    close(&mut app, &home, &one);
    read(&mut app);
    assert_eq!(strip(&mut app), [PAGE]);
    app.new_tab_and_run("echo two", "two");
    app.new_tab_and_run("echo three", "three");
    let ids = listed(&home);
    assert_eq!(strip(&mut app), [PAGE, &ids[0], &ids[1]]);
}

#[test]
fn ac_files_06_the_keys_and_the_others_take_the_page_for_a_tab() {
    let mut home = Home::new();
    let (mut app, [a, b, c]) = opened(&mut home);
    let run = |app: &mut App, action: &str| {
        let root = app.root.clone();
        let window = app.driver.window;
        let ran = app.driver.cx.update_window(window, |_, window, cx| {
            root.update(cx, |root, cx| root.hand(cx).run_action(action, window, cx))
        });
        assert!(ran.expect("a window"), "{action}");
        app.driver.cx.run_until_parked();
    };
    let front = |app: &mut App| {
        let tabs = app.read(|r, cx| r.strip_tabs(cx));
        tabs.into_iter().find(|tab| tab.active).expect("one in front").id
    };

    // `Move tab` moves it, and a terminal past it; `Ctrl+Tab` goes as they stand.
    run(&mut app, "tab.move_right");
    assert_eq!(strip(&mut app), [&a, &b, PAGE, &c]);
    run(&mut app, "tab.move_left");
    app.driver.click(&element(&a));
    run(&mut app, "tab.move_right");
    assert_eq!(strip(&mut app), [PAGE, &a, &b, &c]);
    assert_eq!(listed(&home), [&a, &b, &c].map(String::clone), "the core heard nothing");
    for (keys, want) in [
        ("ctrl-shift-tab", PAGE),
        ("ctrl-shift-tab", &c),
        ("ctrl-tab", PAGE),
        ("ctrl-tab", &a),
    ] {
        app.driver.keys(keys);
        assert_eq!(front(&mut app), want, "{keys}");
    }

    // The middle button closes it, and it comes back where it stood.
    app.driver.click(&element(&b));
    let at = app.driver.bounds_now("tabs.page").center();
    let position = Point {
        x: px(at.0),
        y: px(at.1),
    };
    app.driver.dispatch(PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Middle,
        position,
        click_count: 1,
        ..Default::default()
    }));
    app.driver.dispatch(PlatformInput::MouseUp(MouseUpEvent {
        button: MouseButton::Middle,
        position,
        click_count: 1,
        ..Default::default()
    }));
    assert_eq!(strip(&mut app), [&a, &b, &c].map(String::clone));
    app.driver.keys("ctrl-shift-r");
    app.wait("the page", |x| x.driver.layout().has_id("page"));
    assert_eq!(strip(&mut app), [PAGE, &a, &b, &c]);

    // `Close other tabs` on another one closes it too, and on it the others.
    app.driver.right_click(&element(&b));
    choose(&mut app, "tab.close_others");
    app.wait("one left", |x| strip(x) == [b.clone()]);
    app.driver.click(FILE);
    app.wait("the page again", |x| strip(x) == [b.as_str(), PAGE]);
    app.driver.right_click("tabs.page");
    choose(&mut app, "tab.close_others");
    app.wait("the page alone", |x| strip(x) == [PAGE]);
    assert!(app.driver.layout().has_id("page"));
    assert!(listed(&home).is_empty());
    app.driver.right_click("tabs.page");
    let rows = menus::ids(&mut app.driver);
    assert!(rows.contains(&"tab.close".to_owned()), "{rows:?}");
    assert!(
        !rows.contains(&"tab.close_others".to_owned()),
        "there are none: {rows:?}"
    );
}

/// The next start has the tab again, where it stood and behind the terminal; one that was closed does not come back.
#[test]
fn ac_files_06_the_page_comes_back_at_the_next_start() {
    let mut home = Home::new();
    let (mut app, [a, b, c]) = opened(&mut home);
    drag(&mut app, PAGE, &b);
    let again = |app: App, home: &mut Home| {
        let mut app = app;
        let ui = app.read(|r, _| r.ui_state().clone());
        drop(app);
        let mut app = App::open_as_left(
            ui,
            vec![home.spec()],
            None,
            Default::default(),
            Backend::NoGpu,
            (1800.0, 600.0),
        );
        app.connected(home);
        app.wait("the terminals", |x| x.read(|r, cx| r.tab_ids(cx).len()) == 3);
        app
    };
    let mut app = again(app, &mut home);
    app.wait("its tab", |x| strip(x) == [&a, &b, PAGE, &c]);
    assert!(!app.driver.layout().has_id("page"), "the terminal is in front");
    app.driver.click("tabs.page");
    app.wait("the file", |x| x.driver.layout().has_id("page.code"));
    app.driver.keys("ctrl-shift-w");
    let mut app = again(app, &mut home);
    app.driver.layout();
    assert_eq!(strip(&mut app), [a, b, c]);
}
