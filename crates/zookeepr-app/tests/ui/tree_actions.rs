//! M2.U1 PROJECTS tree, hover and keys: the hovered row's actions (`+` new worktree in its project, `⋯` its
//! palette actions) and the Projects header's `+` (Add project), absent at rest; `worktree.next/prev` by chord,
//! rebound chord and palette; git updates that leave focus and selection alone. AC-TREE-11 (actions), AC-TREE-12,
//! AC-PANEL-16, AC-KEY-10, AC-KEY-13.

use std::collections::BTreeMap;

use serde_json::json;
use zookeepr_app::{
    icons::Icon,
    ui::root::{RootEvent, RootView},
    vm::{
        keymap::{DEFAULT_KEYS, Keymap},
        palette::{Mode, Step},
        tabs::ICON_SMALL,
        tree::RowKey,
    },
};

use crate::harness::{Backend, Scenario, Spec, case, fake_core::real_id, render::Driver};
use crate::panel::App;
use crate::tree::{
    P_HERDR, W_FIX, W_HERDR_MAIN, W_LOGIN, W_REPLAY, W_SCROLL, W_SPIKE, W_UI, W_ZK_MAIN, c3, c3_app, events, feed,
    root_of, row,
};

fn actions(key: &str) -> String {
    format!("panel.tree.row.actions:{key}")
}

fn add(key: &str) -> String {
    format!("panel.tree.row.actions.add:{key}")
}

fn more(key: &str) -> String {
    format!("panel.tree.row.actions.more:{key}")
}

const HEADER: &str = "panel.tree.header";
const HEADER_ADD: &str = "panel.tree.header.add";

fn read<T>(app: &App, f: impl FnOnce(&RootView, &gpui::App) -> T) -> T {
    app.root.read_with(&app.driver.cx, |root, cx| f(root, cx))
}

fn current(app: &App) -> Option<String> {
    read(app, |root, cx| {
        root.projects().read(cx).tree().selected_id().map(str::to_owned)
    })
}

fn cursor(app: &App) -> Option<RowKey> {
    read(app, |root, cx| root.projects().read(cx).tree().cursor().cloned())
}

