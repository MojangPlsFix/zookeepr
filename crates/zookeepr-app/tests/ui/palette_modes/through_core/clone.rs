//! AC-STATE-30 to 32 against a real core and git's own server on this machine: `Add project…` clones an address.

use std::path::{Path, PathBuf};

use zookeepr_app::vm::palette::{ADD_PROJECT_PLACEHOLDER, Mode, Step};
use zookeepr_app::vm::remove::NoticeKind;
use zookeepr_testkit::git_server::{GitServer, Mood};

use super::{add_project, git, palette_of, with_root};
use crate::conn::{App, Home};
use crate::env_switch::{FAKE, switch, two_envs};

/// A server with the repository `ada/zoo` in `home`: one whose half is a lot.
fn server(home: &Home) -> GitServer {
    let seed = home.root.join("seed");
    std::fs::create_dir_all(&seed).expect("seed");
    git(&seed, &["init", "-q", "-b", "main"]);
    let mut n = 1u64;
    let noise = std::iter::repeat_with(|| {
        n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        n.to_be_bytes()
    });
    let noise: Vec<u8> = noise.take(1 << 16).flatten().collect();
    std::fs::write(seed.join("noise.bin"), noise).expect("noise");
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-q", "-m", "one"]);
    let served = home.root.join("srv/ada/zoo.git");
    std::fs::create_dir_all(served.parent().expect("a folder")).expect("srv");
    git(&seed, &["clone", "-q", "--bare", ".", &served.to_string_lossy()]);
    GitServer::start(&home.root.join("srv"))
}

/// The projects' folder in the core's home, with the project `app` in it.
fn projects(home: &Home) -> PathBuf {
    let projects = home.root.join("fakehome").join("projects");
    std::fs::create_dir_all(projects.join("app")).expect("projects");
    projects
}

/// The titles of the rows.
fn rows(app: &mut App) -> Vec<String> {
    let title = |p: &zookeepr_app::vm::palette::Palette| {
        let rows = p.results().iter().map(|r| p.items()[r.index].title.to_string());
        rows.collect()
    };
    palette_of(app).as_ref().map(title).unwrap_or_default()
}

fn type_address(app: &mut App, address: &str) {
    assert!(with_root(app, |r, w, cx| r.run_action("project.add", w, cx)));
    app.driver.type_text(address);
}

/// The text of the bar of a running clone.
fn bar(app: &mut App) -> Option<String> {
    let shown = app.driver.text_dump().strings();
    shown.into_iter().find(|line| line.starts_with("Cloning"))
}

fn notice(app: &mut App) -> Option<(NoticeKind, String)> {
    app.read(|r, _| r.notice().map(|n| (n.kind, n.text.clone())))
}

