//! COPY per-scenario audits (AC-COPY-01/02/05/06/07/10) on the mockup scenarios, one test each.

use super::*;

#[test]
fn ac_copy_01_02_04_05_06_07_10_c3_main() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_c3_main", "c3-main");
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_c3_filter() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_c3_filter", "c3-filter");
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_c3_collapsed() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_c3_collapsed", "c3-collapsed");
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_c3_usage() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_c3_usage", "c3-usage");
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_c3_keyboard() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_c3_keyboard", "c3-keyboard");
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_c3_rename() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_c3_rename", "c3-rename");
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_c3_edit_project() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_c3_edit_project", "c3-edit-project");
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_c3_edit_worktree() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_c3_edit_worktree", "c3-edit-worktree");
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_c3_edit_custom_icon() {
    copy_audit(
        "ac_copy_01_02_04_05_06_07_10_c3_edit_custom_icon",
        "c3-edit-custom-icon",
    );
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_c3_edit_custom_color() {
    copy_audit(
        "ac_copy_01_02_04_05_06_07_10_c3_edit_custom_color",
        "c3-edit-custom-color",
    );
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_f3_palette() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_f3_palette", "f3-palette");
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_f3_new_worktree() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_f3_new_worktree", "f3-new-worktree");
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_f3_reuse() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_f3_reuse", "f3-reuse");
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_f3_empty() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_f3_empty", "f3-empty");
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_f3_go_to_session() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_f3_go_to_session", "f3-go-to-session");
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_f3_confirm() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_f3_confirm", "f3-confirm");
}
