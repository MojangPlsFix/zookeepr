//! The strip's actions through the fake daemon: drag reorder, `+` and `tab.new`, click and close, overflow
//! scrolling, rename and move.

use zookeepr_app::ui::tabs::TabsEvent;
use zookeepr_app::vm::tabs::{CAPTION_BUTTON_WIDTH, Harness, Move, Moved, RENAME_TAB_PATH, StripInput};

use super::{FIRST_X, TAB_PADDING_X, Update, assert_near, c3_main, open, tab_overflow};
use crate::harness::{Scenario, case};

#[test]
fn ac_tabs_14_drag_reorders_through_terminal_update() {
    case(
        "ac_tabs_14_drag_reorders_through_terminal_update",
        Some("AC-TABS-14"),
        "c3-main",
        "interact",
        || {
            let mut opened = open("c3-main", c3_main());
            let shot = opened.driver.capture();
            let update = shot.bounds_of("tabs.tab:t_update_ui_plan");
            let nvim = shot.bounds_of("tabs.tab:t_nvim");
            let from = (update.x + 20.0, 16.0);
            // Past the far end of nvim, in steps.
            let xs = [from.0 + 10.0, from.0 + 60.0, from.0 + 120.0, nvim.right() + 40.0];
            opened.drag(from, &xs);
            assert_eq!(opened.take_sent(), [Update::Order("t_update_ui_plan".into(), 2)]);
            let order: Vec<String> = opened.tabs.read_with(&opened.driver.cx, |tabs, _| {
                tabs.model().tabs().iter().map(|t| t.id.clone()).collect()
            });
            assert_eq!(order, ["t_zsh", "t_nvim", "t_update_ui_plan"]);
            let shot = opened.driver.capture();
            let (zsh, nvim, update) = (
                shot.bounds_of("tabs.tab:t_zsh"),
                shot.bounds_of("tabs.tab:t_nvim"),
                shot.bounds_of("tabs.tab:t_update_ui_plan"),
            );
            assert_near(&shot, "zsh first", zsh.x, FIRST_X);
            assert_near(&shot, "nvim second", nvim.x, zsh.right());
            assert_near(&shot, "update last", update.x, nvim.right());
            assert!(opened.take_events().contains(&TabsEvent::Moved(Moved::Order)));
            // One released where it started sends nothing and is a click, however far it went.
            let zsh = shot.bounds_of("tabs.tab:t_zsh");
            opened.drag((zsh.x + 20.0, 16.0), &[zsh.x + 30.0, zsh.x + 22.0]);
            assert!(opened.take_sent().is_empty());
            assert_eq!(opened.take_events(), [TabsEvent::Activate("t_zsh".into())]);
            // From its close button it is one on that button only.
            opened.driver.hover("tabs.tab:t_zsh");
            let close = opened.driver.capture().bounds_of("tabs.tab.close:t_zsh");
            let x = close.x + 2.0;
            opened.drag((x, close.y + close.h / 2.0), &[x + 3.0, x + 6.0]);
            assert_eq!(opened.take_events(), [TabsEvent::Close("t_zsh".into())]);
        },
    );
}

#[test]
fn ac_tabs_15_add_and_tab_new_open_a_shell() {
    case(
        "ac_tabs_15_add_and_tab_new_open_a_shell",
        Some("AC-TABS-15"),
        "c3-main",
        "interact",
        || {
            let mut opened = open(
                "c3-main",
                StripInput {
                    last_used: Some(Harness::Codex),
                    ..c3_main()
                },
            );
            opened.driver.click("tabs.add");
            assert_eq!(opened.take_events(), [TabsEvent::NewTab(Harness::Shell)]);
            opened.update(|tabs, cx| tabs.new_tab(cx));
            assert_eq!(opened.take_events(), [TabsEvent::NewTab(Harness::Shell)]);
        },
    );
}

