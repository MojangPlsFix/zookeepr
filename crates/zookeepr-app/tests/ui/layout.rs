//! Root layout slots (M1.U3, M1.U4; D26, `layout-c3.html`): the rail, panel, tab strip and terminal geometry
//! against `ui-spec.toml [metrics]`, panel collapse and its persistence in `ui.json`, and window bounds
//! persistence. Slot contents (rail buttons, panel sections, tabs, the grid) are their own tasks' tests.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use gpui::{AppContext as _, TestAppContext, size};
use zookeepr_app::{
    ui::{fonts::ui_font, root::RootView, window::StdUiFs},
    vm::ui_state::{SAVE_DEBOUNCE_MS, Source, UiState, UiStore, WindowGeometry},
};

use crate::harness::{
    Backend, Scenario, Spec, case,
    ids::Rect,
    probe::{TextRun, calibrate_text},
    render::{Driver, new_context},
    scenario::Fixture,
};

/// `[metrics.<section>] <key>` as logical px.
pub fn metric(section: &str, key: &str) -> f32 {
    Spec::get().raw["metrics"][section][key]
        .as_integer()
        .unwrap_or_else(|| panic!("ui-spec has no metrics.{section}.{key}")) as f32
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

#[test]
fn ac_rail_01_rail_slot_spans_the_window_height() {
    case(
        "ac_rail_01_rail_slot_spans_the_window_height",
        Some("AC-RAIL-01"),
        "c3-main",
        "layout, probe",
        || {
            let shot = Scenario::new("c3-main").render();
            let rail = metric("rail", "width");
            assert_eq!(shot.bounds_of("rail"), rect(0.0, 0.0, rail, 800.0));
            let (line, bg) = (Spec::get().color("line"), Spec::get().color("bg"));
            for y in [0, 31, 400, 799] {
                assert_eq!(shot.pixel(rail as u32, y), line, "rail hairline at x = {rail}, y = {y}");
                assert_eq!(
                    shot.pixel(rail as u32 - 1, y),
                    bg,
                    "x = {} must not be a hairline",
                    rail - 1.0
                );
            }
        },
    );
}

#[test]
fn ac_panel_01_panel_slot_geometry() {
    case(
        "ac_panel_01_panel_slot_geometry",
        Some("AC-PANEL-01"),
        "c3-main",
        "layout, probe",
        || {
            let shot = Scenario::new("c3-main").render();
            let (rail, panel) = (metric("rail", "width"), metric("panel", "width"));
            assert_eq!(shot.bounds_of("panel"), rect(rail + 1.0, 0.0, panel, 800.0));
            let right = (rail + panel) as u32; // the panel's right hairline is its last column
            let (line, bg) = (Spec::get().color("line"), Spec::get().color("bg"));
            for y in [0, 31, 400, 799] {
                assert_eq!(shot.pixel(right, y), line, "panel hairline at x = {right}, y = {y}");
            }
            // The head is the panel's top 32 px with its hide tool `head_padding_right` from the right hairline.
            let head = metric("panel", "head_height");
            assert_eq!(shot.bounds_of("panel.head"), rect(rail + 1.0, 0.0, panel - 1.0, head));
            let tool = metric("panel", "tool");
            let hide = shot.bounds_of("panel.head.hide");
            assert_eq!((hide.w, hide.h), (tool, tool));
            assert_eq!(hide.right(), rail + panel - metric("panel", "head_padding_right"));
            let centre = (head - 1.0) / 2.0;
            assert!(
                (hide.center().1 - centre).abs() <= shot.layout_tolerance(),
                "hide tool centre {} != {centre}: centred in the head above its hairline",
                hide.center().1
            );
            assert_eq!(shot.pixel(rail as u32 + 1, 400), bg);
        },
    );
}

#[test]
fn ac_panel_02_head_names_the_environment() {
    case(
        "ac_panel_02_head_names_the_environment",
        Some("AC-PANEL-02"),
        "c3-main",
        "layout, probe",
        || {
            let shot = Scenario::new("c3-main").render();
            let rail = metric("rail", "width");
            let head = shot.bounds_of("panel.head");
            let name = shot.bounds_of("panel.head.name");
            // `head_padding_left` from the panel's left edge, vertically centred above the head's hairline, and
            // clear of the hide tool.
            assert_eq!(name.x, rail + 1.0 + metric("panel", "head_padding_left"));
            let centre = (head.h - 1.0) / 2.0;
            assert!(
                (name.center().1 - centre).abs() <= shot.layout_tolerance(),
                "name centre {} != {centre}",
                name.center().1
            );
            assert!(name.right() <= shot.bounds_of("panel.head.hide").x);
            if shot.backend.has_pixels() {
                // c3-main shows `wsl:Ubuntu`: its label at `type.roles.panel_head`.
                let spec = Spec::get();
                let (bg, strong) = (spec.color("bg"), spec.color("fg_strong"));
                let run = TextRun {
                    text: "WSL · Ubuntu".into(),
                    font: ui_font(500),
                    size: 13.0,
                    origin: (name.x, name.y),
                };
                shot.probe_text(name, &calibrate_text(&shot, &run, strong, bg), bg, strong);
            }
        },
    );
}

#[test]
fn ac_tabs_01_strip_spans_the_work_column() {
    case(
        "ac_tabs_01_strip_spans_the_work_column",
        Some("AC-TABS-01"),
        "c3-main",
        "layout, probe",
        || {
            let shot = Scenario::new("c3-main").render();
            let left = metric("rail", "width") + 1.0 + metric("panel", "width");
            let strip = metric("strip", "height");
            assert_eq!(shot.bounds_of("tabs"), rect(left, 0.0, 1280.0 - left, strip));
            shot.assert_same_bottom("tabs", "panel.head");
            // The hairline breaks under the active tab (c3-main's first tab, AC-TOK-05): sample right of it.
            let line = Spec::get().color("line");
            let after_active = shot.strip_tabs()[0].bounds.right() as u32;
            for x in [after_active, 700, 1279] {
                assert_eq!(shot.pixel(x, strip as u32 - 1), line, "strip hairline at x = {x}");
            }
            shot.assert_absent("tabs.worktree");
        },
    );
}

#[test]
fn ac_term_01_terminal_fills_the_work_column_below_the_strip() {
    case(
        "ac_term_01_terminal_fills_the_work_column_below_the_strip",
        Some("AC-TERM-01"),
        "c3-main",
        "layout",
        || {
            let shot = Scenario::new("c3-main").backend(Backend::NoGpu).render();
            let left = metric("rail", "width") + 1.0 + metric("panel", "width");
            let strip = metric("strip", "height");
            assert_eq!(shot.bounds_of("term"), rect(left, strip, 1280.0 - left, 800.0 - strip));
            shot.assert_vertical_order(&["tabs", "term"]);
            // No right panel and no splits (D26): nothing but the rail, the panel and one work column, each once;
            // every other element belongs to one of them.
            const SLOTS: [&str; 4] = ["rail", "panel", "tabs", "term"];
            for slot in SLOTS {
                assert_eq!(shot.ids.iter().filter(|b| b.id == slot).count(), 1, "one {slot}");
            }
            for b in &shot.ids {
                let id = b.id.as_str();
                assert!(
                    id == "window.root"
                        || SLOTS
                            .iter()
                            .any(|slot| id == *slot || id.strip_prefix(slot).is_some_and(|rest| rest.starts_with('.'))),
                    "{id} is outside the rail, the panel and the work column"
                );
            }
        },
    );
}

#[test]
fn ac_rail_16_collapsed_panel_keeps_the_rail() {
    case(
        "ac_rail_16_collapsed_panel_keeps_the_rail",
        Some("AC-RAIL-16"),
        "c3-collapsed",
        "layout",
        || {
            let narrow = Scenario::new("s-narrow").backend(Backend::NoGpu).render();
            let collapsed = Scenario::new("c3-collapsed").backend(Backend::NoGpu).render();
            assert_eq!(collapsed.bounds_of("rail"), narrow.bounds_of("rail"));
            assert_eq!(
                collapsed.bounds_of("rail"),
                rect(0.0, 0.0, metric("rail", "width"), 700.0)
            );
            collapsed.assert_absent("panel");
            // The work column starts right after the rail hairline.
            let left = metric("rail", "width") + 1.0;
            assert_eq!(
                collapsed.bounds_of("tabs"),
                rect(left, 0.0, 900.0 - left, metric("strip", "height"))
            );
            let strip = metric("strip", "height");
            assert_eq!(
                collapsed.bounds_of("term"),
                rect(left, strip, 900.0 - left, 700.0 - strip)
            );
            // Behind the arrows stands the show-panel tool (`metrics.strip.collapsed_*`), above the strip hairline.
            let worktree = collapsed.bounds_of("tabs.worktree");
            let left = left + zookeepr_app::vm::tabs::NAV_WIDTH;
            assert_eq!((worktree.x, worktree.y, worktree.h), (left, 0.0, strip - 1.0));
            let tool = collapsed.bounds_of("tabs.show_panel");
            assert_eq!(tool.x, left + metric("strip", "collapsed_label_padding_left"));
            assert_eq!(tool.w, metric("strip", "collapsed_toggle_width"));
            collapsed.assert_inside("tabs.show_panel", "tabs.worktree");
        },
    );
}

/// AC-RAIL-21: the usage buttons the rail shows with the panel open are the same ones, at the same bounds and
/// with the same ink, with it collapsed (D26: the rail never collapses). The readings are c3-main's, which reach the
/// root as its core's `usage.changed` (`harness::usage_fixture`).
#[test]
fn ac_rail_21_collapsed_panel_keeps_the_usage_buttons() {
    case(
        "ac_rail_21_collapsed_panel_keeps_the_usage_buttons",
        Some("AC-RAIL-21"),
        "c3-collapsed",
        "layout",
        || {
            let mut driver = Scenario::new("c3-main").size(900.0, 700.0).open();
            let open = driver.capture();

            driver.keys("ctrl-shift-b");
            let collapsed = driver.capture();
            collapsed.assert_absent("panel");

            let ids: Vec<&str> = open
                .ids
                .iter()
                .map(|b| b.id.as_str())
                .filter(|id| id.starts_with("rail.usage"))
                .collect();
            assert_eq!(ids.len(), 9, "three buttons with an icon and a value each: {ids:?}");
            for id in ids {
                assert_eq!(
                    collapsed.bounds_of(id),
                    open.bounds_of(id),
                    "{id} moved with the panel collapsed"
                );
            }
            // The values and tones are the same pixels: the rail is unchanged from the usage group down.
            if let (Some(a), Some(b)) = (&open.image, &collapsed.image) {
                let width = ((metric("rail", "width") + 1.0) * open.scale) as u32;
                let top = (open.bounds_of("rail.usage:claude").y * open.scale) as u32;
                let column = |image: &image::RgbaImage| {
                    image::imageops::crop_imm(image, 0, top, width, image.height() - top).to_image()
                };
                assert!(
                    column(a) == column(b),
                    "the rail's pixels changed with the panel collapsed"
                );
            }
        },
    );
}

#[test]
fn ac_rail_16_collapsed_hairlines() {
    case(
        "ac_rail_16_collapsed_hairlines",
        Some("AC-RAIL-16"),
        "c3-collapsed",
        "probe",
        || {
            let shot = Scenario::new("c3-collapsed").render();
            let (line, bg) = (Spec::get().color("line"), Spec::get().color("bg"));
            let rail = metric("rail", "width") as u32;
            assert_eq!(shot.pixel(rail, 600), line);
            // The worktree slot's right hairline; no panel hairline remains at 264.
            let worktree = shot.bounds_of("tabs.worktree");
            assert_eq!(shot.pixel(worktree.right() as u32 - 1, 16), line);
            assert_eq!(shot.pixel(264, 600), bg);
        },
    );
}

/// A per-test state dir under the cargo tmp dir, emptied first.
fn state_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("ui-homes")
        .join(format!("{name}-{}", std::process::id()))
        .join("state");
    // A leftover of an earlier run of the same pid is replaced.
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Opens the app root after its first snapshot with `ui.json` in `dir`, the way `ui/window.rs` does.
fn open_persisted(dir: &Path) -> (Driver, Source) {
    let (mut cx, missing) = new_context(Backend::NoGpu);
    let mut store = UiStore::new(Box::new(StdUiFs), dir, std::process::id());
    let loaded = store.load(0);
    let source = loaded.source;
    let notifies = Rc::new(Cell::new(0));
    let window = Driver::open_view(&mut cx, (1280.0, 800.0), notifies.clone(), move |window, cx| {
        cx.new(|cx| {
            let mut root = RootView::new(loaded.state, Some(store), window, cx);
            root.show_layout(cx);
            root
        })
    });
    let fixture = Fixture::load("c3-main");
    let driver = Driver::from_parts(
        cx,
        window,
        Backend::NoGpu,
        &fixture,
        1.0,
        (1280.0, 800.0),
        missing,
        notifies,
    );
    (driver, source)
}

fn saved(dir: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(dir.join("ui.json")).expect("ui.json written");
    serde_json::from_str(&text).expect("ui.json is JSON")
}

/// The way back stands in the strip also while there is no worktree to name beside it.
#[test]
fn ac_panel_29_the_panel_comes_back_without_a_project() {
    case(
        "ac_panel_29_the_panel_comes_back_without_a_project",
        Some("AC-PANEL-29"),
        "f3-empty",
        "interact, layout",
        || {
            let mut driver = Scenario::new("f3-empty").open();
            driver.click("panel.head.hide");
            let shot = driver.capture();
            shot.assert_absent("panel");
            shot.assert_inside("tabs.show_panel", "tabs.worktree");
            let (label, tool) = (shot.bounds_of("tabs.worktree"), shot.bounds_of("tabs.show_panel"));
            let around =
                metric("strip", "collapsed_label_padding_left") + metric("strip", "collapsed_label_padding_right");
            assert_eq!(label.w, tool.w + around + 1.0, "no gap for a name");
            // The work column has the panel's way to a first project meanwhile.
            shot.assert_inside("term.empty", "term");
            driver.click("term.add_project");
            let root = crate::tree::root_of(&mut driver);
            assert!(driver.cx.update(|cx| root.read(cx).palette().is_some()));
            driver.keys("escape");
            driver.click("tabs.show_panel");
            let shot = driver.capture();
            assert!(shot.has_id("panel") && shot.has_id("panel.tree.add_project"));
            shot.assert_absent("term.add_project");
            drop(driver);

            // Too narrow for the panel there is no tool, so nothing stands before the tabs.
            let mut narrow = Scenario::new("f3-empty").size(420.0, 400.0).open();
            let shot = narrow.capture();
            shot.assert_absent("tabs.worktree");
            shot.assert_inside("term.add_project", "term");
        },
    );
}

#[test]
fn ac_panel_29_toggle_collapses_and_visibility_survives_restart() {
    case(
        "ac_panel_29_toggle_collapses_and_visibility_survives_restart",
        Some("AC-PANEL-29"),
        "c3-collapsed",
        "interact",
        || {
            let dir = state_dir("ac-panel-29");
            let (mut driver, source) = open_persisted(&dir);
            assert_eq!(source, Source::Empty);
            assert!(driver.capture().has_id("panel"));

            // `Ctrl+Shift+B` collapses: the rail stays, the strip gains the show-panel tool.
            driver.keys("ctrl-shift-b");
            let shot = driver.capture();
            shot.assert_absent("panel");
            assert!(shot.has_id("rail") && shot.has_id("tabs.show_panel"));
            // Written once, debounced (PLAN §Atomic writes: 300–500 ms).
            assert!(
                !dir.join("ui.json").exists(),
                "no synchronous write for a cosmetic change"
            );
            driver.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            assert_eq!(saved(&dir)["panel"]["visible"], false);
            assert_eq!(saved(&dir)["version"], zookeepr_app::vm::ui_state::VERSION);
            drop(driver);

            // Restart: the panel stays collapsed; the same chord restores it.
            let (mut driver, source) = open_persisted(&dir);
            assert_eq!(source, Source::Primary);
            driver.capture().assert_absent("panel");
            driver.keys("ctrl-shift-b");
            assert!(driver.capture().has_id("panel"));
            driver.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            assert_eq!(saved(&dir)["panel"]["visible"], true);

            // `panel.head.hide` collapses and `tabs.show_panel` restores.
            driver.click("panel.head.hide");
            driver.capture().assert_absent("panel");
            driver.click("tabs.show_panel");
            assert!(driver.capture().has_id("panel"));
            // A burst of changes inside the debounce window is one write of the final state.
            driver.keys("ctrl-shift-b ctrl-shift-b ctrl-shift-b");
            driver.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            assert_eq!(saved(&dir)["panel"]["visible"], false);
            // Only the published file and its backup remain: no temp or quarantine files.
            let mut names: Vec<String> = std::fs::read_dir(&dir)
                .expect("state dir")
                .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            assert_eq!(names, ["ui.json", "ui.json.bak"]);
        },
    );
}

/// M1.U3: the window's bounds are written to `ui.json` after a resize and read back by the next start.
#[gpui::test]
fn window_bounds_persist_in_ui_json(cx: &mut TestAppContext) {
    let dir = state_dir("window-bounds");
    let mut store = UiStore::new(Box::new(StdUiFs), &dir, std::process::id());
    let state = store.load(0).state;
    let (root, cx) = cx.add_window_view(|window, cx| RootView::new(state, Some(store), window, cx));
    cx.simulate_resize(size(gpui::px(1500.0), gpui::px(900.0)));
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(SAVE_DEBOUNCE_MS));
    cx.run_until_parked();
    let geometry = root.read_with(cx, |root, _| root.ui_state().window);
    let expected = WindowGeometry {
        w: 1500,
        h: 900,
        ..geometry.expect("bounds recorded")
    };
    assert_eq!(geometry, Some(expected));

    let mut reopened = UiStore::new(Box::new(StdUiFs), &dir, std::process::id());
    let back = reopened.load(0);
    assert_eq!(back.source, Source::Primary);
    assert_eq!(back.state.window, Some(expected));
    assert_eq!(
        back.state,
        UiState {
            window: Some(expected),
            ..UiState::default()
        }
    );
}
