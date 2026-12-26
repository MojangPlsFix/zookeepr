//! M1.U14 close: the confirmation dialog's copy and structure (AC-MODAL-31, AC-MODAL-37).

use super::*;

/// The confirmation dialog the real root shows in `scenario` after its steps.
fn root_dialog(scenario: &str) -> close::Dialog {
    let mut driver = crate::harness::Scenario::new(scenario).open();
    let root = crate::tree::root_of(&mut driver);
    driver
        .cx
        .update(|cx| root.read(cx).dialog(cx).cloned())
        .unwrap_or_else(|| panic!("{scenario}: no dialog is open"))
}

fn copy_text(key: &str) -> String {
    Spec::get().raw["copy"][key]
        .as_str()
        .unwrap_or_else(|| panic!("ui-spec has no copy.{key}"))
        .to_owned()
}

/// The structure of R13 every confirmation shares: the title asks, the body is sentences, the action is a verb
/// phrase, and none of them is an exclamation, an ellipsis or an instruction to the user.
fn assert_confirm_structure(name: &str, d: &close::Dialog) {
    assert!(d.title.ends_with('?'), "{name}: title {:?} asks", d.title);
    assert!(d.body.ends_with('.'), "{name}: body {:?} is a sentence", d.body);
    for shown in [&d.title, &d.body, &d.confirm] {
        assert!(
            // A count may begin a sentence.
            shown.starts_with(|first: char| first.is_uppercase() || first.is_ascii_digit())
                && !shown.contains('!')
                && !shown.contains('…')
                && !shown.to_lowercase().contains("please"),
            "{name}: {shown:?}"
        );
    }
    assert!(
        // `Quit` is a verb whose object the title names (user, 2026-12-26).
        !d.confirm.ends_with(['.', '?']) && (d.confirm.contains(' ') || d.confirm == "Quit"),
        "{name}: action {:?} is a verb and its object",
        d.confirm
    );
}

/// AC-MODAL-31: `f3-confirm` says exactly `copy.confirm_title_working`, "Codex is still working in Login rework.
/// Closing the tab stops it." and `copy.confirm_action_close_tab`.
#[test]
fn ac_modal_31_a_f3_confirm_says_exactly_its_copy() {
    case(
        "ac_modal_31_a_f3_confirm_says_exactly_its_copy",
        Some("AC-MODAL-31"),
        "f3-confirm",
        "unit",
        || {
            let working = root_dialog("f3-confirm");
            assert_eq!(working.title, copy_text("confirm_title_working"));
            assert_eq!(working.title, "Close a working agent?");
            assert_eq!(
                working.body,
                "Codex is still working in Login rework. Closing the tab stops it."
            );
            assert_eq!(working.confirm, copy_text("confirm_action_close_tab"));
            assert_eq!(working.confirm, "Close tab");
            assert!(working.alternate.is_none() && working.option.is_none());
            assert_confirm_structure("f3-confirm", &working);
        },
    );
}

/// AC-MODAL-31: `s-confirm-remove-worktree` has the structure of `f3-confirm` from its own `[copy]` strings.
#[test]
fn ac_modal_31_b_remove_worktree_follows_the_same_structure() {
    case(
        "ac_modal_31_b_remove_worktree_follows_the_same_structure",
        Some("AC-MODAL-31"),
        "s-confirm-remove-worktree",
        "unit",
        || {
            let remove = root_dialog("s-confirm-remove-worktree");
            assert_eq!(remove.title, copy_text("confirm_title_remove_worktree"));
            assert_eq!(
                remove.body,
                copy_text("confirm_body_remove_worktree")
                    .replace("{worktree}", "fix-pty")
                    .replace("{tabs}", "")
            );
            assert_eq!(remove.confirm, copy_text("confirm_action_delete_worktree"));
            assert_eq!(
                remove.alternate.as_ref().map(|a| a.label.as_str()),
                Some(copy_text("confirm_action_hide_worktree").as_str())
            );
            assert_confirm_structure("remove", &remove);
        },
    );
}

/// AC-MODAL-31: `s-confirm-quit-stop-all` has the structure of `f3-confirm` from its own `[copy]` strings.
#[test]
fn ac_modal_31_c_quit_follows_the_same_structure() {
    case(
        "ac_modal_31_c_quit_follows_the_same_structure",
        Some("AC-MODAL-31"),
        "s-confirm-quit-stop-all",
        "unit",
        || {
            let quit = root_dialog("s-confirm-quit-stop-all");
            assert_eq!(quit.title, copy_text("confirm_title_quit"));
            assert_eq!(
                quit.alternate.as_ref().map(|a| a.label.clone()),
                Some(copy_text("confirm_action_quit_keep"))
            );
            assert_eq!(quit.confirm, copy_text("confirm_action_quit"));
            assert_confirm_structure("quit", &quit);
        },
    );
}

/// AC-MODAL-37: the `f3-confirm` frame (dialog over its scrim, `Cancel` focused) against its approved baseline;
/// advisory until the baseline is approved.
#[test]
fn ac_modal_37_f3_confirm_golden() {
    case(
        "ac_modal_37_f3_confirm_golden",
        Some("AC-MODAL-37"),
        "f3-confirm",
        "golden",
        || {
            let shot = crate::harness::Scenario::new("f3-confirm").render();
            assert!(
                shot.has_id("dialog") && shot.has_id("dialog.btn:cancel") && shot.has_id("dialog.btn:action"),
                "the dialog is what the golden shows"
            );
            shot.golden();
        },
    );
}
