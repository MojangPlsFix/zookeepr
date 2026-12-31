//! A result becomes seen once its tab is visible in the focused window (AC-STAT-10): the app names the tab and
//! the window's focus in `app.view`, the core marks the result seen and publishes it idle.

use std::time::{Duration, Instant};

use zookeepr_app::vm::{status::shown, tabs::TabStatus};

use super::{assert_glyph, focus, status, token};
use crate::{
    harness::{
        Scenario, Spec, case,
        fake_core::{Extra, real_id},
        render::Driver,
    },
    tree::root_of,
};

/// Deadline for the core's answers (the app's own frames are fake-time, the core's work is real).
const PATIENCE: Duration = Duration::from_secs(20);

/// Draws frames until `done`, polling the way FakeCore's settle does.
fn wait(d: &mut Driver, what: &str, mut done: impl FnMut(&mut Driver) -> bool) {
    let start = Instant::now();
    loop {
        d.frame();
        if done(d) {
            return;
        }
        assert!(
            start.elapsed() < PATIENCE,
            "{}: timed out waiting for {what}",
            d.scenario
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn glyph_of(d: &mut Driver, tab: &str) -> Option<TabStatus> {
    let root = root_of(d);
    d.cx.update(|cx| {
        let root = root.read(cx);
        let info = root.terminals().iter().find(|t| t.id.as_str() == tab);
        info.and_then(|t| shown(t.status.as_ref(), false))
    })
}

fn run(d: &mut Driver, action: &str) {
    let root = root_of(d);
    d.cx.update_window(d.window, |_, window, cx| {
        root.update(cx, |root, cx| {
            assert!(root.hand(cx).run_action(action, window, cx), "{action}")
        })
    })
    .expect("window open");
    d.cx.run_until_parked();
}

/// AC-STAT-10, AC-CONFIG-07: a result under the settings page stays unseen when the user goes from there to another
/// place: its tab was never shown.
#[test]
fn ac_stat_10_leaving_the_settings_for_another_worktree_does_not_see_the_covered_result() {
    case(
        "ac_stat_10_leaving_the_settings_for_another_worktree_does_not_see_the_covered_result",
        Some("AC-STAT-10"),
        "s-unfocused",
        "interact",
        || {
            let mut d = Scenario::new("s-unfocused").open();
            let mut extra = d.add_agent("t_zk_codex", "Finished agent", &[("done", "All tests pass")]);
            let id = extra.id.clone();
            wait(&mut d, "the app to list the new tab", |d| glyph_of(d, &id).is_some());
            d.click(&format!("panel.tree.row:{}", real_id("base-c3", "w_zk_main")));
            let tab = format!("tabs.tab:{id}");
            wait(&mut d, "the tab in the strip", |d| d.capture().has_id(&tab));
            d.click(&tab);
            d.click("rail.config");
            focus(&mut d);
            wait(&mut d, "app.view without the covered tab", |_| {
                extra.app_view() == (None, true)
            });

            // A click in the tree takes the most steps: the page goes, the tree says which worktree, its tab shows.
            d.click(&format!("panel.tree.row:{}", real_id("base-c3", "w_ui_mockups")));
            wait(&mut d, "app.view to name the other tab", |_| {
                extra.app_view() == (Some(real_id("base-c3", "t_update_ui_plan")), true)
            });
            d.settle_cores();
            d.advance(Duration::from_secs(1));
            assert_eq!(glyph_of(&mut d, &id), Some(TabStatus::Done));
        },
    );
}

/// A finished agent beside t_zk_codex whose tab is shown in the unfocused window of `s-unfocused` (the seeded one
/// stays unseen for the cases after this one).
fn shown_unfocused() -> (Driver, Extra, String) {
    let mut d = Scenario::new("s-unfocused").open();
    assert!(!d.window_active());
    let extra = d.add_agent("t_zk_codex", "Finished agent", &[("done", "All tests pass")]);
    let id = extra.id.clone();
    wait(&mut d, "the app to list the new tab", |d| glyph_of(d, &id).is_some());
    assert_eq!(
        glyph_of(&mut d, &id),
        Some(TabStatus::Done),
        "an unseen result shows done"
    );

    // Show the tab in the unfocused window.
    let worktree = real_id("base-c3", "w_zk_main");
    d.click(&format!("panel.tree.row:{worktree}"));
    let tab = format!("tabs.tab:{id}");
    wait(&mut d, "the tab in the strip", |d| d.capture().has_id(&tab));
    d.click(&tab);
    (d, extra, id)
}

/// AC-STAT-10 (s-unfocused): a finished agent's tab is shown while the window is unfocused: its glyph stays
/// `done`, and the core is told `focused:false`. Focusing the window sends `focused:true` for the same tab and the
/// glyph turns idle.
#[test]
fn ac_stat_10_a_result_stays_unseen_while_unfocused_or_under_a_page() {
    case(
        "ac_stat_10_a_result_stays_unseen_while_unfocused_or_under_a_page",
        Some("AC-STAT-10"),
        "s-unfocused",
        "interact",
        || {
            let (mut d, mut extra, id) = shown_unfocused();
            wait(&mut d, "app.view to name the tab", |_| {
                extra.app_view() == (Some(id.clone()), false)
            });
            let glyph = format!("tabs.tab.glyph:{id}");
            assert_glyph(&d.capture(), &glyph, token("bg"), status("done"));
            assert_eq!(
                glyph_of(&mut d, &id),
                Some(TabStatus::Done),
                "visible but the window is unfocused"
            );

            // Under a page no tab is seen, whatever has the focus (AC-CONFIG-07).
            for page in ["settings.open", "skills.open", "errors.open"] {
                run(&mut d, page);
                wait(&mut d, &format!("app.view without the tab under {page}"), |_| {
                    extra.app_view() == (None, false)
                });
                d.keys("escape");
                wait(&mut d, &format!("app.view to name the tab after {page}"), |_| {
                    extra.app_view() == (Some(id.clone()), false)
                });
            }
        },
    );
}

#[test]
fn ac_stat_10_a_result_turns_idle_once_its_tab_is_visible_in_the_focused_window() {
    case(
        "ac_stat_10_a_result_turns_idle_once_its_tab_is_visible_in_the_focused_window",
        Some("AC-STAT-10"),
        "s-unfocused",
        "interact",
        || {
            let (mut d, mut extra, id) = shown_unfocused();
            wait(&mut d, "app.view to name the tab", |_| {
                extra.app_view() == (Some(id.clone()), false)
            });
            let glyph = format!("tabs.tab.glyph:{id}");

            // Focus the window: the same tab, now focused, is seen.
            focus(&mut d);
            wait(&mut d, "app.view to say focused", |_| {
                extra.app_view() == (Some(id.clone()), true)
            });
            // The core marks it seen at once, but the app shows a terminal's status at most
            // `motion.status_coalesce_hz` times a second (AC-STAT-13): an idle record that lands inside the window
            // its `done` opened is held until that window ends on the fake clock, which only the test moves.
            let hz = Spec::get().raw["motion"]["status_coalesce_hz"]
                .as_integer()
                .expect("motion.status_coalesce_hz") as u64;
            wait(&mut d, "the result to turn idle", |d| {
                glyph_of(d, &id) == Some(TabStatus::Idle) || {
                    d.advance(Duration::from_millis(1000 / hz));
                    false
                }
            });
            assert_glyph(&d.capture(), &glyph, token("bg"), status("idle"));

            // AC-PANEL-47: seen, it can be marked unread, but not where a page covers it.
            let offers = |d: &mut Driver| {
                run(d, "palette.open");
                let root = root_of(d);
                let offered = d.cx.update(|cx| {
                    let palette = root.read(cx).palette().expect("the palette").read(cx).palette();
                    palette.items().iter().any(|item| item.id == "agent.mark_unread")
                });
                d.keys("escape");
                offered
            };
            assert!(offers(&mut d));
            run(&mut d, "settings.open");
            assert!(!offers(&mut d), "the tab is under the settings page");
        },
    );
}
