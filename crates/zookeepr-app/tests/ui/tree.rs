//! M2.U1 PROJECTS tree through the harness, fed c3-main's tree shape directly ([`RootView::set_tree`]): row
//! geometry and indents, chevrons only on foldable rows, branch and counters cells, icon tints, the current row,
//! hover and the keyboard cursor, keyboard navigation, `Delete`, folding persisted in `ui.json`, and updates that
//! keep selection, cursor and focus. AC-TREE-01..08, AC-TREE-10, AC-TREE-11 (fill), AC-TREE-13..16, AC-TREE-22. The
//! last tests run against base-c3's FakeCore (real git repositories): the counters and AC-TREE-17's reorder.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_app::{
    icons::Icon,
    ui::root::{RootEvent, RootView, WORKTREE_REMOVE},
    vm::{tabs::ICON_SMALL, tree::RowKind},
};
use zookeepr_proto::model::{ProjectView, Worktree};

use crate::harness::{Backend, Scenario, Spec, case, fake_core::real_id, ids::Rect, render::Driver, spec::Rgb};
use crate::layout::metric;
use crate::panel::{App, open_root, saved, state_dir};

pub(crate) const P_ZK: &str = "p_0000000a";
pub(crate) const P_HERDR: &str = "p_0000000b";
pub(crate) const P_DOT: &str = "p_0000000c";
pub(crate) const W_ZK_MAIN: &str = "w_000000a1";
pub(crate) const W_UI: &str = "w_000000a2";
pub(crate) const W_FIX: &str = "w_000000a3";
pub(crate) const W_LOGIN: &str = "w_000000a4";
pub(crate) const W_SPIKE: &str = "w_000000a5";
pub(crate) const W_REPLAY: &str = "w_000000a6";
pub(crate) const W_HERDR_MAIN: &str = "w_000000b1";
pub(crate) const W_SCROLL: &str = "w_000000b2";
pub(crate) const W_DOT_MAIN: &str = "w_000000c1";
pub(crate) const GROUP: &str = "p_0000000a/Experiments";

fn with(mut base: Value, extra: Value) -> Value {
    if let (Some(base), Some(extra)) = (base.as_object_mut(), extra.as_object()) {
        base.extend(extra.clone());
    }
    base
}

fn project(id: &str, name: &str, order: u32, extra: Value) -> ProjectView {
    let base = json!({"env": "wsl:Ubuntu", "id": id, "name": name, "root": format!("/home/nokafor/src/{name}"),
                      "kind": "git", "order": order});
    serde_json::from_value(with(base, extra)).expect("project view")
}

fn worktree(id: &str, project: &str, name: &str, order: u32, extra: Value) -> Worktree {
    let base = json!({"id": id, "project": project, "env": "wsl:Ubuntu", "name": name,
                      "path": format!("/home/nokafor/src/{name}"), "main": order == 0, "order": order,
                      "branch": name});
    serde_json::from_value(with(base, extra)).expect("worktree")
}

