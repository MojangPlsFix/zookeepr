//! One look for one thing (DECISIONS), on scenes that other tests open: what takes a click is large enough for it
//! (AC-A11Y-12), a sign alone says in a tooltip what it does (AC-A11Y-13), and nothing that opens over the window is wider
//! than it (AC-MODAL-44). The words, colours and frames are `ci/test-policy.py`'s (rule `one-look`).

use std::time::Duration;

use crate::harness::{Backend, Scenario, case, fake_core::real_id, render::Driver, spec::Spec};

/// Longer than a tooltip waits.
const RESTED: Duration = Duration::from_millis(600);
/// The smallest side of what takes a click: a line of text in a row, a sign over the padding of a tab.
const NARROWEST: f32 = 16.0;

/// Signs without a tooltip: Windows shows its own over the first (AC-TABS-07), the others are cells to choose from, whose
/// picture or colour is what they say.
const NO_TOOLTIP: [&str; 3] = ["tabs.ctl", "modal.icon", "modal.color"];

/// Everything in `scene` that takes a click, with `hover` under the pointer first, where its buttons show.
fn walk(name: &str, scene: &str, hover: &[String]) {
    case(name, Some("AC-A11Y-12"), scene, "layout, interact", || {
        let full = Spec::get().raw["metrics"]["button"]["glyph"]
            .as_integer()
            .expect("metrics.button.glyph") as f32;
        let mut d = Scenario::new(scene).backend(Backend::NoGpu).open();
        // Off the row the scene clicked last, whose buttons would go with the first look elsewhere.
        crate::splitter::move_to(&mut d, (1.0, 1.0), false);
        let (mut bad, mut seen) = (Vec::new(), std::collections::HashSet::new());
        for row in std::iter::once(None).chain(hover.iter().map(Some)) {
            if let Some(row) = row {
                d.hover(row);
            }
            // Only what the pointer brought with it, after the first time.
            let shown = d.layout().ids.into_iter().filter(|b| b.visible && b.click);
            let clickable: Vec<_> = shown.filter(|b| seen.insert(b.id.clone())).collect();
            assert!(row.is_some() || !clickable.is_empty(), "nothing to click in {scene}");
            for b in clickable {
                let (short, long) = (b.bounds.w.min(b.bounds.h), b.bounds.w.max(b.bounds.h));
                if short < NARROWEST || long < full {
                    bad.push(format!("{}: {} x {} px take the click", b.id, b.bounds.w, b.bounds.h));
                }
                let sign = b.bounds.w <= 32.0 && !NO_TOOLTIP.iter().any(|id| b.id.starts_with(id));
                if sign && !tells(&mut d, row, &b.id) {
                    bad.push(format!("{}: no tooltip", b.id));
                }
            }
        }
        assert!(bad.is_empty(), "{scene}:\n{}", bad.join("\n"));
    });
}

/// Whether the pointer that rests on `id`, coming from `row`, is told what it is.
fn tells(d: &mut Driver, row: Option<&String>, id: &str) -> bool {
    if let Some(row) = row {
        d.hover(row);
    }
    // Beside its middle: where the pointer was when a page opened no tooltip comes.
    let (x, y) = d.bounds_now(id).center();
    crate::splitter::move_to(d, (x + 1.0, y + 1.0), false);
    d.advance(RESTED);
    d.layout().has_id("tooltip")
}

fn c3(kind: &str, name: &str) -> String {
    format!("{kind}:{}", real_id("base-c3", name))
}

#[test]
fn ac_a11y_12_13_the_main_window() {
    let hover = [c3("tabs.tab", "t_nvim"), "panel.tree.header".to_owned()];
    walk("ac_a11y_12_13_the_main_window", "c3-main", &hover);
}

#[test]
fn ac_a11y_12_13_the_rows_of_the_panel() {
    let hover = [
        c3("panel.tree.row", "w_fix_pty"),
        c3("panel.agents.row", "t_update_ui_plan"),
        c3("panel.attention.row", "t_update_ui_plan"),
    ];
    walk("ac_a11y_12_13_the_rows_of_the_panel", "c3-main", &hover);
}

#[test]
fn ac_a11y_12_13_the_changes() {
    let hover = ["changes.row:staged/src/cart/promo.ts".to_owned()];
    walk("ac_a11y_12_13_the_changes", "s-changes", &hover);
}

#[test]
fn ac_a11y_12_13_the_comments() {
    walk("ac_a11y_12_13_the_comments", "s-comments", &[]);
}

#[test]
fn ac_a11y_12_13_the_agents_page() {
    walk("ac_a11y_12_13_the_agents_page", "s4-skills", &[]);
}

#[test]
fn ac_a11y_12_13_the_settings() {
    walk("ac_a11y_12_13_the_settings", "s-settings", &[]);
}

#[test]
fn ac_a11y_12_13_the_edges_of_the_strip() {
    walk("ac_a11y_12_13_the_edges_of_the_strip", "s-tab-edges", &[]);
}

/// Each of `scenes` with its `id` in the narrowest window there is.
fn within_the_narrowest_window(scenes: &[(&'static str, &str)]) {
    let window = &Spec::get().raw["metrics"]["window"];
    let min = |key: &str| window[key].as_integer().expect(key) as f32;
    let (width, height) = (min("min_width"), min("min_height"));
    for &(scene, id) in scenes {
        let mut d = Scenario::new(scene).backend(Backend::NoGpu).open();
        crate::narrow::resize_to(&mut d, (width, height));
        let shown = d.layout().bounds_of(id);
        assert!(
            shown.x >= 0.0 && shown.right() <= width,
            "{scene}: {shown:?} in {width}"
        );
    }
}

/// AC-MODAL-44: in the narrowest window there is.
#[test]
fn ac_modal_44_no_dialog_is_wider_than_the_window() {
    case(
        "ac_modal_44_no_dialog_is_wider_than_the_window",
        Some("AC-MODAL-44"),
        "c3-main",
        "layout",
        || within_the_narrowest_window(&[("f3-palette", "palette"), ("f3-confirm", "dialog")]),
    );
}

/// A case for each scene: every one of them has cores of its own to start with.
fn alone(name: &str, scene: &'static str, id: &str) {
    case(name, Some("AC-MODAL-44"), scene, "layout", || {
        within_the_narrowest_window(&[(scene, id)]);
    });
}

#[test]
fn ac_modal_44_the_edit_window_of_a_worktree_is_no_wider_than_the_window() {
    alone(
        "ac_modal_44_the_edit_window_of_a_worktree_is_no_wider_than_the_window",
        "c3-edit-worktree",
        "modal",
    );
}

#[test]
fn ac_modal_44_the_edit_window_of_a_tab_is_no_wider_than_the_window() {
    alone(
        "ac_modal_44_the_edit_window_of_a_tab_is_no_wider_than_the_window",
        "s-edit-tab",
        "modal",
    );
}

#[test]
fn ac_modal_44_the_agents_page_is_no_wider_than_the_window() {
    alone(
        "ac_modal_44_the_agents_page_is_no_wider_than_the_window",
        "s4-skills",
        "skills.page",
    );
}
