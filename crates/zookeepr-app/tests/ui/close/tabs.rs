//! M1.U14 close: the tab close requests through the strip (AC-TABS-13, AC-TABS-20).

use super::*;

#[test]
fn ac_tabs_13_close_through_the_fake_daemon() {
    case(
        "ac_tabs_13_close_through_the_fake_daemon",
        Some("AC-TABS-13"),
        "s-confirm-shell-child",
        "interact",
        || {
            let mut t = open("s-confirm-shell-child", "t_zsh");
            assert!(t.terminal_focused(), "AC-TERM-08: the terminal has focus at launch");
            // An idle shell closes at once with `×` (the active tab shows it) ...
            t.driver.click("tabs.tab.close:t_zsh");
            assert_eq!(t.requests(), [Request::TerminalClose("t_zsh".into())]);
            assert!(!t.dialog_open());
            // ... and with Ctrl+Shift+W.
            t.driver.keys("ctrl-shift-w");
            assert_eq!(t.requests().len(), 2);
            assert!(!t.dialog_open());

            // A shell with a foreground child asks first: nothing reaches the daemon until `Close tab`.
            t.driver.click("tabs.tab:t_nvim");
            t.driver.keys("ctrl-shift-w");
            assert!(t.dialog_open());
            assert_eq!(t.requests().len(), 2);
            t.driver.keys("escape");
            assert!(!t.dialog_open());
            assert!(t.terminal_focused(), "AC-KEY-07: cancelling restores the invoker");
            assert_eq!(t.requests().len(), 2);

            // The same for `×` and for middle-click.
            t.driver.click("tabs.tab.close:t_nvim");
            assert!(t.dialog_open());
            t.driver.keys("escape");
            t.middle_click("tabs.tab:t_nvim");
            assert!(t.dialog_open());
            assert_eq!(t.requests().len(), 2);
            t.driver.keys("tab enter");
            assert!(!t.dialog_open());
            assert_eq!(
                t.requests().last(),
                Some(&Request::TerminalClose("t_nvim".into())),
                "AC-MODAL-28: Tab then Enter closes"
            );
            assert!(t.terminal_focused());
            assert_eq!(t.read(|h, _| h.pty), 0, "no key leaked to the PTY");
        },
    );
}

#[test]
fn ac_tabs_20_working_and_blocked_agents_ask_first() {
    case(
        "ac_tabs_20_working_and_blocked_agents_ask_first",
        Some("AC-TABS-20"),
        "f3-confirm",
        "interact",
        || {
            let mut t = open("f3-confirm", "t_login_codex");
            t.driver.keys("ctrl-shift-w");
            assert!(t.dialog_open());
            // The f3-confirm render for the report's side-by-side (AC-MODAL-37).
            let shot = t.driver.capture();
            crate::harness::report::shot_rendered(&shot);
            crate::harness::report::attach_shot(&shot);
            let (title, body, confirm) = t.read(|h, cx| {
                let d = h.dialog.as_ref().map(|v| v.read(cx).dialog().clone());
                d.map(|d| (d.title, d.body, d.confirm)).unwrap_or_default()
            });
            // AC-MODAL-31: the f3-confirm copy with this host's worktree.
            let copy = &Spec::get().raw["copy"];
            assert_eq!(title, copy["confirm_title_working"].as_str().unwrap_or_default());
            assert_eq!(confirm, copy["confirm_action_close_tab"].as_str().unwrap_or_default());
            assert_eq!(
                body,
                copy["confirm_body_working"]
                    .as_str()
                    .unwrap_or_default()
                    .replace("{harness}", "Codex")
                    .replace("{worktree}", "ui-mockups")
            );
            assert!(t.requests().is_empty());
            t.driver.keys("escape");
            // A blocked agent asks too; Enter on the default keeps the tab (AC-KEY-08).
            t.driver.click("tabs.tab:t_update_ui_plan");
            t.driver.keys("ctrl-shift-w");
            assert!(t.dialog_open());
            t.driver.keys("enter");
            assert!(!t.dialog_open());
            assert!(t.requests().is_empty());
        },
    );
}
