//! The strip's actions through the fake daemon: drag reorder, `+` and `tab.new`, click and close, overflow
//! scrolling, rename and move.

use zookeepr_app::ui::tabs::TabsEvent;
use zookeepr_app::vm::tabs::{CAPTION_BUTTON_WIDTH, Harness, Move, RENAME_TAB_PATH, StripInput};

use super::{STRIP_X, Update, assert_near, c3_main, open, tab_overflow};
use crate::harness::case;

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
            assert_near(&shot, "zsh first", zsh.x, STRIP_X);
            assert_near(&shot, "nvim second", nvim.x, zsh.right());
            assert_near(&shot, "update last", update.x, nvim.right());
            assert!(opened.take_events().contains(&TabsEvent::Moved));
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
fn ac_tabs_22_overflow_scrolls_active_into_view_without_a_chip() {
    case(
        "ac_tabs_22_overflow_scrolls_active_into_view_without_a_chip",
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
            assert!(shot.ids_matching("tabs.overflow").is_empty());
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
                STRIP_X,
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
