//! What an action is about: what the user saw when he chose it. The tab, the row or the environment stays the one he pointed at,
//! whatever is in front, wherever the keyboard was before, and wherever he goes before the core has answered.

use zookeepr_app::vm::conn_state::Phase;
use zookeepr_app::vm::tabs::PAGE;

use crate::conn::{App, Home};
use crate::env_switch::{FAKE, switch, two_envs};
use crate::harness::render::Driver;
use crate::harness::{Backend, Scenario, fake_core::real_id};
use crate::state::{Bridge, kill_bridge, spec_through};
use crate::tab_menu::choose;
use crate::tab_pins::{strip, wide};
use crate::{menus, pal, tree};

pub(crate) const FILE: &str = "files.tree.row:one.txt";

/// Runs action `id`, as a shortcut does.
pub(crate) fn act(app: &mut App, id: &str) -> bool {
    let (root, window) = (app.root.clone(), app.driver.window);
    let ran = app
        .driver
        .cx
        .update_window(window, |_, window, cx| {
            root.update(cx, |r, cx| r.hand(cx).run_action(id, window, cx))
        })
        .expect("the window");
    app.driver.cx.run_until_parked();
    ran
}

pub(crate) fn active(app: &mut App) -> Option<String> {
    app.read(|r, _| r.active_tab().map(str::to_owned))
}

pub(crate) fn editing(app: &mut App) -> bool {
    app.read(|r, _| r.edit_modal().is_some())
}

pub(crate) fn listed(home: &Home) -> Vec<String> {
    let list = home.cli(&["terminal", "list"], &[]);
    let ids = list.as_array().expect("a list").iter();
    ids.map(|t| t["id"].as_str().expect("an id").to_owned()).collect()
}

/// The palette's rows with nothing typed: id and title.
fn palette(app: &mut App) -> Vec<(String, String)> {
    app.driver.keys("ctrl-shift-p");
    let rows = app.read(|r, cx| {
        let items = r.palette().expect("the palette").read(cx).palette().items().to_vec();
        items
            .iter()
            .map(|row| (row.id.to_string(), row.title.to_string()))
            .collect()
    });
    app.driver.keys("escape");
    rows
}

/// Every worktree: its id and its folder.
pub(crate) fn worktrees(app: &mut App) -> Vec<(String, String)> {
    app.read(|r, cx| {
        let all = r.projects().read(cx).tree().worktrees().iter();
        all.map(|w| (w.id.as_str().to_owned(), w.path.as_str().to_owned()))
            .collect()
    })
}

/// Tabs `one` and `two` with the file `one.txt` in front, opened from the first.
pub(crate) fn file_in_front(home: &mut Home) -> (App, [String; 2]) {
    let mut app = wide(home);
    app.connected(home);
    for name in ["one", "two"] {
        app.new_tab_and_run(&format!("echo {name} > {name}.txt; echo {name}"), name);
    }
    let ids = strip(&mut app);
    app.driver.click(&format!("tabs.tab:{}", ids[0])).keys("ctrl-shift-g");
    app.wait("the file", |a| a.driver.layout().has_id(FILE));
    app.driver.click(FILE);
    app.wait("the page", |a| a.driver.layout().has_id("page"));
    let [a, b] = [0, 1].map(|at| ids[at].clone());
    assert_eq!(strip(&mut app), [&a, PAGE, &b].map(str::to_owned));
    (app, [a, b])
}

/// AC-TABS-34: with a file in front, a tab's menu is still about its tab.
#[test]
fn a_tabs_menu_means_its_tab_behind_a_file_too() {
    let mut home = Home::new();
    let (mut app, [a, b]) = file_in_front(&mut home);
    let tab = format!("tabs.tab:{b}");
    app.driver.right_click(&tab);
    choose(&mut app, "tab.rename");
    assert!(editing(&mut app));
    app.driver.keys("ctrl-a").type_text("logs").keys("enter");
    app.wait("the name", |_| {
        home.cli(&["terminal", "list"], &[])[1]["title"] == "logs"
    });
    app.driver.right_click(&tab);
    choose(&mut app, "tab.close");
    app.wait("the tab to go", |a| strip(a).len() == 2);
    assert_eq!(strip(&mut app), [a.as_str(), PAGE]);
}

