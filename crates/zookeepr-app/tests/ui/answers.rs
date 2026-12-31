//! What the user asked a core for, and he is elsewhere by the time it answers: at another environment, or without a window. It
//! happens where he asked for it, or he reads why not.

use gpui::{Context, Keystroke, Window};
use zookeepr_app::ui::root::RootView;

use crate::conn::{App, Home};
use crate::env_switch::{FAKE, switch, two_envs};
use crate::files::live::git;
use crate::state::{Bridge, spec_through};
use crate::tab_menu::choose;
use crate::targets::{act, lose};

/// Runs `then` in one go: no answer comes in between.
fn at_once(app: &mut App, then: impl FnOnce(&mut RootView, &mut Window, &mut Context<RootView>)) {
    let (root, window) = (app.root.clone(), app.driver.window);
    app.driver
        .cx
        .update_window(window, |_, window, cx| root.update(cx, |r, cx| then(r, window, cx)))
        .expect("the window");
}

/// Runs action `id`, and goes to the other environment before the core can answer.
fn and_leave(app: &mut App, id: &'static str) {
    at_once(app, |r, window, cx| {
        assert!(r.hand(cx).run_action(id, window, cx));
        r.show_env(FAKE, window, cx);
    });
}

/// Enter, and to the other environment before the core can answer.
fn enter_and_leave(app: &mut App) {
    let window = app.driver.window;
    let enter = Keystroke::parse("enter").expect("a key");
    let pressed = app
        .driver
        .cx
        .update_window(window, |_, window, cx| window.dispatch_keystroke(enter, cx));
    pressed.expect("the window");
    at_once(app, |r, window, cx| r.show_env(FAKE, window, cx));
}

fn terminals(home: &Home) -> Vec<String> {
    let list = home.cli(&["terminal", "list"], &[]);
    let ids = list.as_array().expect("a list").iter();
    ids.map(|t| t["id"].as_str().expect("an id").to_owned()).collect()
}

pub(crate) fn told(app: &mut App) -> Option<String> {
    app.read(|r, _| r.notice().map(|notice| notice.text.clone()))
}

/// The notice, which names the environment it is about.
pub(crate) fn told_of_native(app: &mut App, what: &str) -> String {
    let native = zookeepr_app::vm::rail::NativeOs::CURRENT.name();
    app.wait(what, |a| {
        told(a).is_some_and(|text| text.starts_with(&format!("{native}: {what}")))
    });
    told(app).unwrap_or_default()
}

/// Something runs on in the visible tab, the last one the core made: its id, once the core knows of the program.
fn busy(app: &mut App, home: &Home) -> String {
    let (program, command) = if cfg!(windows) {
        ("ping", "ping -n 600 127.0.0.1")
    } else {
        ("sleep", "sleep 600")
    };
    app.driver.type_text(command).keys("enter");
    let tab = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("a tab");
    app.wait("the program", |_| {
        let list = home.cli(&["terminal", "list"], &[]);
        let mut all = list.as_array().expect("a list").iter();
        let of = all
            .find(|t| t["id"] == tab.as_str())
            .and_then(|t| t["foreground"].as_str());
        of.is_some_and(|name| name.to_lowercase().contains(program))
    });
    tab
}

fn asked(app: &mut App) -> bool {
    app.read(|r, cx| r.dialog(cx).is_some())
}

/// AC-TABS-39, AC-TABS-13: tabs close in their own environment, and without a window too.
#[test]
fn tabs_close_wherever_the_user_is_by_then() {
    let (mut app, native, _fake) = two_envs();
    for name in ["one", "two", "three"] {
        app.new_tab_and_run(&format!("echo {name}"), name);
    }
    let all = terminals(&native);
    and_leave(&mut app, "tab.close_others");
    app.wait("the others to close", |_| terminals(&native) == all[2..]);
    assert!(!asked(&mut app) && told(&mut app).is_none());
    switch(&mut app, "native");
    app.new_tab_and_run("echo four", "four");
    let four = terminals(&native)[1].clone();
    and_leave(&mut app, "tab.close");
    app.wait("the tab to close", |_| !terminals(&native).contains(&four));
    switch(&mut app, "native");
    at_once(&mut app, |r, window, cx| {
        assert!(r.hand(cx).run_action("tab.close", window, cx));
        r.detach_window(cx);
    });
    app.wait("the last one to close", |_| terminals(&native).is_empty());
}