/// The open palette's mode and row keys.
fn palette(root: &RootView, cx: &gpui::App) -> Option<(Mode, Vec<String>)> {
    root.palette().map(|p| {
        let p = p.read(cx).palette();
        (p.mode().clone(), p.items().iter().map(|i| i.id.to_string()).collect())
    })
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

/// Whether every device pixel of `id` is `colors.bg`: nothing drawn there.
pub(crate) fn blank(shot: &crate::harness::render::Shot, id: &str) -> bool {
    let bg = Spec::get().color("bg");
    let (x0, y0, x1, y1) = shot.device_rect(shot.bounds_of(id));
    (y0..y1).all(|y| (x0..x1).all(|x| shot.pixel(x, y) == bg))
}

/// Whether `id` holds the `muted` 12 px `icon` (`metrics.icon_small`), centred.
pub(crate) fn muted_icon(shot: &crate::harness::render::Shot, id: &str, icon: Icon) -> bool {
    shot.icons_inked(&[(id, icon, ICON_SMALL)], Spec::get().color("muted"))
}

/// AC-TREE-11: no row shows actions at rest; the hovered worktree or project row shows `+` then `⋯`
/// right-aligned inside `metrics.tree.padding_right`, `muted`, over its `fill_hover`, and nothing outside the row
/// changes.
#[test]
fn ac_tree_11_hover_reveals_the_row_actions() {
    case(
        "ac_tree_11_hover_reveals_the_row_actions",
        Some("AC-TREE-11"),
        "s-hover-project",
        "probe",
        || {
            let mut app = c3_app(Backend::selected(), "ac-tree-11-actions");
            let before = app.driver.capture();
            assert!(
                before.ids_matching("panel.tree.row.actions").is_empty(),
                "no actions at rest"
            );
            let pad = crate::layout::metric("tree", "padding_right");
            let lead = crate::layout::metric("tree", "lead");
            for key in [W_FIX, P_HERDR] {
                app.driver.hover(&row(key));
                let shot = app.driver.capture();
                let (r, plus, dots) = (
                    shot.bounds_of(&row(key)),
                    shot.bounds_of(&add(key)),
                    shot.bounds_of(&more(key)),
                );
                assert_eq!(
                    shot.ids_matching("panel.tree.row.actions:").len(),
                    1,
                    "{key}: only the hovered row"
                );
                shot.assert_inside(&actions(key), &row(key));
                let tol = shot.layout_tolerance();
                assert!(
                    (r.right() - pad - dots.right()).abs() <= tol,
                    "{key}: ⋯ ends at the padding"
                );
                assert!(
                    plus.right() <= dots.x && (plus.w - lead).abs() <= tol,
                    "{key}: + then ⋯, lead squares"
                );
                if !shot.backend.has_pixels() {
                    continue;
                }
                let hover = Spec::get().color("fill_hover");
                assert!(
                    shot.icons_inked(
                        &[(&add(key), Icon::Add, ICON_SMALL), (&more(key), Icon::More, ICON_SMALL)],
                        Spec::get().color("muted")
                    ),
                    "{key}: muted glyphs"
                );
                let a = shot.bounds_of(&actions(key));
                assert_eq!(
                    shot.pixel((a.x + 1.0) as u32, (a.y + 1.0) as u32),
                    hover,
                    "{key}: on the row's fill"
                );
                let (x0, y0, x1, y1) = shot.device_rect(r);
                for y in (0..shot.pixels().height()).step_by(3) {
                    for x in (0..shot.pixels().width()).step_by(3) {
                        if !((x0..x1).contains(&x) && (y0..y1).contains(&y)) {
                            assert_eq!(
                                shot.pixel(x, y),
                                before.pixel(x, y),
                                "{key}: ({x}, {y}) outside the row"
                            );
                        }
                    }
                }
            }
        },
    );
}

/// AC-TREE-11 on the keyboard cursor row, which shows the actions too (DECISIONS "Hover states and the row menu") but
/// has no fill: the strip still covers what the row draws beneath it, so fix-pty's `↓1` does not show through `⋯`.
/// Its pixels equal those of the strip on pty-spike, a cursor row with no counters.
#[test]
fn ac_tree_11_the_cursor_rows_actions_cover_its_counters() {
    case(
        "ac_tree_11_the_cursor_rows_actions_cover_its_counters",
        Some("AC-TREE-11"),
        "c3-keyboard",
        "probe",
        || {
            let mut app = c3_app(Backend::selected(), "ac-tree-11-cursor");
            app.driver.keys("ctrl-shift-e down");
            assert_eq!(cursor(&app), Some(RowKey::Worktree(W_FIX.into())));
            let fix = app.driver.capture();
            app.driver.keys("down down down");
            assert_eq!(cursor(&app), Some(RowKey::Worktree(W_SPIKE.into())));
            let spike = app.driver.capture();
            if !fix.backend.has_pixels() {
                return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
            }
            let (x0, y0, x1, y1) = fix.device_rect(fix.bounds_of(&actions(W_FIX)));
            let (sx, sy, sx1, sy1) = spike.device_rect(spike.bounds_of(&actions(W_SPIKE)));
            assert_eq!((x1 - x0, y1 - y0), (sx1 - sx, sy1 - sy), "same strip size");
            for y in 0..y1 - y0 {
                for x in 0..x1 - x0 {
                    assert_eq!(
                        fix.pixel(x0 + x, y0 + y),
                        spike.pixel(sx + x, sy + y),
                        "({x}, {y}) of the strip: the row shows through"
                    );
                }
            }
        },
    );
}

/// AC-TREE-12: `⋯` opens the palette of that row's actions (those the disconnected root runs), with the cursor on
/// the row so they act on it; the row's own click does not run.
#[test]
fn ac_tree_12_more_opens_the_rows_actions() {
    case(
        "ac_tree_12_more_opens_the_rows_actions",
        Some("AC-TREE-12"),
        "s-hover-project",
        "interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-tree-12-more");
            app.driver.hover(&row(W_FIX)).click(&more(W_FIX));
            let open = read(&app, palette);
            assert_eq!(
                open,
                Some((
                    Mode::Commands,
                    [
                        "worktree.rename",
                        "worktree.move",
                        "worktree.move_up",
                        "worktree.move_down"
                    ]
                    .map(String::from)
                    .to_vec()
                ))
            );
            assert_eq!(cursor(&app), Some(RowKey::Worktree(W_FIX.into())));
            assert_eq!(current(&app).as_deref(), Some(W_UI), "the row was not opened");
            app.driver.keys("enter");
            let modal = read(&app, |root, cx| {
                root.edit_modal().map(|m| m.read(cx).edit().initial_name().to_owned())
            });
            assert_eq!(modal.as_deref(), Some("fix-pty"), "Rename worktree… on the row");
            app.driver.keys("escape");

            app.driver.hover(&row(P_HERDR)).click(&more(P_HERDR));
            let rows = read(&app, palette).map(|(_, rows)| rows);
            assert_eq!(
                rows,
                Some(
                    ["project.rename", "group.create", "project.move_up", "project.move_down"]
                        .map(String::from)
                        .to_vec()
                )
            );
            app.driver.keys("escape");
            assert!(read(&app, palette).is_none());
            assert!(events(&app).is_empty(), "no selection change announced");
        },
    );
}