/// base-c3's WSL · Ubuntu tree (FIXTURES §2): `ui-mockups` is current there; here it is selected by a click.
pub(crate) fn c3() -> (Vec<ProjectView>, Vec<Worktree>) {
    let projects = vec![
        project(
            P_ZK,
            "zookeepr",
            0,
            json!({"icon": {"nf": "md-owl"}, "color": "clay",
                   "groups": [{"name": "Experiments", "icon": {"nf": "md-flask"}, "color": "teal"}]}),
        ),
        project(
            P_HERDR,
            "herdr-app",
            1,
            json!({"icon": {"nf": "md-horse"}, "color": "slate"}),
        ),
        project(P_DOT, "dotfiles", 2, json!({})),
    ];
    let git =
        |dirty: bool, ahead: u32, behind: u32| json!({"unstaged": u32::from(dirty), "ahead": ahead, "behind": behind});
    let worktrees = vec![
        worktree(W_ZK_MAIN, P_ZK, "main", 0, json!({"status": git(false, 0, 0)})),
        worktree(W_UI, P_ZK, "ui-mockups", 1, json!({"status": git(true, 2, 1)})),
        worktree(W_FIX, P_ZK, "fix-pty", 2, json!({"status": git(false, 0, 1)})),
        worktree(
            W_LOGIN,
            P_ZK,
            "Login rework",
            3,
            json!({"alias": "Login rework", "branch": "feat/login", "status": git(true, 2, 0)}),
        ),
        worktree(
            W_SPIKE,
            P_ZK,
            "pty-spike",
            4,
            json!({"group": "Experiments", "status": git(false, 0, 0)}),
        ),
        worktree(
            W_REPLAY,
            P_ZK,
            "log-replay",
            5,
            json!({"group": "Experiments", "status": git(false, 4, 0)}),
        ),
        worktree(W_HERDR_MAIN, P_HERDR, "main", 0, json!({"status": git(false, 0, 3)})),
        worktree(
            W_SCROLL,
            P_HERDR,
            "scrollback-log",
            1,
            json!({"status": git(true, 0, 0)}),
        ),
        worktree(W_DOT_MAIN, P_DOT, "main", 0, json!({"status": git(false, 0, 0)})),
    ];
    (projects, worktrees)
}

pub(crate) fn feed(app: &mut App, projects: &[ProjectView], worktrees: &[Worktree]) {
    let root = app.root.clone();
    app.driver
        .cx
        .update(|cx| root.update(cx, |root, cx| root.set_tree(projects, worktrees, cx)));
    app.driver.cx.run_until_parked();
}

/// The c3-main tree in a fresh root, `ui-mockups` current, `dotfiles` folded (by a click, persisted).
pub(crate) fn c3_app(backend: Backend, name: &str) -> App {
    let mut app = open_root(backend, &state_dir(name));
    let (projects, worktrees) = c3();
    feed(&mut app, &projects, &worktrees);
    app.driver.click(&row(W_UI));
    app.driver.click(&row(P_DOT));
    // The fold click focused the tree; Escape hands focus back to the terminal, as c3-main has it.
    app.driver.keys("escape");
    app.events.borrow_mut().clear();
    app
}

pub(crate) fn row(key: &str) -> String {
    format!("panel.tree.row:{key}")
}

pub(crate) fn part(part: &str, key: &str) -> String {
    format!("panel.tree.row.{part}:{key}")
}

pub(crate) fn events(app: &App) -> Vec<RootEvent> {
    app.events.borrow().clone()
}

fn tree_focused(app: &mut App) -> bool {
    let root = app.root.clone();
    app.driver
        .cx
        .update_window(app.driver.window, |_, window, cx| {
            root.read(cx).projects().read(cx).is_focused(window)
        })
        .expect("window open")
}

fn cursor(app: &App) -> Option<String> {
    app.root.read_with(&app.driver.cx, |root: &RootView, cx| {
        root.projects().read(cx).tree().cursor().map(|k| k.ui_key())
    })
}

fn current(app: &App) -> Option<String> {
    app.root.read_with(&app.driver.cx, |root: &RootView, cx| {
        root.projects().read(cx).tree().selected_id().map(str::to_owned)
    })
}

/// Whether some device pixel of `rect` is within a few levels of `token` (antialiased glyph ink).
pub(crate) fn has_ink(shot: &crate::harness::render::Shot, rect: Rect, token: Rgb) -> bool {
    let (x0, y0, x1, y1) = shot.device_rect(rect);
    (y0..y1).any(|y| (x0..x1).any(|x| shot.pixel(x, y).max_channel_delta(token) <= 6))
}

/// The rows in c3-main's order with their levels (FIXTURES §2), `dotfiles` folded.
const ROWS: [(&str, usize); 12] = [
    (P_ZK, 0),
    (W_ZK_MAIN, 1),
    (W_UI, 1),
    (W_FIX, 1),
    (W_LOGIN, 1),
    (GROUP, 1),
    (W_SPIKE, 2),
    (W_REPLAY, 2),
    (P_HERDR, 0),
    (W_HERDR_MAIN, 1),
    (W_SCROLL, 1),
    (P_DOT, 0),
];

