//! A tab's menu and its pin through the root against a real core of its own (AC-TABS-34, AC-PANEL-59): from the strip, from
//! the row in the panel and from the palette, by pointer and by key.

use crate::conn::{App, Home};

/// The rows of the open palette: id and title.
fn menu(app: &mut App) -> Vec<(String, String)> {
    app.read(|r, cx| {
        let palette = r.palette().expect("the menu").read(cx).palette();
        let rows = palette.results().iter().map(|r| &palette.items()[r.index]);
        rows.map(|item| (item.id.to_string(), item.title.to_string())).collect()
    })
}

fn titles(app: &mut App) -> Vec<String> {
    menu(app).into_iter().map(|(_, title)| title).collect()
}

/// Chooses the row `id` of the open menu.
pub(crate) fn choose(app: &mut App, id: &str) {
    app.driver.click(&format!("palette.row:{id}"));
}

fn has(app: &mut App, id: &str) -> bool {
    app.driver.layout().has_id(id)
}

#[test]
fn ac_tabs_34_a_tab_is_pinned_from_its_menu_and_named_there() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    app.new_tab_and_run("echo two", "two");
    let ids = app.read(|r, cx| r.tab_ids(cx));
    let (first, second) = (ids[0].clone(), ids[1].clone());
    let row = |id: &str| format!("panel.agents.row:{id}");
    assert!(!has(&mut app, "panel.agents"), "plain terminals are no agents");

    // The tab that is not in front.
    app.driver.right_click(&format!("tabs.tab:{first}"));
    let all = [
        "Rename tab…",
        "Copy path of tab",
        "Pin tab",
        "Close other tabs",
        "Close tab",
    ];
    assert_eq!(titles(&mut app), all);
    assert_eq!(app.read(|r, _| r.active_tab().map(str::to_owned)), Some(second.clone()));
    choose(&mut app, "tab.pin");
    app.wait("the pinned row", |a| has(a, &row(&first)));
    assert!(!has(&mut app, &row(&second)));
    let listed = home.cli(&["terminal", "list"], &[]);
    assert_eq!(listed[0]["pinned"], true, "{listed}");

    // From its row, by the pointer and by the menu key.
    app.driver.right_click(&row(&first));
    assert!(titles(&mut app).contains(&"Unpin tab".to_owned()));
    app.driver.keys("escape");
    app.driver.keys("ctrl-shift-a").keys("shift-f10");
    assert_eq!(titles(&mut app).last().map(String::as_str), Some("Unpin tab"));
    choose(&mut app, "tab.pin");
    app.wait("the row to go", |a| !has(a, &row(&first)));

    // The palette is about the tab in front.
    app.driver.keys("ctrl-shift-p").type_text("pin tab");
    let found = menu(&mut app).into_iter().find(|(id, _)| id == "tab.pin");
    assert_eq!(found.map(|(_, title)| title).as_deref(), Some("Pin tab"));
    choose(&mut app, "tab.pin");
    app.wait("the row of the tab in front", |a| has(a, &row(&second)));

    // Renaming and closing from a menu mean its tab, not the one in front.
    app.driver.right_click(&format!("tabs.tab:{first}"));
    choose(&mut app, "tab.rename");
    app.driver.keys("ctrl-a").type_text("logs").keys("enter");
    app.wait("the name", |_| {
        let list = home.cli(&["terminal", "list"], &[]);
        let mut tabs = list.as_array().expect("a list").iter();
        tabs.any(|t| t["id"] == first.as_str() && t["title"] == "logs")
    });
    app.driver.right_click(&format!("tabs.tab:{first}"));
    choose(&mut app, "tab.close");
    app.wait("the tab to close", |a| {
        a.read(|r, cx| r.tab_ids(cx)) == [second.as_str()]
    });
}

/// AC-TABS-38, 39, 40: a new tab stands behind the one it was opened from, for the core too; the others close with one
/// question; the path of a tab is copied; and a tab goes to another worktree with its program running on.
#[test]
fn ac_tabs_38_39_40_a_tab_beside_another_the_others_closed_and_one_moved() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    app.new_tab_and_run("echo two", "two");
    let ids = |app: &mut App| app.read(|r, cx| r.tab_ids(cx));
    let before = ids(&mut app);
    app.driver.click(&format!("tabs.tab:{}", before[0]));
    app.new_tab_and_run("echo runs; sleep 1000", "runs");
    let now = ids(&mut app);
    let new = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("the new tab");
    assert_eq!(now, [&before[0], &new, &before[1]].map(String::clone));
    let listed = |home: &Home| -> Vec<String> {
        let list = home.cli(&["terminal", "list"], &[]);
        let ids = list
            .as_array()
            .expect("a list")
            .iter()
            .map(|t| t["id"].as_str().expect("an id").to_owned());
        ids.collect()
    };
    app.wait("the core to know the place", |_| listed(&home) == now);

    app.driver.right_click(&format!("tabs.tab:{}", before[1]));
    choose(&mut app, "tab.copy_path");
    let copied = app
        .driver
        .cx
        .update(|cx| cx.read_from_clipboard())
        .and_then(|item| item.text());
    let folder = home.cli(&["terminal", "list"], &[])[2]["cwd"]
        .as_str()
        .map(str::to_owned);
    assert_eq!(copied, folder);

    // There is one other worktree now.
    let other = home.state().parent().expect("a home").join("other");
    std::fs::create_dir_all(&other).expect("a folder");
    let added = home.cli(&["project", "add", &other.to_string_lossy(), "--folder"], &[]);
    let place = added["root"].as_str().expect("a root").to_owned();
    app.wait("the new project", |a| {
        a.read(|r, cx| r.projects().read(cx).tree().worktrees().len() == 2)
    });
    app.driver.right_click(&format!("tabs.tab:{}", before[1]));
    choose(&mut app, "tab.to_worktree");
    let rows = menu(&mut app);
    assert_eq!(rows.len(), 1, "the one it is in is no place to go: {rows:?}");
    choose(&mut app, &rows[0].0);
    app.wait("the tab to go", |a| ids(a) == [&before[0], &new].map(String::clone));
    let list = home.cli(&["terminal", "list", "--worktree", &place], &[]);
    assert_eq!(
        (&list[0]["id"], &list[0]["running"]),
        (&before[1].as_str().into(), &true.into())
    );

    // One question for what runs beside it, and the tab that stays comes to the front.
    app.wait("the program in front", |_| {
        home.cli(&["terminal", "list"], &[])[1]["foreground"] == "sleep"
    });
    app.driver.right_click(&format!("tabs.tab:{}", before[0]));
    choose(&mut app, "tab.close_others");
    app.wait("the question", |a| has(a, "dialog"));
    assert_eq!(ids(&mut app).len(), 2, "nothing closes before the answer");
    app.driver.click("dialog.btn:action");
    app.wait("the other tab to close", |a| ids(a) == [before[0].as_str()]);
    assert_eq!(
        app.read(|r, _| r.active_tab().map(str::to_owned)).as_deref(),
        Some(before[0].as_str())
    );
}