/// AC-TABS-34: with a file in front the palette is about the file's tab, which has no pin, name or folder, not about the
/// terminal behind it.
#[test]
fn the_palette_means_no_tab_behind_a_file() {
    let mut home = Home::new();
    let (mut app, [a, b]) = file_in_front(&mut home);
    let rows = palette(&mut app);
    for id in [
        "tab.pin",
        "tab.rename",
        "tab.copy_path",
        "tab.to_worktree",
        "agent.restart",
    ] {
        assert!(!rows.iter().any(|(row, _)| row == id), "{id}");
        assert!(!act(&mut app, id), "{id}");
    }
    assert!(act(&mut app, "tab.close"));
    assert_eq!(strip(&mut app), [&a, &b].map(String::clone), "the file's");
    let rows = palette(&mut app);
    assert!(rows.iter().any(|(row, _)| row == "tab.pin"));
    // The row pressed last in the sidebar is meant while the keyboard is there, and not from the terminal.
    assert!(!rows.iter().any(|(row, _)| row == "file.copy_path"));
}

/// AC-TABS-39: the tabs beside the chosen one close, wherever the user is by the time the core has answered, and nothing where
/// he went.
#[test]
fn close_others_means_the_tabs_beside_it_when_it_was_chosen() {
    let mut home = Home::new();
    let mut app = wide(&home);
    app.connected(&mut home);
    for name in ["one", "two", "three"] {
        app.new_tab_and_run(&format!("echo {name}"), name);
    }
    let first = strip(&mut app);
    let here = app.read(|r, cx| r.selected_worktree(cx)).expect("a worktree");
    home.add_project();
    app.wait("both", |a| worktrees(a).len() == 2);
    let there = worktrees(&mut app).into_iter().map(|(id, _)| id).find(|id| *id != here);
    let there = there.expect("the other");
    app.driver.click(&format!("panel.tree.row:{there}"));
    for name in ["four", "five"] {
        app.new_tab_and_run(&format!("echo {name}"), name);
    }
    let second = strip(&mut app);

    // From its row in the panel: his worktree is another one.
    home.cli(&["terminal", "pin", &first[1]], &[]);
    let row = format!("panel.pinned.row:{}", first[1]);
    app.wait("the row", |a| a.driver.layout().has_id(&row));
    app.driver.right_click(&row);
    choose(&mut app, "tab.close_others");
    let left = [&first[1], &second[0], &second[1]].map(String::clone);
    app.wait("those beside it to close", |_| {
        let mut now = listed(&home);
        now.sort_by_key(|id| left.iter().position(|of| of == id));
        now == left
    });
    assert_eq!(strip(&mut app), second, "he stays where he is");

    // He goes to the other worktree before the core has told what runs.
    let (root, window) = (app.root.clone(), app.driver.window);
    let went = app.driver.cx.update_window(window, |_, window, cx| {
        root.update(cx, |r, cx| {
            assert!(r.hand(cx).run_action("tab.close_others", window, cx));
            r.hand(cx).open_worktree(&here, window, cx);
        })
    });
    went.expect("the window");
    app.wait("the other to close", |_| listed(&home).len() == 2);
    assert_eq!(strip(&mut app), [first[1].as_str()]);
    assert!(listed(&home).contains(&second[1]), "the one that was in front stays");
    assert!(!app.read(|r, cx| r.dialog(cx).is_some()));
}

fn current(d: &mut Driver) -> (String, String) {
    let root = tree::root_of(d);
    d.cx.update(|cx| {
        let tree = root.read(cx).projects().read(cx).tree();
        let w = tree.selected().expect("a worktree");
        (w.id.as_str().to_owned(), w.path.as_str().to_owned())
    })
}

fn copied(d: &mut Driver, typed: &str) -> Option<String> {
    d.keys("ctrl-shift-p").type_text(typed).keys("enter");
    d.cx.update(|cx| cx.read_from_clipboard()).and_then(|item| item.text())
}