#[test]
fn ac_tree_01_rows_are_row_height_and_indented_by_level() {
    case(
        "ac_tree_01_rows_are_row_height_and_indented_by_level",
        Some("AC-TREE-01"),
        "c3-main",
        "layout",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-tree-01");
            let shot = app.driver.capture();
            let (x, inner) = (metric("rail", "width") + 1.0, metric("panel", "width") - 1.0);
            let row_h = Spec::get().raw["metrics"]["row_height"]
                .as_integer()
                .expect("row_height") as f32;
            let base = Spec::get().raw["metrics"]["indent_base"]
                .as_integer()
                .expect("indent_base") as f32;
            let step = Spec::get().raw["metrics"]["indent_step"]
                .as_integer()
                .expect("indent_step") as f32;
            let first = shot.bounds_of(&row(P_ZK)).y;
            assert_eq!(shot.ids_matching("panel.tree.row:").len(), ROWS.len());
            shot.assert_absent(&row(W_DOT_MAIN));
            for (i, (key, level)) in ROWS.iter().enumerate() {
                let r = shot.bounds_of(&row(key));
                assert_eq!(
                    r,
                    Rect {
                        x,
                        y: first + i as f32 * row_h,
                        w: inner,
                        h: row_h
                    },
                    "{key}"
                );
                let lead = shot.bounds_of(&part("lead", key));
                assert_eq!(lead.x, x + base + *level as f32 * step, "{key} content start");
                assert_eq!(
                    (lead.w, lead.h),
                    (metric("tree", "lead"), metric("tree", "lead")),
                    "{key}"
                );
            }
        },
    );
}

#[test]
fn ac_tree_02_03_only_projects_and_groups_read_chevron_icon_name() {
    case(
        "ac_tree_02_03_only_projects_and_groups_read_chevron_icon_name",
        Some("AC-TREE-02"),
        "c3-main",
        "probe, unit",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-tree-02");
            let shot = app.driver.capture();
            let icon_box = Spec::get().raw["metrics"]["icon_box"].as_integer().expect("icon_box") as f32;
            for (key, _) in ROWS {
                let folder = key.starts_with("p_") && !key.contains('/') || key == GROUP;
                assert_eq!(shot.has_id(&part("chevron", key)), folder, "{key} chevron");
                assert_eq!(shot.has_id(&part("icon", key)), folder, "{key} icon");
                if folder {
                    shot.assert_inside(&part("chevron", key), &part("lead", key));
                    let icon = shot.bounds_of(&part("icon", key));
                    assert_eq!((icon.w, icon.h), (icon_box, icon_box), "{key}");
                    let lead = shot.bounds_of(&part("lead", key));
                    assert_eq!(icon.x, lead.right() + metric("tree", "lead_margin"), "{key}");
                    assert_eq!(
                        shot.bounds_of(&part("name", key)).x,
                        icon.right() + metric("tree", "project_icon_margin")
                    );
                }
            }
        },
    );
}

#[test]
fn ac_tree_04_05_branch_only_when_aliased_counters_only_when_non_zero() {
    case(
        "ac_tree_04_05_branch_only_when_aliased_counters_only_when_non_zero",
        Some("AC-TREE-04"),
        "c3-main",
        "unit, probe",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-tree-04");
            let shot = app.driver.capture();
            for (key, branch, git) in [
                (W_ZK_MAIN, false, false),
                (W_UI, false, true),
                (W_FIX, false, true),
                (W_LOGIN, true, true),
                (W_SPIKE, false, false),
                (W_REPLAY, false, true),
                (W_HERDR_MAIN, false, true),
                (W_SCROLL, false, true),
            ] {
                assert_eq!(shot.has_id(&part("branch", key)), branch, "{key} branch");
                assert_eq!(shot.has_id(&part("git", key)), git, "{key} counters");
                if git {
                    // Right-aligned against the row's right padding.
                    let (cell, r) = (shot.bounds_of(&part("git", key)), shot.bounds_of(&row(key)));
                    assert_eq!(cell.right(), r.right() - metric("tree", "padding_right"), "{key}");
                }
            }
            let (name, branch) = (
                shot.bounds_of(&part("name", W_LOGIN)),
                shot.bounds_of(&part("branch", W_LOGIN)),
            );
            assert_eq!(branch.x, name.right() + metric("tree", "branch_margin"));
        },
    );
}

