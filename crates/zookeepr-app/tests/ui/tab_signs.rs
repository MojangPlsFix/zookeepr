//! What a tab says of a terminal without an agent, against a real core and shell: how its command goes, as an agent's tab says how
//! the agent does (AC-TABS-41).

use std::time::Duration;

use zookeepr_app::vm::commands::ARC_MS;
use zookeepr_app::vm::tabs::TabStatus::{self, Done, Error, Working};

use crate::conn::{App, Home};
use crate::harness::Spec;
use crate::stat::{focus, turning_arcs};

/// The sign of tab `tab` and what its tooltip adds.
fn sign(app: &mut App, tab: &str) -> Option<(TabStatus, Option<String>)> {
    let drawn = app.driver.layout_as_known();
    let tabs = app.read(|r, cx| r.strip_tabs(cx));
    let tab = tabs.into_iter().find(|t| t.id == tab)?;
    let drawn = drawn.has_id(&format!("tabs.tab.glyph:{}", tab.id));
    assert_eq!(drawn, tab.status.is_some());
    Some((tab.status?, tab.msg))
}

#[test]
fn ac_tabs_41_a_command_shows_as_an_agent_does() {
    assert_eq!(
        Spec::get().raw["motion"]["command_arc_ms"].as_integer(),
        Some(ARC_MS as i64)
    );
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    focus(&mut app.driver);
    app.new_tab_and_run("echo one", "one");
    app.new_tab_and_run("echo two", "two");
    let ids = app.read(|r, cx| r.tab_ids(cx));
    let [behind, front] = [0, 1].map(|at| ids[at].clone());
    app.driver.hover("term");
    let say = |home: &Home, id: &str, text: &str| {
        home.cli(&["terminal", "send", id, text], &[]);
    };
    let (fails, runs) = if cfg!(windows) {
        ("cmd /c exit 3", "ping -n 600 127.0.0.1")
    } else {
        ("(exit 3)", "cat")
    };
    let failed = |code: i32| Some((Error, Some(format!("Exit code {code}"))));

    // Behind another tab a result stays until it is looked at.
    say(&home, &behind, fails);
    app.wait("the error", |a| sign(a, &behind) == failed(3));
    if cfg!(windows) {
        // A cmdlet has no code of its own, and not that of the program before it.
        say(&home, &behind, "Get-Item C:\\no-such-file");
        app.wait("the cmdlet's", |a| sign(a, &behind) == failed(1));
    }
    say(&home, &behind, "echo well");
    app.wait("the tick", |a| sign(a, &behind) == Some((Done, None)));
    app.driver.click(&format!("tabs.tab:{behind}"));
    app.wait("the tick to go", |a| sign(a, &behind).is_none());
    app.driver.click(&format!("tabs.tab:{front}"));
    app.driver.hover("term");
    app.driver.layout();
    assert_eq!(sign(&mut app, &behind), None, "he saw it");

    // What runs has the arc of an agent that works, once it takes a while, in the tab in front too.
    assert!(turning_arcs(&mut app.driver).is_empty());
    app.driver.type_text(runs).keys("enter");
    let waits = |a: &mut App| a.read(|r, _| r.arc_waits());
    app.wait("the core to tell of it", waits);
    assert_eq!(sign(&mut app, &front), None, "not at once");
    app.driver.advance(Duration::from_millis(ARC_MS));
    app.wait("the arc", |a| sign(a, &front) == Some((Working, None)));
    let arcs = turning_arcs(&mut app.driver);
    let glyph = app.driver.layout().bounds_of(&format!("tabs.tab.glyph:{front}"));
    assert_eq!(arcs.len(), 1);
    assert!(glyph.contains_point(arcs[0].center()));

    // Ctrl+C is the user's: it neither worked nor failed. Nor is there a sign for what ends before his eyes.
    app.driver.keys("ctrl-c");
    app.wait("the arc to go", |a| sign(a, &front).is_none());
    app.new_tab_and_run("echo three", "three");
    assert_eq!(sign(&mut app, &front), None);
}