fn shown_project(app: &mut App) -> Option<String> {
    app.read(|r, cx| {
        let path = r.projects().read(cx).tree().selected()?.path.as_str().to_owned();
        Path::new(&path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    })
}

/// A real window's app with the project `app`, connected.
fn open() -> (App, Home, GitServer, PathBuf) {
    let mut home = Home::new();
    let server = server(&home);
    let projects = projects(&home);
    let mut app = App::open(&home);
    app.connected(&mut home);
    add_project(&mut app, &projects.join("app"));
    (app, home, server, projects)
}

#[test]
fn ac_state_30_one_enter_clones_an_address_and_opens_it() {
    let (mut app, _home, server, projects) = open();
    server.mood(Mood::StopsHalfway);
    assert!(with_root(&mut app, |r, w, cx| r.run_action("project.add", w, cx)));
    let placeholder = palette_of(&mut app)
        .expect("the step")
        .mode()
        .placeholder()
        .into_owned();
    assert_eq!(placeholder, ADD_PROJECT_PLACEHOLDER);
    // Enter at once: it waits for the folder.
    app.driver.type_text(&server.url("ada/zoo.git")).keys("enter");
    app.wait("the clone's bar with git's percentage", |a| {
        bar(a).is_some_and(|text| text.starts_with("Cloning zoo… ") && text.ends_with('%'))
    });
    assert!(palette_of(&mut app).is_none());
    app.new_tab_and_run("echo usable", "usable");
    server.mood(Mood::Serves);
    app.wait("the project", |a| shown_project(a).as_deref() == Some("zoo"));
    app.wait("the end of the bar", |a| bar(a).is_none());
    assert_eq!(notice(&mut app), None);
    assert!(
        projects.join("zoo/noise.bin").is_file(),
        "beside the project added last"
    );

    // It is there now: the row adds it, and another folder can still be chosen.
    type_address(&mut app, &server.url("ada/zoo"));
    let add = format!("Add {}", projects.join("zoo").display());
    app.wait("the row that adds", |a| {
        rows(a)
            .first()
            .is_some_and(|row| add.ends_with(row.trim_start_matches("Add ~")))
    });
    app.driver.keys("down enter");
    let step = palette_of(&mut app).expect("the folder step");
    assert!(
        matches!(step.mode(), Mode::Text(Step::CloneTo { .. })),
        "{:?}",
        step.mode()
    );
    let other = projects.join("zoo two");
    app.driver
        .keys("ctrl-a")
        .type_text(&other.to_string_lossy())
        .keys("enter");
    app.wait("the second", |a| shown_project(a).as_deref() == Some("zoo two"));
}

#[test]
fn ac_state_31_a_clone_goes_on_elsewhere_and_is_cancelled() {
    let (mut app, native, _fake) = two_envs();
    let server = server(&native);
    let projects = projects(&native);
    add_project(&mut app, &projects.join("app"));
    server.mood(Mood::StopsHalfway);
    type_address(&mut app, &server.url("ada/zoo"));
    app.driver.keys("enter");
    app.wait("the bar", |a| bar(a).is_some());
    switch(&mut app, FAKE);
    assert_eq!(bar(&mut app), None, "it is the other environment's");
    switch(&mut app, "native");
    assert!(bar(&mut app).is_some());
    app.driver.click("term.clone.action:Cancel");
    app.wait("the end of the bar", |a| bar(a).is_none());
    assert_eq!(notice(&mut app), None, "nobody has to be told");
    let left = || {
        let entries = std::fs::read_dir(&projects).expect("projects");
        entries.map(|e| e.expect("entry").file_name()).collect::<Vec<_>>()
    };
    app.wait("nothing left", |_| left() == ["app"]);

    // One that fails meanwhile is told on the way back.
    server.mood(Mood::Silent);
    type_address(&mut app, &server.url("ada/none"));
    app.driver.keys("enter");
    app.wait("the bar", |a| bar(a).is_some());
    switch(&mut app, FAKE);
    server.mood(Mood::Serves);
    app.wait("the end", |a| a.read(|r, _| !r.requests_pending()));
    assert_eq!(notice(&mut app), None, "not here");
    switch(&mut app, "native");
    assert!(notice(&mut app).is_some());
    assert!(palette_of(&mut app).is_none(), "he came for something else");
    assert_eq!(bar(&mut app), None);
}

#[test]
fn ac_state_32_a_failed_clone_says_why_and_keeps_the_address() {
    let (mut app, _home, server, projects) = open();
    let address = server.url("ada/none");
    type_address(&mut app, &address);
    app.driver.keys("enter");
    app.wait("the notice", |a| notice(a).is_some());
    let (kind, text) = notice(&mut app).expect("a notice");
    assert_eq!(kind, NoticeKind::Error);
    assert!(text.contains("no repository none") && !text.contains("fatal"), "{text}");
    let step = palette_of(&mut app).expect("the step again");
    assert_eq!(
        (step.mode(), step.query()),
        (&Mode::Text(Step::AddProject), address.as_str())
    );
    // The address is selected: typing replaces it.
    app.driver.type_text(&projects.to_string_lossy());
    assert_eq!(palette_of(&mut app).expect("open").query(), projects.to_string_lossy());
    app.driver.keys("escape");

    // While he types in a terminal no step opens under his hands; the next one has the address.
    app.new_tab_and_run("echo ready", "ready");
    server.mood(Mood::Silent);
    type_address(&mut app, &address);
    app.driver.keys("enter");
    app.wait("the bar", |a| bar(a).is_some());
    app.new_tab_and_run("echo busy", "busy");
    server.mood(Mood::Serves);
    app.wait("the notice", |a| notice(a).is_some());
    assert!(palette_of(&mut app).is_none());
    assert!(with_root(&mut app, |r, w, cx| r.run_action("project.add", w, cx)));
    assert_eq!(palette_of(&mut app).expect("the step").query(), address);
}