#[test]
fn ac_tree_06_the_branch_truncates_before_the_name() {
    case(
        "ac_tree_06_the_branch_truncates_before_the_name",
        Some("AC-TREE-06"),
        "c3-main",
        "layout",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-tree-06");
            let name = app.driver.capture().bounds_of(&part("name", W_LOGIN));
            let (projects, mut worktrees) = c3();
            worktrees[3].branch = Some("feat/login-with-a-branch-name-far-too-long-for-the-panel".into());
            feed(&mut app, &projects, &worktrees);
            let shot = app.driver.capture();
            assert_eq!(shot.bounds_of(&part("name", W_LOGIN)), name, "the name keeps its width");
            let (branch, git) = (
                shot.bounds_of(&part("branch", W_LOGIN)),
                shot.bounds_of(&part("git", W_LOGIN)),
            );
            // The counters keep their padded box; the branch ends where it starts.
            assert!(branch.right() <= git.x + 0.5, "{branch:?} {git:?}");

            // Narrower still: the branch is gone before the name shrinks.
            worktrees[3].alias = Some("Login rework with a name too long to fit in the panel at all".into());
            worktrees[3].name = worktrees[3].alias.clone().unwrap_or_default();
            feed(&mut app, &projects, &worktrees);
            let shot = app.driver.capture();
            let branch = part("branch", W_LOGIN);
            assert!(
                !shot.has_id(&branch) || shot.bounds_of(&branch).w == 0.0,
                "the branch has given way"
            );
            let r = shot.bounds_of(&row(W_LOGIN));
            assert!(shot.bounds_of(&part("name", W_LOGIN)).right() <= r.right());
        },
    );
}

#[test]
fn ac_tree_07_08_icons_are_tinted_only_by_their_colour() {
    case(
        "ac_tree_07_08_icons_are_tinted_only_by_their_colour",
        Some("AC-TREE-08"),
        "c3-main",
        "probe",
        || {
            let mut app = c3_app(Backend::selected(), "ac-tree-08");
            let shot = app.driver.capture();
            if !shot.backend.has_pixels() {
                return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
            }
            let spec = Spec::get();
            let swatch = |name: &str| Rgb::parse(spec.raw["swatches"][name].as_str().expect("swatch")).expect("hex");
            for (key, ink) in [
                (P_ZK, swatch("clay")),
                (P_HERDR, swatch("slate")),
                (GROUP, swatch("teal")),
                (P_DOT, spec.color("muted")),
            ] {
                assert!(
                    has_ink(&shot, shot.bounds_of(&part("icon", key)), ink),
                    "{key} icon ink"
                );
                // The name and the chevron keep their own colours.
                assert!(
                    !has_ink(&shot, shot.bounds_of(&part("name", key)), ink) || key == P_DOT,
                    "{key} name"
                );
                // Only dotfiles is folded.
                let chevron = if key == P_DOT {
                    Icon::ChevronRight
                } else {
                    Icon::ChevronDown
                };
                assert!(
                    shot.icons_inked(&[(&part("chevron", key), chevron, ICON_SMALL)], spec.color("muted")),
                    "{key} chevron"
                );
            }
        },
    );
}