/// AC-TREE-29: the palette is about the current worktree, not about the row clicked last; about the row of the tree only
/// while the keyboard is on it.
#[test]
fn the_palette_means_the_current_worktree_and_not_the_row_clicked_last() {
    let mut d = Scenario::new("c3-main").backend(Backend::NoGpu).open();
    let clicked = real_id("base-c3", "w_fix_pty");
    d.click(&format!("panel.tree.row:{clicked}"));
    let (_, left) = current(&mut d);
    d.keys("ctrl-shift-]");
    let (now, path) = current(&mut d);
    assert_ne!(now, clicked);
    assert_eq!(copied(&mut d, "copy path of worktree"), Some(path));
    // The question names the same one.
    d.keys("ctrl-shift-p").type_text("remove worktree").keys("enter");
    let root = tree::root_of(&mut d);
    let body = d.cx.update(|cx| root.read(cx).dialog_body(cx).map(str::to_owned));
    let name = d.cx.update(|cx| {
        let tree = root.read(cx).projects().read(cx).tree();
        tree.selected().map(|w| w.display_name().to_owned())
    });
    let (body, name) = (body.expect("asked"), name.expect("a name"));
    assert!(body.contains(&name), "{body} {name}");
    d.keys("escape");

    // With the keyboard in the tree it is that row's.
    d.keys("ctrl-shift-e");
    for _ in 0..40 {
        if pal::cursor(&mut d).is_some_and(|key| key.ui_key() == clicked) {
            break;
        }
        d.keys("up");
    }
    assert_eq!(copied(&mut d, "copy path of worktree"), Some(left.clone()));

    // A row's menu is about the row, and leaves nothing behind when it closes.
    d.keys("escape").click("term");
    d.right_click(&format!("panel.tree.row:{clicked}"));
    menus::choose(&mut d, "worktree.copy_path");
    let text = d.cx.update(|cx| cx.read_from_clipboard()).and_then(|item| item.text());
    assert_eq!(text, Some(left));
    d.right_click(&format!("panel.tree.row:{clicked}")).keys("escape");
    let (_, path) = current(&mut d);
    assert_eq!(copied(&mut d, "copy path of worktree"), Some(path));
}

/// The palette is about the worktree it was opened over: when that goes, the palette does too.
#[test]
fn the_palette_goes_with_the_worktree_it_was_opened_over() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    let here = app.read(|r, cx| r.selected_worktree(cx)).expect("a worktree");
    home.add_project();
    app.wait("both", |a| worktrees(a).len() == 2);
    let other = worktrees(&mut app).into_iter().map(|(id, _)| id).find(|id| *id != here);
    app.driver
        .click(&format!("panel.tree.row:{}", other.expect("the other")));
    app.driver.keys("ctrl-shift-p").type_text("copy path of worktree");
    home.cli(&["project", "remove", "project", "--force"], &[]);
    app.wait("one", |a| worktrees(a).len() == 1);
    assert!(app.read(|r, _| r.palette().is_none()));
    assert!(pal::terminal_focused(&mut app.driver));
}

/// Two projects, the second one's worktree current with a tab where `tab`: the project that stays, its worktree and that tab.
pub(crate) fn beside_one_that_goes(home: &mut Home, tab: bool) -> (App, String, String) {
    let mut app = wide(home);
    app.connected(home);
    app.new_tab_and_run("echo one", "one");
    let here = app.read(|r, cx| r.selected_worktree(cx)).expect("a worktree");
    home.add_project();
    app.wait("both", |a| worktrees(a).len() == 2);
    let other = worktrees(&mut app).into_iter().map(|(id, _)| id).find(|id| *id != here);
    app.driver
        .click(&format!("panel.tree.row:{}", other.expect("the other")));
    if tab {
        app.new_tab_and_run("echo two", "two");
    }
    let project = app.read(|r, cx| {
        let tree = r.projects().read(cx).tree();
        let of = tree.worktrees().iter().find(|w| w.id.as_str() == here);
        of.expect("its worktree").project.as_str().to_owned()
    });
    (app, project, here)
}

pub(crate) fn typed(app: &mut App) -> Option<String> {
    app.read(|r, cx| Some(r.palette()?.read(cx).palette().query().to_owned()))
}