/// AC-TREE-12: a click on `⋯`'s place opens the row's actions even when no pointer move came first (the user's
/// 2026-12-17 Windows retest: the first click folded the project), and never folds the row; so does `+`'s place.
#[test]
fn ac_tree_12_more_without_a_prior_move() {
    case(
        "ac_tree_12_more_without_a_prior_move",
        Some("AC-TREE-12"),
        "s-hover-project",
        "interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-tree-12-still");
            let rows = |app: &App| read(app, |root, cx| root.projects().read(cx).tree().rows().len());
            let before = rows(&app);
            let shot = app.driver.capture();
            assert!(
                shot.ids_matching("panel.tree.row.actions").is_empty(),
                "nothing hovered"
            );
            let r = shot.bounds_of(&row(P_HERDR));
            let pad = crate::layout::metric("tree", "padding_right");
            let lead = crate::layout::metric("tree", "lead");
            let margin = crate::layout::metric("tree", "lead_margin");
            let dots = (r.right() - pad - lead / 2.0, r.center().1);
            app.driver.click_still(dots);
            let rows_of = read(&app, palette).map(|(_, rows)| rows);
            assert_eq!(
                rows_of,
                Some(
                    ["project.rename", "group.create", "project.move_up", "project.move_down"]
                        .map(String::from)
                        .to_vec()
                ),
                "the first click opened the row's menu"
            );
            assert_eq!(rows(&app), before, "the project did not fold");
            app.driver.keys("escape");
            let plus = (dots.0 - lead - margin, dots.1);
            app.driver.click_still(plus);
            assert_eq!(rows(&app), before, "`+`'s place does not fold the project");
            // The same kind of click on the row's middle does fold it.
            app.driver.click_still(r.center());
            assert_ne!(rows(&app), before, "a click on the row folds it");
        },
    );
}

