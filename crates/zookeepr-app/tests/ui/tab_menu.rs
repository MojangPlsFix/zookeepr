//! A tab's menu and its pin through the root against a real core of its own (AC-TABS-34, AC-PANEL-59): from the strip, from
//! the row in the panel and from the palette, by pointer and by key.

use crate::{
    conn::{App, Home},
    menus,
    panel_pinned::focus_row,
};

/// The rows of the open menu: id and title.
fn menu(app: &mut App) -> Vec<(String, String)> {
    menus::open(&mut app.driver).expect("the menu").0
}

fn titles(app: &mut App) -> Vec<String> {
    menus::titles(&mut app.driver)
}

/// Chooses the row `id` of the open menu.
pub(crate) fn choose(app: &mut App, id: &str) {
    menus::choose(&mut app.driver, id);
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
    let all = ["Edit…", "Copy path", "Pin", "Close others", "Close"];
    assert_eq!(titles(&mut app), all);
    assert_eq!(app.read(|r, _| r.active_tab().map(str::to_owned)), Some(second.clone()));
    choose(&mut app, "tab.pin");
    app.wait("the pinned row", |a| has(a, &row(&first)));
    assert!(!has(&mut app, &row(&second)));
    let listed = home.cli(&["terminal", "list"], &[]);
    assert_eq!(listed[0]["pinned"], true, "{listed}");

    // From its row, by the pointer and by the menu key.
    app.driver.right_click(&row(&first));
    assert!(titles(&mut app).contains(&"Unpin".to_owned()));
    app.driver.keys("escape");
    focus_row(&mut app, &row(&first));
    app.driver.keys("shift-f10");
    assert!(titles(&mut app).contains(&"Unpin".to_owned()));
    choose(&mut app, "tab.pin");
    app.wait("the section to go", |a| !has(a, "panel.pinned"));

    // The palette is about the tab in front.
    app.driver.keys("ctrl-shift-p").type_text("pin tab");
    let found = app.read(|r, cx| {
        let palette = r.palette().expect("the palette").read(cx).palette();
        let row = palette.items().iter().find(|row| row.id == "tab.pin");
        row.map(|row| row.title.to_string())
    });
    assert_eq!(found.as_deref(), Some("Pin tab"));
    app.driver.click("palette.row:tab.pin");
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
    // One the shell of each system starts as a program.
    let (program, busy) = if cfg!(windows) {
        ("ping", "ping -n 600 127.0.0.1")
    } else {
        ("sleep", "sleep 1000")
    };
    app.new_tab_and_run(&format!("echo runs; {busy}"), "runs");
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
    // As wide as a tab gets, which an elevated console's are by themselves: of the last one a part is in sight.
    for id in &now {
        home.cli(
            &[
                "terminal",
                "rename",
                id,
                r"Administrator: C:\Program Files\PowerShell\7\pwsh.exe",
            ],
            &[],
        );
    }
    app.wait("the wide tabs", |a| {
        a.driver.layout().strip_tabs().iter().all(|tab| tab.bounds.w == 200.0)
    });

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
    let rows = app.read(|r, cx| {
        let palette = r.palette().expect("the worktrees").read(cx).palette();
        palette.items().iter().map(|row| row.id.to_string()).collect::<Vec<_>>()
    });
    assert_eq!(rows.len(), 1, "the one it is in is no place to go: {rows:?}");
    app.driver.click(&format!("palette.row:{}", rows[0]));
    app.wait("the tab to go", |a| ids(a) == [&before[0], &new].map(String::clone));
    let list = home.cli(&["terminal", "list", "--worktree", &place], &[]);
    assert_eq!(
        (&list[0]["id"], &list[0]["running"]),
        (&before[1].as_str().into(), &true.into())
    );

    // One question for what runs beside it, and the tab that stays comes to the front.
    app.wait("the program in front", |_| {
        let list = home.cli(&["terminal", "list"], &[]);
        let front = list[1]["foreground"].as_str().unwrap_or_default();
        front.to_ascii_lowercase().starts_with(program)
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