/// Where he would be asked first and is not there, nothing closes and he reads why.
#[test]
fn a_tab_that_would_ask_stays_and_says_so() {
    let (mut app, native, _fake) = two_envs();
    app.new_tab_and_run("echo one", "one");
    let busy = busy(&mut app, &native);
    for (id, what) in [
        ("tab.close", "Could not close the tab"),
        ("tab.close_others", "Could not close the other tabs"),
    ] {
        if id == "tab.close_others" {
            app.new_tab_and_run("echo beside", "beside");
        }
        and_leave(&mut app, id);
        let text = told_of_native(&mut app, what);
        assert!(text.contains(" is still running in "), "{text}");
        assert!(!asked(&mut app));
        assert!(terminals(&native).contains(&busy));
        switch(&mut app, "native");
    }
}

/// A worktree he had made is there when he comes back, and he reads that it is; a removal that would ask says so.
#[test]
fn a_worktree_comes_where_it_was_asked_for() {
    let (mut app, native, _fake) = two_envs();
    let dir = native.root.join("repo");
    std::fs::create_dir_all(&dir).expect("the folder");
    let commit = ["commit", "-q", "--allow-empty", "-m", "first"];
    for args in [&["init", "-q", "-b", "main"][..], &commit, &["branch", "fix-old"]] {
        git(&native, &dir, args);
    }
    native.cli(&["project", "add", dir.to_str().expect("UTF-8")], &[]);
    let project = |a: &mut App| {
        a.read(|r, cx| {
            let tree = r.projects().read(cx).tree();
            let main = tree.worktrees().iter().find(|w| w.path.as_str().ends_with("repo"));
            main.map(|w| w.id.as_str().to_owned())
        })
    };
    app.wait("the repository", |a| project(a).is_some());
    let main = project(&mut app).expect("its checkout");
    app.driver.click(&format!("panel.tree.row:{main}"));
    assert!(act(&mut app, "worktree.create"));
    app.driver.type_text("fix");
    app.wait("the branches", |a| {
        a.read(|r, cx| {
            let step = r.palette().expect("the step").read(cx).palette();
            step.items().iter().any(|item| item.id == "branch:fix-old")
        })
    });
    enter_and_leave(&mut app);
    told_of_native(&mut app, "fix is ready");
    switch(&mut app, "native");
    let shown = |r: &RootView, cx: &gpui::App| {
        let tree = r.projects().read(cx).tree();
        tree.selected().map(|w| w.display_name().to_owned())
    };
    assert_eq!(app.read(shown).as_deref(), Some("fix"));
    app.wait("its shell", |a| {
        a.screen().is_some_and(|screen| !screen.trim().is_empty())
    });

    // A program runs there: the removal waits for no answer that he cannot give.
    let tab = busy(&mut app, &native);
    assert!(act(&mut app, "worktree.remove"));
    app.driver.keys("tab");
    enter_and_leave(&mut app);
    let text = told_of_native(&mut app, "Could not remove fix");
    assert!(text.contains("is still running in fix"), "{text}");
    assert!(terminals(&native).contains(&tab));
}

/// A project he added and left: he reads that it was added, or why not, and no step opens over what he does there.
#[test]
fn a_project_added_elsewhere_says_what_became_of_it() {
    let (mut app, native, _fake) = two_envs();
    let dir = native.root.join("shop");
    std::fs::create_dir_all(&dir).expect("a folder");
    for (path, what) in [
        (dir.to_str().expect("UTF-8").to_owned(), "shop"),
        (format!("{}/nowhere", dir.display()), "Could not add"),
    ] {
        assert!(act(&mut app, "project.add"));
        app.driver.type_text(&path);
        enter_and_leave(&mut app);
        told_of_native(&mut app, what);
        assert!(app.read(|r, _| r.palette().is_none()));
        switch(&mut app, "native");
    }
}

/// What cannot be sent says so (AC-ERR-05).
#[test]
fn what_needs_a_core_says_when_there_is_none() {
    let mut home = Home::new();
    let bridge = Bridge::new();
    let mut app = App::open_envs(vec![spec_through(&home, &bridge)], None);
    app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    let one = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("a tab");
    lose(&mut app, &bridge);
    app.driver.right_click(&format!("tabs.tab:{one}"));
    choose(&mut app, "tab.close");
    let text = told(&mut app).expect("a word");
    assert!(
        text.starts_with("Could not close the tab: ") && text.contains("is not connected"),
        "{text}"
    );
}
