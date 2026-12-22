//! COPY one state per full frame (AC-COPY-11), one test each.

use super::*;

#[test]
fn ac_copy_11_c3_main() {
    one_state_per_frame("ac_copy_11_c3_main", "c3-main");
}

#[test]
fn ac_copy_11_c3_filter() {
    one_state_per_frame("ac_copy_11_c3_filter", "c3-filter");
}

#[test]
fn ac_copy_11_c3_collapsed() {
    one_state_per_frame("ac_copy_11_c3_collapsed", "c3-collapsed");
}

#[test]
fn ac_copy_11_c3_usage() {
    one_state_per_frame("ac_copy_11_c3_usage", "c3-usage");
}

#[test]
fn ac_copy_11_c3_keyboard() {
    one_state_per_frame("ac_copy_11_c3_keyboard", "c3-keyboard");
}

#[test]
fn ac_copy_11_c3_rename() {
    one_state_per_frame("ac_copy_11_c3_rename", "c3-rename");
}

#[test]
fn ac_copy_11_c3_edit_project() {
    one_state_per_frame("ac_copy_11_c3_edit_project", "c3-edit-project");
}

#[test]
fn ac_copy_11_c3_edit_worktree() {
    one_state_per_frame("ac_copy_11_c3_edit_worktree", "c3-edit-worktree");
}

#[test]
fn ac_copy_11_c3_edit_custom_icon() {
    one_state_per_frame("ac_copy_11_c3_edit_custom_icon", "c3-edit-custom-icon");
}

#[test]
fn ac_copy_11_c3_edit_custom_color() {
    one_state_per_frame("ac_copy_11_c3_edit_custom_color", "c3-edit-custom-color");
}

#[test]
fn ac_copy_11_f3_palette() {
    one_state_per_frame("ac_copy_11_f3_palette", "f3-palette");
}

#[test]
fn ac_copy_11_f3_new_worktree() {
    one_state_per_frame("ac_copy_11_f3_new_worktree", "f3-new-worktree");
}

#[test]
fn ac_copy_11_f3_reuse() {
    one_state_per_frame("ac_copy_11_f3_reuse", "f3-reuse");
}

#[test]
fn ac_copy_11_f3_empty() {
    one_state_per_frame("ac_copy_11_f3_empty", "f3-empty");
}

#[test]
fn ac_copy_11_f3_confirm() {
    one_state_per_frame("ac_copy_11_f3_confirm", "f3-confirm");
}

#[test]
fn ac_copy_11_f3_go_to_session() {
    one_state_per_frame("ac_copy_11_f3_go_to_session", "f3-go-to-session");
}
