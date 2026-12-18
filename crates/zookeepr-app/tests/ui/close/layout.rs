//! M1.U14 close: the dialog's layout, paint, focus and cancel paths (AC-MODAL-26 to 30).

use super::*;

#[test]
fn ac_modal_26_27_28_dialog_layout_paint_and_focus() {
    case(
        "ac_modal_26_27_28_dialog_layout_paint_and_focus",
        Some("AC-MODAL-26"),
        "s-confirm-shell-child",
        "layout, probe",
        || {
            let spec = Spec::get();
            let mut t = open("s-confirm-shell-child", "t_nvim");
            t.driver.keys("ctrl-shift-w");
            let shot = t.driver.capture();
            // AC-MODAL-26: width, top, centred.
            let dialog = shot.bounds_of("dialog");
            assert_eq!(dialog.w, metric("width"));
            assert_eq!(dialog.y, metric("top"));
            assert_eq!(dialog.x, (WINDOW.0 - dialog.w) / 2.0);
            // AC-MODAL-27: exactly a title, a sentence and two buttons; nothing else is tracked inside it.
            let inside: Vec<_> = shot
                .ids_matching("dialog")
                .into_iter()
                .map(|b| b.id.clone())
                .filter(|id| id != "dialog" && id != "dialog.scrim")
                .collect();
            assert_eq!(
                inside,
                ["dialog.title", "dialog.body", "dialog.btn:cancel", "dialog.btn:action"]
            );
            shot.assert_inside("dialog.title", "dialog");
            shot.assert_vertical_order(&["dialog.title", "dialog.body", "dialog.btn:cancel"]);
            let pad = metric("padding") + 1.0;
            assert_eq!(shot.bounds_of("dialog.title").x, dialog.x + pad);
            assert_eq!(shot.bounds_of("dialog.title").y, dialog.y + pad);
            shot.assert_height("dialog.btn:cancel", metric("button_height"));
            shot.assert_height("dialog.btn:action", metric("button_height"));
            // Right-aligned `Cancel` then the action, `buttons_gap` apart.
            let cancel = shot.bounds_of("dialog.btn:cancel");
            let action = shot.bounds_of("dialog.btn:action");
            assert!(
                (action.right() + pad - dialog.right()).abs() < 1.0,
                "{action:?} {dialog:?}"
            );
            assert!((action.x - cancel.right() - metric("buttons_gap")).abs() < 1.0);
            assert!(cancel.x < action.x);
            // The body sits `body_margin_top` under the title (both 20 px lines); buttons `buttons_margin_top` under the body.
            let title = shot.bounds_of("dialog.title");
            let body = shot.bounds_of("dialog.body");
            assert!((body.y - title.bottom() - metric("body_margin_top")).abs() < 1.0);
            assert!((cancel.y - body.bottom() - metric("buttons_margin_top")).abs() < 1.0);
            if shot.backend.has_pixels() {
                // AC-TOK-03 / AC-TOK-08 / AC-MODAL-28: bg interior, line_strong edge, fg_strong border on Cancel.
                shot.probe_px((dialog.x + 8.0, dialog.y + 8.0), spec.color("bg"));
                shot.probe_hairline("dialog", Edge::Left, spec.color("line_strong"));
                shot.probe_hairline("dialog", Edge::Top, spec.color("line_strong"));
                shot.probe_hairline("dialog.btn:cancel", Edge::Left, spec.color("fg_strong"));
                shot.probe_hairline("dialog.btn:action", Edge::Left, spec.color("line_strong"));
            }
            // Tab moves the focus ring to the action.
            t.driver.keys("tab");
            let shot = t.driver.capture();
            if shot.backend.has_pixels() {
                shot.probe_hairline("dialog.btn:action", Edge::Left, spec.color("fg_strong"));
                shot.probe_hairline("dialog.btn:cancel", Edge::Left, spec.color("line_strong"));
            }
        },
    );
}

#[test]
fn ac_modal_29_escape_and_scrim_click_cancel() {
    case(
        "ac_modal_29_escape_and_scrim_click_cancel",
        Some("AC-MODAL-29"),
        "s-confirm-shell-child",
        "interact",
        || {
            let mut t = open("s-confirm-shell-child", "t_nvim");
            t.driver.keys("ctrl-shift-w");
            assert!(t.dialog_open());
            t.driver.keys("escape");
            assert!(!t.dialog_open());
            // The scrim covers the window: its centre lies outside the box.
            t.driver.keys("ctrl-shift-w");
            let shot = t.driver.capture();
            let dialog = shot.bounds_of("dialog");
            let scrim = shot.bounds_of("dialog.scrim");
            assert_eq!((scrim.x, scrim.y, scrim.w, scrim.h), (0.0, 0.0, WINDOW.0, WINDOW.1));
            // A click inside the box does not cancel; one on the scrim, above the box, does, and nothing is sent.
            t.driver.click("dialog.title");
            assert!(t.dialog_open());
            let on_scrim = (dialog.center().0, dialog.y / 2.0);
            assert!(!dialog.contains_point(on_scrim), "{dialog:?}");
            t.driver.click_at(on_scrim);
            assert!(!t.dialog_open());
            assert!(t.requests().is_empty());
            assert!(t.terminal_focused(), "AC-KEY-07");
            // Clicking Cancel cancels; clicking the action confirms.
            t.driver.keys("ctrl-shift-w");
            t.driver.click("dialog.btn:cancel");
            assert!(!t.dialog_open() && t.requests().is_empty());
            t.driver.keys("ctrl-shift-w");
            t.driver.click("dialog.btn:action");
            assert!(!t.dialog_open());
            assert_eq!(t.requests(), [Request::TerminalClose("t_nvim".into())]);
        },
    );
}

#[test]
fn ac_modal_30_quit_and_stop_all_terminals() {
    case(
        "ac_modal_30_quit_and_stop_all_terminals",
        Some("AC-MODAL-30"),
        "s-confirm-quit-stop-all",
        "interact",
        || {
            let mut t = open("s-confirm-quit-stop-all", "t_zsh");
            // The palette action opens the dialog; the palette is gone and Cancel has focus.
            t.driver.keys("ctrl-shift-p");
            t.driver.type_text("Quit and stop");
            t.driver.keys("enter");
            assert!(t.read(|h, _| h.palette.is_none()));
            assert!(t.dialog_open());
            let shot = t.driver.capture();
            assert!(shot.has_id("dialog.btn:cancel") && shot.has_id("dialog.btn:action"));
            // Cancel keeps everything running.
            t.driver.keys("enter");
            assert!(!t.dialog_open());
            assert!(t.requests().is_empty());
            // Confirm: `core.stop` goes to every connected core (not the stopped distro), then the app exits once
            // each answered.
            t.driver.keys("ctrl-shift-p");
            t.driver.type_text("Quit and stop");
            t.driver.keys("enter tab enter");
            assert_eq!(
                t.requests(),
                [
                    Request::CoreStop("native".into()),
                    Request::CoreStop("wsl:Ubuntu".into())
                ]
            );
            let progress = t.read(|h, _| h.quit.clone());
            let mut quit = progress.expect("quit-and-stop started");
            assert_eq!(
                quit.record("native", close::StopResult::Stopped),
                close::QuitProgress::Waiting
            );
            assert_eq!(
                quit.record("wsl:Ubuntu", close::StopResult::Stopped),
                close::QuitProgress::Exit
            );
        },
    );
}