#[test]
fn ac_tree_10_the_current_row_is_filled_without_a_bar() {
    case(
        "ac_tree_10_the_current_row_is_filled_without_a_bar",
        Some("AC-TREE-10"),
        "c3-main",
        "probe",
        || {
            let mut app = c3_app(Backend::selected(), "ac-tree-10");
            let shot = app.driver.capture();
            if !shot.backend.has_pixels() {
                return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
            }
            let (fill, bg) = (Spec::get().color("fill_selected"), Spec::get().color("bg"));
            let r = shot.bounds_of(&row(W_UI));
            let y = r.center().1 as u32;
            // From the panel's left edge (no bar) to the hairline, exclusive.
            for x in [r.x, r.x + 1.0, r.x + 2.0, r.x + 3.0, r.right() - 1.0] {
                assert_eq!(shot.pixel(x as u32, y), fill, "x {x}");
            }
            assert_ne!(shot.pixel(r.right() as u32, y), fill, "the hairline is not filled");
            assert!(has_ink(
                &shot,
                shot.bounds_of(&part("name", W_UI)),
                Spec::get().color("fg_strong")
            ));
            let other = shot.bounds_of(&row(W_FIX));
            assert_eq!(shot.pixel((other.right() - 6.0) as u32, other.center().1 as u32), bg);
        },
    );
}

#[test]
fn ac_tree_11_hover_fills_only_its_row() {
    case(
        "ac_tree_11_hover_fills_only_its_row",
        Some("AC-TREE-11"),
        "s-hover-row",
        "probe",
        || {
            let mut app = c3_app(Backend::selected(), "ac-tree-11");
            let before = app.driver.capture();
            if !before.backend.has_pixels() {
                return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
            }
            app.driver.hover(&row(W_FIX));
            let shot = app.driver.capture();
            let r = shot.bounds_of(&row(W_FIX));
            assert_eq!(
                shot.pixel((r.right() - 6.0) as u32, r.center().1 as u32),
                Spec::get().color("fill_hover")
            );
            // The current row keeps its fill under hover elsewhere, and nothing outside the row changed.
            let (x0, y0, x1, y1) = shot.device_rect(r);
            for y in (0..shot.pixels().height()).step_by(3) {
                for x in (0..shot.pixels().width()).step_by(3) {
                    if !((x0..x1).contains(&x) && (y0..y1).contains(&y)) {
                        assert_eq!(
                            shot.pixel(x, y),
                            before.pixel(x, y),
                            "({x}, {y}) outside the hovered row"
                        );
                    }
                }
            }
        },
    );
}

#[test]
fn ac_tree_13_14_the_cursor_is_an_outline_only_from_the_keyboard() {
    case(
        "ac_tree_13_14_the_cursor_is_an_outline_only_from_the_keyboard",
        Some("AC-TREE-13"),
        "c3-keyboard",
        "probe",
        || {
            let mut app = c3_app(Backend::selected(), "ac-tree-13");
            let shot = app.driver.capture();
            if !shot.backend.has_pixels() {
                return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
            }
            let (muted, fill, bg) = (
                Spec::get().color("muted"),
                Spec::get().color("fill_selected"),
                Spec::get().color("bg"),
            );
            let top_mid = |shot: &crate::harness::render::Shot, key: &str| {
                let r = shot.bounds_of(&row(key));
                shot.pixel((r.x + r.w / 2.0) as u32, r.y as u32)
            };
            assert_eq!(top_mid(&shot, W_FIX), bg, "no cursor while the terminal has focus");
            app.driver.keys("ctrl-shift-e down");
            let shot = app.driver.capture();
            let r = shot.bounds_of(&row(W_FIX));
            for (x, y) in [
                (r.x + r.w / 2.0, r.y),
                (r.x + r.w / 2.0, r.bottom() - 1.0),
                (r.x, r.center().1),
                (r.right() - 1.0, r.center().1),
            ] {
                assert_eq!(shot.pixel(x as u32, y as u32), muted, "outline at ({x}, {y})");
            }
            // The current row keeps its fill; the cursor row has none.
            let ui = shot.bounds_of(&row(W_UI));
            assert_eq!(shot.pixel((ui.right() - 6.0) as u32, ui.center().1 as u32), fill);
            assert_eq!(shot.pixel((r.right() - 6.0) as u32, r.center().1 as u32), bg);

            // A click in the tree draws no outline: the row's top edge is its (hover) fill.
            app.driver.click(&row(GROUP));
            let shot = app.driver.capture();
            let g = shot.bounds_of(&row(GROUP));
            let inside = shot.pixel((g.right() - 6.0) as u32, g.center().1 as u32);
            assert_eq!(top_mid(&shot, GROUP), inside, "no cursor after a mouse click");
            assert_ne!(inside, muted);
        },
    );
}