/// AC-TREE-12 against base-c3's FakeCore: `+` on a project (or on one of its worktrees) opens `New worktree ›` for
/// that project, not the current worktree's, and so does `New worktree…` in the row's right-click menu; `⋯` lists the
/// connected row actions too (remove, reveal).
#[test]
fn ac_tree_12_plus_opens_new_worktree_for_that_project() {
    case(
        "ac_tree_12_plus_opens_new_worktree_for_that_project",
        Some("AC-TREE-12"),
        "s-hover-project",
        "interact",
        || {
            let mut driver = Scenario::new("c3-main").backend(Backend::NoGpu).open();
            let id = |fixture: &str| real_id("base-c3", fixture);
            let step_project = |driver: &mut Driver| {
                let root = root_of(driver);
                driver.cx.update(|cx| match palette(root.read(cx), cx) {
                    Some((Mode::Text(Step::NewWorktree(source)), _)) => Some(source.project),
                    _ => None,
                })
            };
            let (herdr, zk) = (id("p_herdr_app"), id("p_zookeepr"));
            driver.hover(&row(&herdr)).click(&add(&herdr));
            assert_eq!(step_project(&mut driver), Some(herdr.clone()));
            driver.keys("escape");
            driver.right_click(&row(&herdr));
            let root = root_of(&mut driver);
            let rows = driver.cx.update(|cx| palette(root.read(cx), cx).map(|(_, rows)| rows));
            assert_eq!(
                rows.and_then(|r| r.first().cloned()).as_deref(),
                Some("worktree.create")
            );
            driver.keys("enter");
            assert_eq!(step_project(&mut driver), Some(herdr), "the clicked project's");
            driver.keys("escape ctrl-shift-n");
            assert_eq!(
                step_project(&mut driver),
                Some(zk.clone()),
                "the chord's is the current one's again"
            );
            driver.keys("escape");
            let fix = id("w_fix_pty");
            driver.hover(&row(&fix)).click(&add(&fix));
            assert_eq!(step_project(&mut driver), Some(zk));
            driver.keys("escape");

            driver.hover(&row(&fix)).click(&more(&fix));
            let root = root_of(&mut driver);
            let rows = driver.cx.update(|cx| palette(root.read(cx), cx).map(|(_, rows)| rows));
            let want = [
                "worktree.create",
                "worktree.rename",
                "worktree.move",
                "worktree.reveal",
                "worktree.copy_path",
                "worktree.copy_branch",
                "worktree.move_up",
                "worktree.move_down",
                "worktree.remove",
            ];
            assert_eq!(rows, Some(want.map(String::from).to_vec()));
            driver.keys("escape");
            let other = id("w_herdr_main");
            driver.right_click(&row(&other)).keys("enter");
            assert_eq!(
                step_project(&mut driver),
                Some(id("p_herdr_app")),
                "the clicked worktree's"
            );
            driver.keys("escape");
            let current = driver.cx.update(|cx| {
                root.read(cx)
                    .projects()
                    .read(cx)
                    .tree()
                    .selected_id()
                    .map(str::to_owned)
            });
            assert_eq!(current, Some(id("w_ui_mockups")), "the actions changed no selection");
        },
    );
}

/// AC-PANEL-16: the header's `+` draws nothing at rest, appears while the header is hovered, and runs Add project on a
/// click. It is no Tab stop (FIXTURES §7.2.1 goes Attention → tree), and Escape gives the keys back to where they were.
#[test]
fn ac_panel_16_header_add_shows_on_hover_and_takes_no_focus() {
    case(
        "ac_panel_16_header_add_shows_on_hover_and_takes_no_focus",
        Some("AC-PANEL-16"),
        "s-hover-header",
        "probe",
        || {
            let mut app = c3_app(Backend::selected(), "ac-panel-16");
            let add_step = |app: &App| matches!(read(app, palette), Some((Mode::Text(Step::AddProject), _)));
            let shot = app.driver.capture();
            shot.assert_inside(HEADER_ADD, HEADER);
            let tol = shot.layout_tolerance();
            let pad = Spec::get().raw["metrics"]["panel_side_padding"]
                .as_integer()
                .expect("panel_side_padding") as f32;
            // 24 px take the click; the sign in them stands where a row's does.
            let add = shot.bounds_of(HEADER_ADD);
            assert_eq!((add.w, add.h), (24.0, 24.0));
            let sign = shot.bounds_of(HEADER).right() - pad - 8.0;
            assert!((add.x + 12.0 - sign).abs() <= tol, "{add:?}");
            let pixels = shot.backend.has_pixels();
            if pixels {
                assert!(blank(&shot, HEADER_ADD), "absent at rest");
            }
            app.driver.hover(HEADER);
            let shot = app.driver.capture();
            if pixels {
                assert!(muted_icon(&shot, HEADER_ADD, Icon::Add), "shown on hover");
            }
            app.driver.hover(&row(W_FIX));
            if pixels {
                assert!(blank(&app.driver.capture(), HEADER_ADD), "gone with the pointer");
            }

            app.driver.keys("ctrl-shift-e");
            app.driver
                .cx
                .update_window(app.driver.window, |_, window, cx| window.focus_prev(cx))
                .expect("window open");
            assert_ne!(app.driver.capture().focus(), Some(HEADER_ADD), "no Tab stop");

            app.driver.hover(HEADER).click(HEADER_ADD);
            assert!(add_step(&app), "a click runs Add project");
            app.driver.hover(&row(W_FIX)).keys("escape");
            let shot = app.driver.capture();
            assert_ne!(shot.focus(), Some(HEADER_ADD));
            if pixels {
                assert!(blank(&shot, HEADER_ADD), "gone with the pointer");
            }
        },
    );
}