/// AC-MENU-05: a menu stays while what it belongs to does, also when the current worktree or the tab in front goes by itself,
/// and is still about its own row.
#[test]
fn a_menu_stays_when_something_else_goes() {
    for tab in [false, true] {
        let mut home = Home::new();
        let (mut app, project, here) = beside_one_that_goes(&mut home, tab);
        app.driver.hover(&format!("panel.tree.row:{project}"));
        app.driver.click(&format!("panel.tree.row.actions.more:{project}"));
        assert!(app.read(|r, _| r.menu().is_some()));
        home.cli(&["project", "remove", "project", "--force"], &[]);
        app.wait("one", |a| worktrees(a).len() == 1);
        app.driver.capture();
        assert!(app.read(|r, _| r.menu().is_some()), "with a tab: {tab}");
        choose(&mut app, "project.rename");
        assert!(editing(&mut app));
        app.driver.keys("escape");

        // That of a tab in the strip, when another tab ends; and it goes with its own.
        app.new_tab_and_run("echo three", "three");
        let ends = active(&mut app).expect("a tab");
        let stays = strip(&mut app).into_iter().find(|id| *id != ends).expect("the first");
        app.driver.right_click(&format!("tabs.tab:{stays}"));
        for (id, open) in [(ends, true), (stays, false)] {
            home.cli(&["terminal", "close", &id, "--force"], &[]);
            app.wait("the tab to go", |a| !strip(a).contains(&id));
            app.driver.capture();
            assert_eq!(app.read(|r, _| r.menu().is_some()), open);
        }

        app.driver.right_click(&format!("panel.tree.row:{here}"));
        assert!(app.read(|r, _| r.menu().is_some()));
        home.cli(&["project", "remove", &project, "--force"], &[]);
        app.wait("none", |a| worktrees(a).is_empty());
        app.driver.capture();
        assert!(app.read(|r, _| r.menu().is_none()), "its row went");
    }
}

/// What he is typing stays when the tab in front ends by itself or the current worktree goes; what is about them goes with them.
#[test]
fn what_is_typed_stays_when_something_else_goes() {
    let mut home = Home::new();
    let (mut app, project, _) = beside_one_that_goes(&mut home, true);
    let two = active(&mut app).expect("a tab");
    app.new_tab_and_run("echo three", "three");
    let three = active(&mut app).expect("a tab");
    let close = |app: &mut App, home: &Home, id: &str| {
        home.cli(&["terminal", "close", id, "--force"], &[]);
        app.wait("the tab to go", |a| !strip(a).iter().any(|tab| tab == id));
    };

    // The Edit window of a project; that of the tab itself goes.
    app.driver.right_click(&format!("panel.tree.row:{project}"));
    choose(&mut app, "project.rename");
    app.driver.keys("ctrl-a").type_text("sho");
    close(&mut app, &home, &three);
    app.driver.type_text("p").keys("enter");
    app.wait("the name", |_| {
        let list = home.cli(&["project", "list"], &[]);
        list.as_array()
            .is_some_and(|all| all.iter().any(|p| p["alias"] == "shop"))
    });
    app.new_tab_and_run("echo four", "four");
    let four = active(&mut app).expect("a tab");
    app.driver.right_click(&format!("tabs.tab:{four}"));
    choose(&mut app, "tab.rename");
    assert!(editing(&mut app));
    close(&mut app, &home, &four);
    assert!(!editing(&mut app));

    // A step of the palette; the list of commands is about the tab in front.
    assert!(act(&mut app, "project.add"));
    app.driver.type_text("ab");
    close(&mut app, &home, &two);
    app.driver.type_text("c");
    assert!(typed(&mut app).is_some_and(|text| text.ends_with("abc")));
    home.cli(&["project", "remove", "project", "--force"], &[]);
    app.wait("one", |a| worktrees(a).len() == 1);
    app.driver.type_text("d");
    assert!(typed(&mut app).is_some_and(|text| text.ends_with("abcd")));
    app.driver.keys("escape").keys("ctrl-shift-p");
    let one = active(&mut app).expect("the first tab");
    close(&mut app, &home, &one);
    assert_eq!(typed(&mut app), None);
}

/// AC-TABS-45: a hidden environment is no place to go back to, until it is shown again.
#[test]
fn back_does_not_lead_into_a_hidden_environment() {
    let (mut app, _native, _fake) = two_envs();
    app.new_tab_and_run("echo n", "n");
    switch(&mut app, FAKE);
    app.new_tab_and_run("echo f", "f");
    switch(&mut app, "native");
    app.driver.capture();
    assert!(app.read(|r, cx| r.handles("nav.back", cx)));
    switch(&mut app, FAKE);
    assert!(act(&mut app, "env.hide"));
    let back = app.driver.layout().ids_matching("tabs.back")[0].clone();
    assert!(back.disabled, "the arrow says so");
    assert!(!act(&mut app, "nav.back"));
    assert_eq!(
        app.read(|r, _| r.selected_env().map(str::to_owned)).as_deref(),
        Some("native")
    );
}