#[test]
fn ac_tree_15_keys_walk_fold_open_and_leave() {
    case(
        "ac_tree_15_keys_walk_fold_open_and_leave",
        Some("AC-TREE-15"),
        "s-walk-tree",
        "interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-tree-15");
            assert!(!tree_focused(&mut app));
            app.driver.keys("ctrl-shift-e");
            assert!(tree_focused(&mut app));
            assert_eq!(
                cursor(&app).as_deref(),
                Some(W_UI),
                "the cursor starts on the current row"
            );
            app.driver.keys("down down");
            assert_eq!(cursor(&app).as_deref(), Some(W_LOGIN));
            app.driver.keys("down");
            assert_eq!(cursor(&app).as_deref(), Some(GROUP));
            app.driver.keys("left");
            app.driver.capture().assert_absent(&row(W_SPIKE));
            app.driver.keys("right");
            assert!(app.driver.capture().has_id(&row(W_SPIKE)));
            app.driver.keys("down left");
            assert_eq!(cursor(&app).as_deref(), Some(GROUP), "← on a child moves to its parent");
            app.driver.keys("down down down");
            assert_eq!(cursor(&app).as_deref(), Some(P_HERDR));
            app.driver.keys("down enter");
            assert_eq!(current(&app).as_deref(), Some(W_HERDR_MAIN));
            assert_eq!(events(&app), [RootEvent::SelectWorktree(W_HERDR_MAIN.into())]);
            assert!(!tree_focused(&mut app), "Enter hands focus to the terminal");
            app.driver.keys("ctrl-shift-e");
            assert_eq!(cursor(&app).as_deref(), Some(W_HERDR_MAIN));
            app.driver.keys("escape");
            assert!(!tree_focused(&mut app), "Escape returns focus to the terminal");
            assert_eq!(current(&app).as_deref(), Some(W_HERDR_MAIN));
        },
    );
}

#[test]
fn ac_tree_16_delete_runs_the_remove_action_on_the_row() {
    case(
        "ac_tree_16_delete_runs_the_remove_action_on_the_row",
        Some("AC-TREE-16"),
        "s-invoker-tree",
        "interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-tree-16");
            app.driver.keys("ctrl-shift-e down delete");
            assert_eq!(
                events(&app),
                [RootEvent::RowAction {
                    action: WORKTREE_REMOVE,
                    target: W_FIX.into()
                }]
            );
            assert_eq!(
                current(&app).as_deref(),
                Some(W_UI),
                "Delete does not change the current worktree"
            );
        },
    );
}

#[test]
fn ac_tree_22_updates_keep_selection_cursor_and_focus() {
    case(
        "ac_tree_22_updates_keep_selection_cursor_and_focus",
        Some("AC-TREE-22"),
        "c3-main",
        "unit",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-tree-22");
            app.driver.keys("ctrl-shift-e down");
            let (projects, mut worktrees) = c3();
            // A worktree appears above the cursor, another one goes.
            worktrees.insert(1, worktree("w_000000a9", P_ZK, "new-one", 1, json!({})));
            for (i, w) in worktrees.iter_mut().enumerate().skip(2).take(5) {
                w.order = i as u32;
            }
            worktrees.retain(|w| w.id.as_str() != W_REPLAY);
            feed(&mut app, &projects, &worktrees);
            assert!(app.driver.capture().has_id(&row("w_000000a9")));
            assert_eq!(cursor(&app).as_deref(), Some(W_FIX));
            assert_eq!(current(&app).as_deref(), Some(W_UI));
            assert!(tree_focused(&mut app));
            assert!(events(&app).is_empty(), "no selection change announced");
        },
    );
}