#[test]
fn tab_click_activates_and_close_closes() {
    case(
        "tab_click_activates_and_close_closes",
        None,
        "c3-main",
        "interact",
        || {
            let mut opened = open("c3-main", c3_main());
            opened.driver.click("tabs.tab.title:t_zsh");
            assert_eq!(opened.take_events(), [TabsEvent::Activate("t_zsh".into())]);
            opened.driver.click("tabs.tab.close:t_update_ui_plan");
            assert_eq!(opened.take_events(), [TabsEvent::Close("t_update_ui_plan".into())]);
            let nvim = opened.driver.bounds_now("tabs.tab:t_nvim").center();
            opened.middle_click(nvim);
            assert_eq!(opened.take_events(), [TabsEvent::Close("t_nvim".into())]);
            // Linux CSD: the caption close asks the host to close the window.
            opened.driver.click("tabs.ctl:close");
            assert_eq!(opened.take_events(), [TabsEvent::CloseWindow]);
        },
    );
}

#[test]
fn ac_tabs_22_overflow_scrolls_active_into_view() {
    case(
        "ac_tabs_22_overflow_scrolls_active_into_view",
        Some("AC-TABS-22"),
        "s-tab-overflow",
        "layout, interact",
        || {
            let mut opened = open("s-tab-overflow", tab_overflow());
            let shot = opened.driver.capture();
            let viewport = shot.bounds_of("tabs.viewport");
            let ids: Vec<String> = opened.tabs.read_with(&opened.driver.cx, |tabs, _| {
                tabs.model().tabs().iter().map(|t| t.id.clone()).collect()
            });
            assert_eq!(ids.len(), 18);
            let content: f32 = ids
                .iter()
                .map(|id| shot.id(&format!("tabs.tab:{id}")).map_or(0.0, |b| b.bounds.w))
                .sum();
            assert!(content > shot.bounds_of("tabs").w, "content {content} fits");
            shot.assert_inside("tabs.tab:t_extra_14", "tabs.viewport");
            assert_near(
                &shot,
                "active at the right edge",
                shot.bounds_of("tabs.tab:t_extra_14").right(),
                viewport.right(),
            );
            assert!(!shot.has_id("tabs.tab:t_update_ui_plan"), "first tab scrolled out");
            // `+` stays right of the viewport; the drag gap stays free.
            assert_near(&shot, "add x", shot.bounds_of("tabs.add").x, viewport.right());
            assert!(shot.bounds_of("tabs.drag").w >= CAPTION_BUTTON_WIDTH - shot.layout_tolerance());
            // The wheel scrolls freely back to the start.
            opened.driver.wheel("tabs.viewport", 10_000.0);
            let shot = opened.driver.capture();
            assert_near(
                &shot,
                "first tab at start",
                shot.bounds_of("tabs.tab:t_update_ui_plan").x,
                FIRST_X,
            );
            assert!(!shot.has_id("tabs.tab:t_extra_14"));
            // Activating the first tab from the host keeps it in view.
            opened.update(|tabs, cx| {
                tabs.set_input(
                    StripInput {
                        active: Some("t_extra_0".into()),
                        ..tab_overflow()
                    },
                    cx,
                )
            });
            let shot = opened.driver.capture();
            shot.assert_inside("tabs.tab:t_extra_0", "tabs.viewport");
        },
    );
}

/// AC-TABS-35: a number stands at the edges tabs are beyond, with the sign of one that asks. A press goes there and leaves the
/// tab in front as it is, the wheel scrolls under it, and from the keyboard the focus goes along.
#[test]
fn ac_tabs_35_the_tabs_out_of_sight_are_a_number_that_leads_to_them() {
    case(
        "ac_tabs_35_the_tabs_out_of_sight_are_a_number_that_leads_to_them",
        Some("AC-TABS-35"),
        "s-tab-overflow",
        "interact",
        || {
            let mut opened = open("s-tab-overflow", tab_overflow());
            let shot = opened.driver.capture();
            shot.assert_inside("tabs.more.left.glyph", "tabs.more.left");
            shot.assert_absent("tabs.more.right");

            // To the one that asks, the first; nothing is activated.
            opened.driver.click("tabs.more.left");
            let shot = opened.driver.capture();
            shot.assert_inside("tabs.tab:t_update_ui_plan", "tabs.viewport");
            shot.assert_absent("tabs.more.left");
            shot.assert_absent("tabs.more.right.glyph");
            assert!(!shot.has_id("tabs.tab:t_extra_14"));

            // Step by step to the other end.
            let mut presses = 0;
            while opened.driver.layout().has_id("tabs.more.right") {
                opened.driver.click("tabs.more.right");
                presses += 1;
                assert!(presses < 6, "it goes on");
            }
            assert!(presses > 1, "one press shows the next ones");
            // A bit of it may still be cut: that is not out of sight.
            let last = opened.driver.capture().bounds_of("tabs.tab:t_extra_14");
            let viewport = opened.driver.bounds_now("tabs.viewport");
            assert!(
                last.x > viewport.x && last.right() - viewport.right() < TAB_PADDING_X,
                "{last:?}"
            );

            // The wheel over a number scrolls the tabs under it.
            opened.driver.wheel("tabs.more.left", 10_000.0);
            opened.driver.capture().assert_absent("tabs.more.left");

            // `Tab` goes from the tabs to the number, `Enter` from there to the tab it leads to.
            opened.walk(true);
            assert_eq!(opened.walk(true).as_deref(), Some("tabs.more.right"));
            opened.driver.keys("enter");
            let focused = opened.focused().expect("a tab has the focus");
            assert!(focused.starts_with("tabs.tab:t_extra_"), "{focused}");
            let shot = opened.driver.capture();
            shot.assert_inside(&focused, "tabs.viewport");
            assert!(shot.bounds_of(&focused).right() <= shot.bounds_of("tabs.more.right").x + 0.5);
            assert_eq!(opened.take_events(), [], "the tab in front stays");
        },
    );
}