/// AC-PAL-28: `Last used` has the environment that was chosen, whatever stands in its place on the rail now.
#[test]
fn an_environment_used_last_is_the_same_after_the_rail_was_ordered() {
    let (mut app, _native, _fake) = two_envs();
    app.driver
        .keys("ctrl-shift-p")
        .type_text("environment: fake")
        .keys("enter");
    let chosen = palette(&mut app).swap_remove(0);
    assert_eq!(chosen.1, "Environment: Fake");
    pal::walk_to(&mut app.driver, &format!("rail.env:{FAKE}"));
    app.driver.keys("alt-up");
    let order = app.read(|r, cx| r.rail_envs(cx).into_iter().map(|env| env.id).collect::<Vec<_>>());
    assert_eq!(order, [FAKE, "native"]);
    assert_eq!(palette(&mut app).swap_remove(0), chosen);
}

/// AC-TABS-38, AC-TABS-43: a tab opened beside a pinned one stands behind the pinned ones from the first moment on.
#[test]
fn a_tab_opened_from_a_pinned_one_never_stands_between_them() {
    let mut home = Home::new();
    let mut app = wide(&home);
    app.connected(&mut home);
    for name in ["one", "two", "three"] {
        app.new_tab_and_run(&format!("echo {name}"), name);
    }
    let ids = strip(&mut app);
    for id in &ids[..2] {
        home.cli(&["terminal", "pin", id], &[]);
    }
    app.wait("the pins", |a| {
        a.read(|r, _| r.terminals().iter().filter(|t| t.pinned).count()) == 2
    });
    app.driver.click(&format!("tabs.tab:{}", ids[0]));
    let (root, window) = (app.root.clone(), app.driver.window);
    let at_once = app.driver.cx.update_window(window, |_, window, cx| {
        root.update(cx, |r, cx| {
            r.hand(cx).run_action("tab.new", window, cx);
        });
    });
    at_once.expect("the window");
    let at_once = app.read(|r, cx| r.strip_tabs(cx));
    assert_eq!(at_once.len(), 4);
    assert_eq!(
        [&at_once[0].id, &at_once[1].id, &at_once[3].id],
        [&ids[0], &ids[1], &ids[2]]
    );
    app.wait("the terminal", |a| active(a).is_some_and(|id| id.starts_with("t_")));
    let new = active(&mut app).expect("the new one");
    let want = [&ids[0], &ids[1], &new, &ids[2]].map(String::clone);
    app.wait("the core to know the place", |_| listed(&home) == want);
    assert_eq!(strip(&mut app), want);
    // And the next one moves where he moves it.
    app.driver.click(&format!("tabs.tab:{}", ids[2]));
    assert!(act(&mut app, "tab.move_left"));
    let want = [&ids[0], &ids[1], &ids[2], &new].map(String::clone);
    // The core's answer may come before its list, which the strip then takes.
    app.wait("the core to follow", |a| listed(&home) == want && strip(a) == want);
}

/// Drags the last tab before the one left of it; it stays there, for the core too.
fn drag_last_one_left(app: &mut App, home: &Home) {
    let before = strip(app);
    assert_eq!(
        listed(home).iter().filter(|id| before.contains(id)).count(),
        before.len()
    );
    let [onto, moved] = [2, 1].map(|from_end| before[before.len() - from_end].clone());
    let at = app.driver.hold(&format!("tabs.tab:{moved}"));
    let to = app.driver.layout().bounds_of(&format!("tabs.tab:{onto}"));
    app.driver
        .drag_to((at.0 - 10.0, at.1))
        .drag_to((to.x + 4.0, at.1))
        .release((to.x + 4.0, at.1));
    let mut want = before.clone();
    want.swap(before.len() - 2, before.len() - 1);
    assert_eq!(strip(app), want);
    app.wait("the core to follow", |_| {
        let mut now = listed(home);
        now.retain(|id| want.contains(id));
        now == want
    });
    app.driver.capture();
    assert_eq!(strip(app), want);
}

