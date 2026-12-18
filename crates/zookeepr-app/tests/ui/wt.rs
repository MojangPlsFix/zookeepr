//! M2.U3 worktree flows against the real core and real git of FakeCore (TEST-PLAN §M2.U3 `wt.rs`).
//! AC-WT-14: "Remove from list" (user 2026-12-15) hides a worktree from the tree and the palette while git keeps it;
//! picked as an existing checkout in the New worktree step, it is listed again and current. The core is shared by
//! the c3 scenarios, so the test ends with the worktree listed again (as AC-TREE-17 restores its order).

use std::time::{Duration, Instant};

use zookeepr_app::ui::root::WORKTREE_REMOVE;
use zookeepr_app::vm::tree::RowKey;

use crate::harness::{Backend, Scenario, case, fake_core::real_id, render::Driver};
use crate::tree::{root_of, row_keys, until};

/// Draws frames until `done` holds on the root, within 10 s.
fn until_root(driver: &mut Driver, what: &str, done: impl Fn(&zookeepr_app::ui::root::RootView, &gpui::App) -> bool) {
    let root = root_of(driver);
    let start = Instant::now();
    loop {
        driver.frame();
        if driver.cx.update(|cx| done(root.read(cx), cx)) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{what}: rows {:?}",
            row_keys(driver)
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn ac_wt_14_a_hidden_worktree_comes_back_when_picked_as_a_checkout() {
    case(
        "ac_wt_14_a_hidden_worktree_comes_back_when_picked_as_a_checkout",
        Some("AC-WT-14"),
        "c3-main",
        "interact",
        || {
            let mut driver = Scenario::new("c3-main").backend(Backend::NoGpu).open();
            let fix = real_id("base-c3", "w_fix_pty");
            let root = root_of(&mut driver);
            // Remove worktree… on fix-pty (no tabs, so nothing asks about running programs): Remove from list.
            let target = RowKey::Worktree(fix.clone());
            let window = driver.window;
            driver
                .cx
                .update_window(window, |_, window, cx| {
                    root.update(cx, |r, cx| assert!(r.ask_remove(WORKTREE_REMOVE, &target, window, cx)));
                })
                .unwrap_or_else(|e| panic!("ask_remove: {e:#}"));
            driver.frame();
            driver.click("dialog.btn:alternate");
            until(&mut driver, "fix-pty leaves the tree", |keys| !keys.contains(&fix));
            until_root(&mut driver, "the dialog closed", |r, cx| r.dialog(cx).is_none());

            // The New worktree step still lists its branch, as an existing checkout.
            driver.keys("ctrl-shift-n");
            driver.type_text("fix-pty");
            until_root(&mut driver, "the fix-pty branch row", |r, cx| {
                r.palette().is_some_and(|p| {
                    let p = p.read(cx).palette();
                    p.selected()
                        .is_some_and(|item| item.id == "branch:fix-pty" && item.end.as_deref() == Some("Open worktree"))
                })
            });
            driver.keys("enter");
            until(&mut driver, "fix-pty is listed again", |keys| keys.contains(&fix));
            until_root(&mut driver, "fix-pty is current", |r, cx| {
                r.projects().read(cx).tree().selected_id() == Some(fix.as_str())
            });
        },
    );
}
