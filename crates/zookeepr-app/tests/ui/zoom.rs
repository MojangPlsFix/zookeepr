//! Zoom through the app root (M1.U8, D30a; the user's 2026-12-14 decision): `Ctrl+=`/`Ctrl+-`/`Ctrl+0` change the
//! terminal cell and the level survives a restart in `ui.json`; `UI zoom: 150%` scales the panel and tab strip
//! text and rows while widths stay. AC-A11Y-09.

use std::time::Duration;

use serde_json::json;
use zookeepr_app::vm::{metrics::ZoomStep, ui_state::SAVE_DEBOUNCE_MS};
use zookeepr_proto::model::{ProjectView, Worktree};

use crate::{
    harness::{Backend, case},
    panel::{App, open_root, saved, state_dir},
};

fn cell(app: &mut App) -> (u32, u32) {
    let root = app.root.clone();
    app.driver
        .cx
        .update(|cx| root.read(cx).terminal_cell())
        .expect("terminal cell")
}

fn zoom_percent(app: &mut App) -> (u16, u16) {
    let root = app.root.clone();
    let zoom = app.driver.cx.update(|cx| root.read(cx).zoom());
    (zoom.terminal.percent(), zoom.ui.percent())
}

fn run_action(app: &mut App, id: &str) -> bool {
    let root = app.root.clone();
    let done = app
        .driver
        .cx
        .update_window(app.driver.window, |_, window, cx| {
            root.update(cx, |root, cx| root.hand(cx).run_action(id, window, cx))
        })
        .expect("run_action");
    app.driver.cx.run_until_parked();
    done
}

#[test]
fn terminal_zoom_chords_change_the_cell_and_survive_a_restart() {
    case(
        "terminal_zoom_chords_change_the_cell_and_survive_a_restart",
        Some("AC-A11Y-09"),
        "s-panel-resize",
        "interact",
        || {
            let dir = state_dir("zoom-terminal");
            let mut app = open_root(Backend::NoGpu, &dir);
            let normal = cell(&mut app);
            app.driver.keys("ctrl-=");
            let zoomed = cell(&mut app);
            assert!(zoomed.0 > normal.0 && zoomed.1 > normal.1, "{normal:?} -> {zoomed:?}");
            assert_eq!(zoom_percent(&mut app), (110, 100), "the chord zooms the terminal only");
            app.driver.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            assert_eq!(saved(&dir)["terminal_zoom"], 1);
            assert_eq!(saved(&dir)["zoom"], 0);
            drop(app);

            // Restart: the terminal opens at 110 %.
            let mut app = open_root(Backend::NoGpu, &dir);
            assert_eq!(cell(&mut app), zoomed);
            app.driver.keys("ctrl-- ctrl-- ctrl--");
            assert_eq!(zoom_percent(&mut app), (80, 100));
            app.driver.keys("ctrl-0");
            assert_eq!(cell(&mut app), normal);
            // Ctrl++ (Ctrl+Shift+= as GPUI reports it) zooms in too; Ctrl+Shift+- is not a zoom chord.
            app.driver.keys("ctrl-+ ctrl-shift--");
            assert_eq!(zoom_percent(&mut app), (110, 100));
            // The palette row sets the level directly.
            assert!(run_action(&mut app, "zoom.terminal.300"));
            app.driver.keys("ctrl-=");
            assert_eq!(zoom_percent(&mut app), (300, 100), "clamped at 300 %");
            app.driver.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            assert_eq!(saved(&dir)["terminal_zoom"], ZoomStep::MAX.step());
        },
    );
}

#[test]
fn ui_zoom_150_scales_text_and_rows_not_widths() {
    case(
        "ui_zoom_150_scales_text_and_rows_not_widths",
        Some("AC-A11Y-09"),
        "s-panel-resize",
        "layout",
        || {
            let dir = state_dir("zoom-ui");
            let mut app = open_root(Backend::NoGpu, &dir);
            let project: ProjectView = serde_json::from_value(json!({
                "env": "native", "id": "p_0000000a", "name": "zookeepr", "root": "/home/nokafor/src/zookeepr",
                "kind": "git", "order": 0,
            }))
            .expect("project");
            let worktree: Worktree = serde_json::from_value(json!({
                "id": "w_000000a1", "project": "p_0000000a", "env": "native", "name": "main",
                "path": "/home/nokafor/src/zookeepr", "main": true, "order": 0, "branch": "main",
                "status": {"ahead": 1},
            }))
            .expect("worktree");
            let root = app.root.clone();
            app.driver
                .cx
                .update(|cx| root.update(cx, |root, cx| root.set_tree(&[project], &[worktree], cx)));
            let ids = [
                "panel.head",
                "tabs",
                "panel.tree.header",
                "panel.tree.header.count",
                "panel.tree.row:p_0000000a",
                "panel.tree.row.name:p_0000000a",
                "panel.tree.row:w_000000a1",
                "panel.tree.row.git:w_000000a1",
            ];
            let shot = app.driver.capture();
            let before: Vec<_> = ids.iter().map(|id| shot.bounds_of(id)).collect();
            let panel = shot.bounds_of("panel").w;

            assert!(run_action(&mut app, "zoom.ui.150"));
            assert_eq!(zoom_percent(&mut app), (100, 150), "UI zoom leaves the terminal alone");
            let shot = app.driver.capture();
            let tolerance = shot.layout_tolerance();
            for (id, before) in ids.iter().zip(&before) {
                let after = shot.bounds_of(id);
                assert!(
                    (after.h - before.h * 1.5).abs() <= tolerance,
                    "{id}: height {} -> {}, want x1.5",
                    before.h,
                    after.h
                );
            }
            // The head and the strip stay level; the panel keeps its width.
            assert_eq!(shot.bounds_of("panel.head").h, shot.bounds_of("tabs").h);
            assert_eq!(shot.bounds_of("panel").w, panel);
            app.driver.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            assert_eq!(saved(&dir)["zoom"], 3);

            assert!(run_action(&mut app, "zoom.ui.100"));
            let shot = app.driver.capture();
            for (id, before) in ids.iter().zip(&before) {
                assert_eq!(shot.bounds_of(id), *before, "{id} back at 100 %");
            }
        },
    );
}