/// AC-TABS-43: a pinned tab that comes from another worktree, or back, stands first in the core too, so that a drag of
/// another goes where it is let go.
#[test]
fn a_pinned_tab_that_moved_or_came_back_stands_first_in_the_core_too() {
    let mut home = Home::new();
    let mut app = wide(&home);
    app.connected(&mut home);
    app.in_project();
    // Nothing runs in it: the sign of a command that ended would widen it in the middle of a drag.
    app.driver.keys("ctrl-shift-t").keys("enter");
    app.wait("the tab", |a| active(a).is_some_and(|id| id.starts_with("t_")));
    let one = active(&mut app).expect("a tab");
    home.cli(&["terminal", "pin", &one], &[]);
    let other = home.add_project();
    let other = other.to_str().expect("UTF-8");
    app.wait("both", |a| worktrees(a).len() == 2);
    for _ in 0..3 {
        home.cli(&["terminal", "new", "--cwd", other], &[]);
    }
    let there = worktrees(&mut app).into_iter().find(|(_, path)| path == other);
    let there = there.expect("the other").0;
    app.driver.right_click(&format!("tabs.tab:{one}"));
    choose(&mut app, "tab.to_worktree");
    app.driver.keys("enter").click(&format!("panel.tree.row:{there}"));
    app.wait("four", |a| strip(a).len() == 4);
    assert_eq!((&listed(&home)[0], &strip(&mut app)[0]), (&one, &one));
    drag_last_one_left(&mut app, &home);

    app.driver.click(&format!("tabs.tab:{one}")).keys("ctrl-shift-w");
    app.wait("three", |a| strip(a).len() == 3);
    assert!(act(&mut app, "tab.reopen"));
    app.wait("four again", |a| {
        let tabs = strip(a);
        tabs.len() == 4 && tabs.iter().all(|id| id.starts_with("t_"))
    });
    let back = active(&mut app).expect("the one that is back");
    assert_eq!((&listed(&home)[0], &strip(&mut app)[0]), (&back, &back));
    drag_last_one_left(&mut app, &home);
}

/// AC-FILES-06: the file closed last comes back, also after a look at another environment.
#[test]
fn a_closed_file_comes_back_after_a_visit_elsewhere() {
    let (mut app, _native, _fake) = two_envs();
    app.new_tab_and_run("echo one > one.txt; echo one", "one");
    app.new_tab_and_run("echo two", "two");
    act(&mut app, "tab.close");
    app.wait("one tab", |a| a.read(|r, cx| r.tab_ids(cx)).len() == 1);
    app.driver.keys("ctrl-shift-g");
    app.wait("the file", |a| a.driver.layout().has_id(FILE));
    app.driver.click(FILE);
    app.wait("the page", |a| a.driver.layout().has_id("page"));
    act(&mut app, "tab.close");
    assert!(!app.driver.layout().has_id("page"));
    switch(&mut app, FAKE);
    switch(&mut app, "native");
    assert!(act(&mut app, "tab.reopen"));
    app.wait("the page", |a| a.driver.layout().has_id("page"));
}

/// Ends the connection through `bridge` and waits until the app knows; none begins before [`Bridge::restore`].
pub(crate) fn lose(app: &mut App, bridge: &Bridge) {
    bridge.cut();
    for (_, pid) in app.read(|r, _| r.bridge_pids()) {
        kill_bridge(pid);
    }
    app.wait("the loss", |a| a.phase() != Some(Phase::Connected));
}

/// AC-MODAL-46: saved without a connection the Edit window stays, says so and keeps what was typed; saved again once the core is
/// back, it is there.
#[test]
fn a_name_saved_without_a_connection_is_not_lost() {
    let mut home = Home::new();
    let bridge = Bridge::new();
    let mut app = App::open_envs(vec![spec_through(&home, &bridge)], None);
    app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    let one = active(&mut app).expect("a tab");
    app.driver.right_click(&format!("tabs.tab:{one}"));
    choose(&mut app, "tab.rename");
    app.driver.keys("ctrl-a").type_text("logs");
    lose(&mut app, &bridge);
    app.driver.keys("enter");
    let told = app.read(|r, cx| {
        let edit = r.edit_modal()?.read(cx).edit();
        edit.error().map(str::to_owned)
    });
    assert!(
        told.is_some_and(|why| why.contains("is not connected")),
        "it stays and says so"
    );
    bridge.restore();
    app.driver.advance(std::time::Duration::from_secs(5));
    app.connected(&mut home);
    app.driver.keys("enter");
    assert!(!editing(&mut app));
    app.wait("the name", |_| {
        home.cli(&["terminal", "list"], &[])[0]["title"] == "logs"
    });
}
