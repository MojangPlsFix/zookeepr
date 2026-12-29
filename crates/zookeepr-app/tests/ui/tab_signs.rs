//! What a tab says of a terminal without an agent, against a real core and shell: how its command goes (AC-TABS-41) and that it
//! printed something nobody looked at (AC-TABS-42).

use std::time::Duration;

use zookeepr_app::vm::command_sign::CommandSign::{self, Failed, Runs, Worked};

use crate::conn::{App, Home};

/// The sign tab `tab` shows.
fn sign(app: &mut App, tab: &str) -> Option<CommandSign> {
    let tabs = app.read(|r, cx| r.strip_tabs(cx));
    let sign = tabs.into_iter().find(|t| t.id == tab)?.command;
    let drawn = app.driver.layout().has_id(&format!("tabs.tab.command:{tab}"));
    assert_eq!(drawn, sign.is_some());
    sign
}

/// Past the time in which a shell only draws its first screen.
const STARTED: Duration = Duration::from_secs(11);

#[test]
fn ac_tabs_41_a_tab_shows_how_its_command_goes() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    let tab = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("a tab");
    let goes = |app: &mut App, line: &str, want: CommandSign| {
        app.driver.type_text(line).keys("enter");
        app.wait(&format!("{want:?}"), |a| sign(a, &tab) == Some(want));
    };
    app.wait("the first command", |a| sign(a, &tab) == Some(Worked));
    let (fails, runs) = if cfg!(windows) {
        ("cmd /c exit 3", "ping -n 600 127.0.0.1")
    } else {
        ("(exit 3)", "cat")
    };
    goes(&mut app, fails, Failed(3));
    if cfg!(windows) {
        // A cmdlet has no code of its own, and not that of the program before it.
        goes(&mut app, "Get-Item C:\\no-such-file", Failed(1));
        goes(&mut app, fails, Failed(3));
    }
    goes(&mut app, runs, Runs);
    // Ctrl+C is the user's: it neither worked nor failed.
    app.driver.keys("ctrl-c");
    app.wait("the sign to go", |a| sign(a, &tab).is_none());
    goes(&mut app, "echo well", Worked);
}

#[test]
fn ac_tabs_42_a_dot_says_that_a_tab_printed_something() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    app.new_tab_and_run("echo two", "two");
    let ids = app.read(|r, cx| r.tab_ids(cx));
    let (first, second) = (ids[0].clone(), ids[1].clone());
    let dot = |id: &str| format!("tabs.tab.fresh:{id}");
    app.driver.advance(STARTED);
    app.driver.hover("term");
    let say = |home: &Home, id: &str, text: &str| {
        home.cli(&["terminal", "send", id, &format!("echo {text}")], &[]);
    };
    let width = |app: &mut App| app.driver.layout().bounds_of(&format!("tabs.tab:{first}")).w;
    app.wait("its first command's sign", |a| sign(a, &first).is_some());
    let before = width(&mut app);
    say(&home, &second, "seen");
    say(&home, &first, "news");
    app.wait("the dot", |a| a.driver.layout().has_id(&dot(&first)));
    assert_eq!(width(&mut app), before, "nothing in the strip moves");
    assert!(!app.driver.layout().has_id(&dot(&second)), "the tab in front has none");

    app.driver.click(&format!("tabs.tab:{first}"));
    assert!(!app.driver.layout().has_id(&dot(&first)), "it was looked at");
    app.driver.click(&format!("tabs.tab:{second}"));
    app.driver.hover("term");
    assert!(!app.driver.layout().has_id(&dot(&first)));
}