#[test]
fn ac_tabs_36_golden_s_tab_edges() {
    case(
        "ac_tabs_36_golden_s_tab_edges",
        Some("AC-TABS-36"),
        "s-tab-edges",
        "golden",
        || {
            Scenario::new("s-tab-edges").render().golden();
        },
    );
}

#[test]
fn ac_tabs_37_golden_s_tab_edges_narrow() {
    case(
        "ac_tabs_37_golden_s_tab_edges_narrow",
        Some("AC-TABS-37"),
        "s-tab-edges-narrow",
        "golden",
        || {
            Scenario::new("s-tab-edges-narrow").render().golden();
        },
    );
}

#[test]
fn ac_tabs_23_rename_sends_one_title() {
    case(
        "ac_tabs_23_rename_sends_one_title",
        Some("AC-TABS-23"),
        "s-rename-tab",
        "interact, unit",
        || {
            let mut opened = open("s-rename-tab", c3_main());
            let prompt = opened.update(|tabs, _| tabs.rename_prompt("t_zsh")).expect("tab");
            assert_eq!((prompt.path, prompt.query.as_str()), (RENAME_TAB_PATH, "zsh"));
            let before = opened.driver.bounds_now("tabs.tab.title:t_zsh");
            assert!(opened.update(|tabs, cx| tabs.rename("t_zsh", "build", cx)));
            assert_eq!(opened.take_sent(), [Update::Title("t_zsh".into(), "build".into())]);
            // `build` is wider than `zsh`: the title box grew with the new text.
            let after = opened.driver.bounds_now("tabs.tab.title:t_zsh");
            assert!(after.w > before.w, "{before:?} → {after:?}");
            assert!(!opened.update(|tabs, cx| tabs.rename("t_zsh", "", cx)));
            assert!(opened.take_sent().is_empty());
        },
    );
}

#[test]
fn ac_tabs_24_move_tab_left_right() {
    case(
        "ac_tabs_24_move_tab_left_right",
        Some("AC-TABS-24"),
        "c3-main",
        "interact",
        || {
            let mut opened = open("c3-main", c3_main());
            assert!(!opened.update(|tabs, cx| tabs.move_active(Move::Left, cx)));
            assert!(opened.take_sent().is_empty());
            assert!(opened.update(|tabs, cx| tabs.move_active(Move::Right, cx)));
            assert_eq!(opened.take_sent(), [Update::Order("t_update_ui_plan".into(), 1)]);
            let shot = opened.driver.capture();
            assert_near(
                &shot,
                "moved after zsh",
                shot.bounds_of("tabs.tab:t_update_ui_plan").x,
                shot.bounds_of("tabs.tab:t_zsh").right(),
            );
            assert!(opened.update(|tabs, cx| tabs.move_active(Move::Right, cx)));
            assert!(!opened.update(|tabs, cx| tabs.move_active(Move::Right, cx)));
            assert_eq!(opened.take_sent(), [Update::Order("t_update_ui_plan".into(), 2)]);
        },
    );
}
