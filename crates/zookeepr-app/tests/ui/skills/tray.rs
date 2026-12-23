//! The Agents page and close-to-tray, over a real core: the page goes with its window, so it neither decides for the
//! user while nobody sees it nor shows what was so before (AC-PANEL-48, AC-PANEL-54).

use zookeepr_app::vm::close::Action;
use zookeepr_app::vm::conn_state::Phase;
use zookeepr_app::vm::harness_versions::Progress;

use super::versions::{claude, home_with_claude, launched, open_page};
use crate::conn::{App, Home};
use crate::harness::kill_pid;

/// The window closes, `meanwhile` happens with the app in the tray, and the window opens again.
fn in_the_tray(app: &mut App, meanwhile: impl FnOnce(&mut App)) {
    let (root, window) = (app.root.clone(), app.driver.window);
    app.driver.cx.update(|cx| root.update(cx, |r, cx| r.detach_window(cx)));
    meanwhile(app);
    let shown = app.driver.cx.update_window(window, |_, window, cx| {
        root.update(cx, |r, cx| r.attach_window(window, cx))
    });
    shown.expect("a window");
    app.driver.cx.run_until_parked();
}

/// AC-PANEL-48: opening the page answers the offer of its environments. One that connects while the window is closed is
/// still asked about.
#[test]
fn ac_panel_48_an_environment_that_connects_in_the_tray_is_still_asked_about() {
    let asks = |a: &mut App| a.read(|r, cx| r.dialog(cx).is_some_and(|d| matches!(d.action, Action::Agents(_))));
    let mut home = Home::new();
    home.harnesses(&["claude"]);
    let mut app = App::open(&home);
    let first = app.connected(&mut home);
    app.wait("the question", asks);
    app.driver.keys("enter");
    let answer = home.state().join("setup.json");
    app.wait("the page's answer", |a| {
        a.read(|r, cx| r.skills_page(cx).is_some()) && answer.is_file()
    });
    in_the_tray(&mut app, |app| {
        // The next core is as one that was never asked about.
        kill_pid(first);
        std::fs::remove_file(&answer).expect("setup.json");
        app.wait("the next core", |a| {
            a.phase() == Some(Phase::Connected) && a.read(|r, _| r.core_pid() != Some(first))
        });
        home.pids.extend(app.read(|r, _| r.core_pid()));
    });
    app.wait("the question again", asks);
}

/// AC-PANEL-54: an update that ends while the window is closed is over on the page that is opened next.
#[test]
fn ac_panel_54_an_update_that_ends_in_the_tray_is_over() {
    let (mut home, fake) = home_with_claude();
    let mut app = App::open(&home);
    app.connected(&mut home);
    open_page(&mut app);
    app.wait("the update's offer", |a| {
        claude(a).is_some_and(|row| row.update_to.is_some())
    });
    app.driver.capture();
    app.driver.click("skills.row.update:native:claude");
    let updater = launched(&fake, |launch| launch["argv"] == serde_json::json!(["update"]));
    assert_eq!(claude(&mut app).and_then(|row| row.progress), Some(Progress::Running));
    // Once the app hears of the end it reads every version again, Codex's too.
    let looks = || {
        let launches = fake.launches();
        let codex = launches.iter().filter(|launch| launch["name"] == "codex");
        codex.count()
    };
    let before = looks();
    in_the_tray(&mut app, |app| {
        fake.ctl(updater).next();
        app.wait("the update's end", |_| looks() > before);
        // A look of its own takes as long as the app's: that one is answered too.
        home.cli(&["agent", "update"], &[]);
        app.driver.cx.run_until_parked();
    });
    open_page(&mut app);
    app.wait("the new version", |a| {
        claude(a).is_some_and(|row| row.progress.is_none() && row.version.as_deref() == Some("2.1.360"))
    });
}