#[test]
fn m2_u1_folding_is_stored_in_ui_json_and_restored() {
    case(
        "m2_u1_folding_is_stored_in_ui_json_and_restored",
        None,
        "c3-main",
        "interact",
        || {
            let dir = state_dir("m2-u1-fold");
            let mut app = open_root(Backend::NoGpu, &dir);
            let (projects, worktrees) = c3();
            feed(&mut app, &projects, &worktrees);
            app.driver.click(&row(GROUP));
            app.driver.capture().assert_absent(&row(W_SPIKE));
            let root = app.root.clone();
            app.driver.cx.update(|cx| root.update(cx, |root, cx| root.flush(cx)));
            assert_eq!(saved(&dir)["collapsed_projects"], json!([GROUP]));
            drop(app);

            let mut again = open_root(Backend::NoGpu, &dir);
            feed(&mut again, &projects, &worktrees);
            let shot = again.driver.capture();
            shot.assert_absent(&row(W_SPIKE));
            shot.assert_absent(&row(W_REPLAY));
            assert!(shot.has_id(&row(GROUP)));
        },
    );
}

#[test]
fn m2_u1_clicks_open_worktrees_and_the_first_one_is_current_from_the_start() {
    case(
        "m2_u1_clicks_open_worktrees_and_the_first_one_is_current_from_the_start",
        None,
        "c3-main",
        "interact",
        || {
            let mut app = open_root(Backend::NoGpu, &state_dir("m2-u1-click"));
            let (projects, worktrees) = c3();
            feed(&mut app, &projects, &worktrees);
            assert_eq!(events(&app), [RootEvent::SelectWorktree(W_ZK_MAIN.into())]);
            app.driver.click(&row(W_SCROLL));
            app.driver.click(&row(W_SCROLL));
            assert_eq!(
                events(&app),
                [
                    RootEvent::SelectWorktree(W_ZK_MAIN.into()),
                    RootEvent::SelectWorktree(W_SCROLL.into())
                ]
            );
            // `worktree.next` / `prev` step through the visible worktrees.
            app.driver.keys("ctrl-shift-]");
            assert_eq!(current(&app).as_deref(), Some(W_DOT_MAIN));
            app.driver.keys("ctrl-shift-[ ctrl-shift-[");
            assert_eq!(current(&app).as_deref(), Some(W_HERDR_MAIN));
            // The current worktree removed: the first of its project takes over and is announced.
            let rest: Vec<Worktree> = worktrees
                .iter()
                .filter(|w| w.id.as_str() != W_HERDR_MAIN)
                .cloned()
                .collect();
            feed(&mut app, &projects, &rest);
            assert_eq!(current(&app).as_deref(), Some(W_SCROLL));
            assert_eq!(events(&app).last(), Some(&RootEvent::SelectWorktree(W_SCROLL.into())));
        },
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Against base-c3's FakeCore: real repositories, the core's own listing and git counters.

/// The scenario window's root view.
pub(crate) fn root_of(driver: &mut Driver) -> gpui::Entity<RootView> {
    driver
        .cx
        .update_window(driver.window, |view, _, _| view.downcast::<RootView>())
        .expect("window open")
        .unwrap_or_else(|_| panic!("the scene's root is not a RootView"))
}

/// The tree's keys in row order.
pub(crate) fn row_keys(driver: &mut Driver) -> Vec<String> {
    let root = root_of(driver);
    driver.cx.update(|cx| {
        let tree = root.read(cx).projects().read(cx).tree();
        tree.rows().iter().map(|r| r.key.ui_key()).collect()
    })
}

/// Draws frames until `done` holds for the row keys (the core's events arrive on the connection thread).
pub(crate) fn until(driver: &mut Driver, what: &str, done: impl Fn(&[String]) -> bool) {
    let start = Instant::now();
    loop {
        driver.frame();
        if done(&row_keys(driver)) {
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

fn before(keys: &[String], a: &str, b: &str) -> bool {
    let at = |k: &str| keys.iter().position(|x| x == k);
    matches!((at(a), at(b)), (Some(a), Some(b)) if a < b)
}

/// AC-TREE-04 with real git: every counter c3-main draws comes from the core's `git status` of a real worktree,
/// and the fixture's current worktree is current.
#[test]
fn ac_tree_04_c3_main_counters_come_from_real_git() {
    case(
        "ac_tree_04_c3_main_counters_come_from_real_git",
        Some("AC-TREE-04"),
        "c3-main",
        "unit",
        || {
            let mut driver = Scenario::new("c3-main").backend(Backend::NoGpu).open();
            let id = |fixture: &str| real_id("base-c3", fixture);
            let root = root_of(&mut driver);
            let (counters, current) = driver.cx.update(|cx| {
                let tree = root.read(cx).projects().read(cx).tree();
                let counters: Vec<(String, String)> = tree
                    .rows()
                    .iter()
                    .filter_map(|r| match &r.kind {
                        RowKind::Worktree(w) => Some((r.key.ui_key(), w.counters.clone())),
                        RowKind::Folder(_) => None,
                    })
                    .collect();
                (counters, tree.selected_id().map(str::to_owned))
            });
            let want = [
                ("w_zk_main", ""),
                ("w_ui_mockups", "* ↑2 ↓1"),
                ("w_fix_pty", "↓1"),
                ("w_login", "* ↑2"),
                ("w_pty_spike", ""),
                ("w_log_replay", "↑4"),
                ("w_herdr_main", "↓3"),
                ("w_scrollback_log", "*"),
            ];
            let want: Vec<(String, String)> = want.iter().map(|(w, c)| (id(w), (*c).to_owned())).collect();
            assert_eq!(
                counters, want,
                "rows in fixture order with their counters (dotfiles folded)"
            );
            assert_eq!(current, Some(id("w_ui_mockups")));
            let shot = driver.capture();
            assert!(
                shot.has_id(&part("branch", &id("w_login"))),
                "the aliased worktree shows its branch"
            );
            assert!(!shot.has_id(&part("branch", &id("w_fix_pty"))));
        },
    );
}

/// AC-TREE-17: `Ctrl+Shift+↑/↓` in the focused tree send `worktree.update` / `project.update {id, order}`; the
/// rows move when the core's events arrive. The order is restored, as the core is shared by the c3 scenarios.
#[test]
fn ac_tree_17_reorder_reaches_the_core_and_moves_the_rows() {
    case(
        "ac_tree_17_reorder_reaches_the_core_and_moves_the_rows",
        Some("AC-TREE-17"),
        "s-walk-tree",
        "interact",
        || {
            let mut driver = Scenario::new("c3-main").backend(Backend::NoGpu).open();
            let id = |fixture: &str| real_id("base-c3", fixture);
            let (login, fix) = (id("w_login"), id("w_fix_pty"));
            driver.keys("ctrl-shift-e down down");
            driver.keys("ctrl-shift-up");
            until(&mut driver, "w_login above w_fix_pty", |k| before(k, &login, &fix));
            driver.keys("ctrl-shift-down");
            until(&mut driver, "the original order", |k| before(k, &fix, &login));

            let (zk, herdr) = (id("p_zookeepr"), id("p_herdr_app"));
            // From the current row (ui-mockups) down to herdr-app.
            driver.keys("escape ctrl-shift-e down down down down down down");
            driver.keys("ctrl-shift-up");
            until(&mut driver, "herdr-app first", |k| before(k, &herdr, &zk));
            driver.keys("ctrl-shift-down");
            until(&mut driver, "zookeepr first again", |k| before(k, &zk, &herdr));
        },
    );
}

/// AC-TREE-23: the `c3-keyboard` frame against its approved baseline; advisory until the baseline is approved.
#[test]
fn ac_tree_23_c3_keyboard_golden() {
    case(
        "ac_tree_23_c3_keyboard_golden",
        Some("AC-TREE-23"),
        "c3-keyboard",
        "golden",
        || {
            let shot = Scenario::new("c3-keyboard").render();
            assert!(shot.has_id("panel"), "the panel is what the golden shows");
            shot.golden();
        },
    );
}