/// AC-KEY-10: `Ctrl+Shift+]`/`[` step through the visible worktrees (folded `dotfiles` skipped, wrapping); both
/// are rebindable under `[keys]` and run from the palette.
#[test]
fn ac_key_10_worktree_next_prev_by_chord_rebinding_and_palette() {
    case(
        "ac_key_10_worktree_next_prev_by_chord_rebinding_and_palette",
        Some("AC-KEY-10"),
        "c3-main",
        "interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-key-10");
            let mut walked = Vec::new();
            for _ in 0..7 {
                app.driver.keys("ctrl-shift-]");
                walked.extend(current(&app));
            }
            let order = [W_FIX, W_LOGIN, W_SPIKE, W_REPLAY, W_HERDR_MAIN, W_SCROLL, W_ZK_MAIN];
            assert_eq!(walked, order, "visible tree order, wrapping past the folded dotfiles");
            app.driver.keys("ctrl-shift-[");
            assert_eq!(current(&app).as_deref(), Some(W_SCROLL));

            let keys: BTreeMap<String, String> = [
                ("worktree.next".to_owned(), "Ctrl+Shift+Y".to_owned()),
                ("worktree.prev".to_owned(), "Ctrl+Shift+K".to_owned()),
            ]
            .into();
            let (keymap, warnings) = Keymap::from_config(&keys, DEFAULT_KEYS.iter().map(|(id, _)| *id));
            assert!(warnings.is_empty(), "{warnings:?}");
            let root = app.root.clone();
            app.driver
                .cx
                .update(|cx| root.update(cx, |root, cx| root.set_keymap(keymap, cx)));
            app.driver.keys("ctrl-shift-]");
            assert_eq!(current(&app).as_deref(), Some(W_SCROLL), "the old chord is free");
            app.driver.keys("ctrl-shift-y");
            assert_eq!(current(&app).as_deref(), Some(W_ZK_MAIN));
            app.driver.keys("ctrl-shift-k ctrl-shift-k");
            assert_eq!(current(&app).as_deref(), Some(W_HERDR_MAIN));

            app.driver.keys("ctrl-shift-p");
            let chord = read(&app, |root, cx| {
                root.palette().and_then(|p| {
                    let item = p
                        .read(cx)
                        .palette()
                        .items()
                        .iter()
                        .find(|i| i.id == "worktree.next")?
                        .clone();
                    item.chord.map(|c| c.to_string())
                })
            });
            assert_eq!(
                chord.as_deref(),
                Some("Ctrl+Shift+Y"),
                "the palette row shows the rebound chord"
            );
            app.driver.type_text("next worktree").keys("enter");
            assert_eq!(current(&app).as_deref(), Some(W_SCROLL));
            app.driver
                .keys("ctrl-shift-p")
                .type_text("previous worktree")
                .keys("enter");
            assert_eq!(current(&app).as_deref(), Some(W_HERDR_MAIN));
        },
    );
}

/// AC-KEY-13: a git update of every worktree (the core's `upsert`s, here fed directly) leaves the focused tree
/// focused, its cursor and the current worktree where they were, and announces no selection.
#[test]
fn ac_key_13_git_updates_move_neither_focus_nor_selection() {
    case(
        "ac_key_13_git_updates_move_neither_focus_nor_selection",
        Some("AC-KEY-13"),
        "c3-main",
        "unit",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-key-13");
            app.driver.keys("ctrl-shift-e down");
            let (projects, mut worktrees) = c3();
            for w in &mut worktrees {
                w.status = serde_json::from_value(json!({"unstaged": 4, "behind": 2})).ok();
            }
            feed(&mut app, &projects, &worktrees);
            assert_eq!(cursor(&app), Some(RowKey::Worktree(W_FIX.into())));
            assert_eq!(current(&app).as_deref(), Some(W_UI));
            assert!(tree_focused(&mut app));
            assert!(
                !events(&app).iter().any(|e| matches!(e, RootEvent::SelectWorktree(_))),
                "no selection change announced"
            );
        },
    );
}
