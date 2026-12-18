//! M1.U14 close: removing a worktree asks first (AC-MODAL-38).

use super::*;

#[test]
fn ac_modal_38_remove_worktree_asks_first() {
    case(
        "ac_modal_38_remove_worktree_asks_first",
        Some("AC-MODAL-38"),
        "s-confirm-remove-worktree",
        "interact",
        || {
            let request = |delete_branch| {
                Request::WorktreeRemove(RemoveWorktree {
                    id: "w_fix_pty".into(),
                    name: "fix-pty".into(),
                    delete_branch,
                    ..RemoveWorktree::default()
                })
            };
            let mut t = open("s-confirm-remove-worktree", "t_zsh");
            let run = |t: &mut Opened| {
                let host = t.host.clone();
                t.driver
                    .cx
                    .update_window(t.driver.window, |_, window, cx| {
                        host.update(cx, |h, cx| h.run("worktree.remove", window, cx));
                    })
                    .unwrap_or_else(|e| panic!("dispatch worktree.remove: {e:#}"));
                t.driver.cx.run_until_parked();
            };
            run(&mut t);
            assert!(t.dialog_open());
            let mut shot = t.driver.capture();
            // The strip host's frame, not the app's: dumped under its own name.
            shot.variant = "~strip".into();
            crate::harness::report::shot_rendered(&shot);
            crate::harness::report::attach_shot(&shot);
            // AC-MODAL-27 structure (user 2026-12-15): title, sentence, the branch checkbox, then Cancel,
            // `Remove from list` and the red `Delete worktree`.
            let mut buttons: Vec<_> = shot
                .ids_matching("dialog.btn")
                .into_iter()
                .map(|b| (b.bounds.x, b.id.clone()))
                .collect();
            buttons.sort_by(|a, b| a.0.total_cmp(&b.0));
            let order: Vec<&str> = buttons.iter().map(|(_, id)| id.as_str()).collect();
            assert_eq!(
                order,
                ["dialog.btn:cancel", "dialog.btn:alternate", "dialog.btn:action"]
            );
            let dialog = shot.bounds_of("dialog");
            let alternate = shot.bounds_of("dialog.btn:alternate");
            let action = shot.bounds_of("dialog.btn:action");
            let pad = metric("padding") + 1.0;
            assert!((action.right() + pad - dialog.right()).abs() < 1.0, "right-aligned");
            assert!((action.x - alternate.right() - metric("buttons_gap")).abs() < 1.0);
            shot.assert_height("dialog.btn:alternate", metric("button_height"));
            shot.assert_vertical_order(&["dialog.body", "dialog.option", "dialog.btn:cancel"]);
            let option = shot.bounds_of("dialog.option");
            assert!((option.y - shot.bounds_of("dialog.body").bottom() - metric("option_margin_top")).abs() < 1.0);
            assert!(
                (shot.bounds_of("dialog.btn:cancel").y - option.bottom() - metric("buttons_margin_top")).abs() < 1.0
            );
            if shot.backend.has_pixels() {
                let spec = Spec::get();
                shot.probe_hairline("dialog.btn:alternate", Edge::Left, spec.color("line_strong"));
                // `Remove from list` deletes nothing: neutral grey ink; only `Delete worktree` is red.
                let hued = |id: &str| {
                    let b = shot.bounds_of(id);
                    let (x0, y0) = shot.device_point((b.x + 2.0, b.y + 2.0));
                    let (x1, y1) = shot.device_point((b.right() - 2.0, b.bottom() - 2.0));
                    (x0..x1).flat_map(|x| (y0..y1).map(move |y| (x, y))).any(|(x, y)| {
                        let p = shot.pixel(x, y);
                        let [r, g, b] = p.0;
                        let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
                        hi - lo > 40
                    })
                };
                assert!(!hued("dialog.btn:alternate"), "Remove from list is neutral");
                assert!(hued("dialog.btn:action"), "Delete worktree is destructive");
                shot.probe_hairline("dialog.btn:cancel", Edge::Left, spec.color("fg_strong"));
            }
            // Cancel has focus; nothing is sent until an action button runs (AC-MODAL-38).
            t.driver.keys("enter");
            assert!(!t.dialog_open());
            assert!(t.requests().is_empty());
            run(&mut t);
            t.driver.keys("escape");
            assert!(t.requests().is_empty());
            run(&mut t);
            t.driver.click("dialog.btn:action");
            assert_eq!(t.requests(), [request(false)], "Delete keeps the branch by default");
            // The checkbox (Tab past the buttons, Space) adds --delete-branch to Delete.
            run(&mut t);
            t.driver.keys("tab tab tab space shift-tab enter");
            assert_eq!(
                t.requests().last(),
                Some(&request(true)),
                "Delete worktree and its branch"
            );
            run(&mut t);
            t.driver.click("dialog.option");
            t.driver.click("dialog.btn:alternate");
            assert_eq!(
                t.requests().last(),
                Some(&Request::WorktreeHide(HideWorktree {
                    id: "w_fix_pty".into(),
                    name: "fix-pty".into(),
                    ..HideWorktree::default()
                })),
                "Remove from list ignores the checkbox"
            );
            assert!(t.terminal_focused());
        },
    );
}
