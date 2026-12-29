//! A tab's menu and its pin through the root against a real core of its own (AC-TABS-34, AC-PANEL-59): from the strip, from
//! the row in the panel and from the palette, by pointer and by key.

use crate::{
    conn::{App, Home},
    panel_pinned::focus_row,
};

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
fn choose(app: &mut App, id: &str) {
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
    let row = |id: &str| format!("panel.pinned.row:{id}");
    assert!(!has(&mut app, "panel.pinned"), "nothing is pinned");

    // The tab that is not in front.
    app.driver.right_click(&format!("tabs.tab:{first}"));
    assert_eq!(titles(&mut app), ["Close tab", "Rename tab…", "Pin tab"]);
    assert_eq!(app.read(|r, _| r.active_tab().map(str::to_owned)), Some(second.clone()));
    choose(&mut app, "tab.pin");
    app.wait("the pinned row", |a| has(a, &row(&first)));
    assert!(!has(&mut app, &row(&second)));
    let listed = home.cli(&["terminal", "list"], &[]);
    assert_eq!(listed[0]["pinned"], true, "{listed}");

    // From its row, by the pointer and by the menu key.
    app.driver.right_click(&row(&first));
    assert_eq!(titles(&mut app).last().map(String::as_str), Some("Unpin tab"));
    app.driver.keys("escape");
    focus_row(&mut app, &row(&first));
    app.driver.keys("shift-f10");
    assert_eq!(titles(&mut app).last().map(String::as_str), Some("Unpin tab"));
    choose(&mut app, "tab.pin");
    app.wait("the section to go", |a| !has(a, "panel.pinned"));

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
        home.cli(&["terminal", "list"], &[])[0]["title"] == "logs"
    });
    app.driver.right_click(&format!("tabs.tab:{first}"));
    choose(&mut app, "tab.close");
    app.wait("the tab to close", |a| {
        a.read(|r, cx| r.tab_ids(cx)) == [second.as_str()]
    });
}

/// AC-RESUME-47: `Restart agent` stands in the menu of an agent's tab alone; one that works is asked about first, and comes
/// back in the same tab.
#[test]
fn an_agent_is_restarted_from_its_tabs_menu() {
    let mut home = Home::new();
    home.fake_claude_launch("emit 7501 state=working app=claude-code\nprint up\nwait ctl\n");
    let mut app = App::open(&home);
    app.connected(&mut home);
    let project = home.add_project();
    let cwd = project.to_str().expect("UTF-8");
    let shell = app.cli(&home, &["terminal", "new", "--focus", "--cwd", cwd]);
    let shell = shell["id"].as_str().expect("its id").to_owned();
    let spawned = app.cli(&home, &["agent", "spawn", "claude", "--focus", "--cwd", cwd]);
    let tab = spawned["terminal"]["id"].as_str().expect("its id").to_owned();
    let state = |a: &mut App| {
        let state = |t: &zookeepr_proto::msg::TerminalInfo| (t.running, t.status.as_ref().and_then(|s| s.state));
        a.read(|r, _| r.terminals().iter().find(|t| t.id.as_str() == tab).map(state))
    };
    app.wait("the working agent", |a| {
        state(a) == Some((true, Some(zookeepr_proto::model::Shown::Working)))
    });
    let restart = ("agent.restart".to_owned(), "Restart agent".to_owned());
    app.driver.right_click(&format!("tabs.tab:{shell}"));
    assert!(!menu(&mut app).contains(&restart), "a shell");
    app.driver.keys("escape");

    app.driver.right_click(&format!("tabs.tab:{tab}"));
    assert!(menu(&mut app).contains(&restart));
    choose(&mut app, "agent.restart");
    app.wait("the question", |a| has(a, "dialog"));
    let asked = app.read(|r, cx| r.dialog(cx).cloned()).expect("asked");
    assert_eq!(asked.title, "Restart a working agent?");
    assert!(
        asked.body.starts_with("Claude Code is still working in "),
        "{}",
        asked.body
    );
    app.driver.click("dialog.btn:action");
    app.wait("the agent back", |a| a.screen().is_some_and(|s| s.contains("resumed")));
    assert_eq!(app.read(|r, cx| r.tab_ids(cx)), [shell, tab]);
}
