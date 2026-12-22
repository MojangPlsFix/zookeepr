//! M2.U4 panel filter through the harness: `Ctrl+Shift+F` focuses `panel.filter`, typing filters the PROJECTS
//! tree (matches, muted ancestors, bright matched characters), `No matches`, Escape, the field's geometry and
//! hairline, the steady caret, and c3-filter against base-c3's FakeCore. AC-PANEL-03 – 08, 10 – 13, AC-KEY-06.

use std::time::Duration;

use crate::harness::{Backend, Scenario, Spec, case, fake_core::real_id, ids::Rect};
use crate::layout::metric;
use crate::panel::App;
use crate::tree::{
    GROUP, P_DOT, P_HERDR, P_ZK, W_HERDR_MAIN, W_LOGIN, W_REPLAY, W_SCROLL, W_UI, c3_app, has_ink, part, root_of, row,
    row_keys,
};

fn keys(app: &App) -> Vec<String> {
    app.root.read_with(&app.driver.cx, |root, cx| {
        root.projects()
            .read(cx)
            .tree()
            .rows()
            .iter()
            .map(|r| r.key.ui_key())
            .collect()
    })
}

fn search_focused(app: &mut App) -> bool {
    let root = app.root.clone();
    app.driver
        .cx
        .update_window(app.driver.window, |_, window, cx| {
            root.read(cx).projects().read(cx).search_focused(window, cx)
        })
        .expect("window open")
}

fn query(app: &App) -> String {
    app.root.read_with(&app.driver.cx, |root, cx| {
        root.projects().read(cx).tree().query().to_owned()
    })
}

#[test]
fn ac_panel_06_ctrl_shift_f_focuses_the_filter_and_typing_filters() {
    case(
        "ac_panel_06_ctrl_shift_f_focuses_the_filter_and_typing_filters",
        Some("AC-PANEL-06"),
        "c3-main",
        "interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-panel-06");
            assert!(!search_focused(&mut app));
            app.driver.keys("ctrl-shift-f");
            assert!(search_focused(&mut app), "AC-KEY-06: the chord focuses the filter");
            app.driver.type_text("log");
            assert_eq!(query(&app), "log");
            assert_eq!(
                keys(&app),
                [P_ZK, W_LOGIN, GROUP, W_REPLAY, P_HERDR, W_SCROLL],
                "AC-PANEL-07: the matches and their ancestors, in tree order"
            );
            // From the hidden panel the chord shows it first.
            app.driver.keys("escape escape ctrl-shift-b");
            assert!(!app.root.read_with(&app.driver.cx, |r, _| r.ui_state().panel.visible));
            app.driver.keys("ctrl-shift-f");
            assert!(app.root.read_with(&app.driver.cx, |r, _| r.ui_state().panel.visible));
            assert!(search_focused(&mut app));
        },
    );
}

#[test]
fn ac_panel_07_08_09_log_leaves_matches_with_muted_ancestors_and_bright_matches() {
    case(
        "ac_panel_07_08_09_log_leaves_matches_with_muted_ancestors_and_bright_matches",
        Some("AC-PANEL-08"),
        "c3-filter",
        "unit, probe",
        || {
            let mut app = c3_app(Backend::selected(), "ac-panel-08");
            app.driver.keys("ctrl-shift-f").type_text("log");
            let marks = app.root.read_with(&app.driver.cx, |root, cx| {
                root.projects().read(cx).tree().marks().to_vec()
            });
            let ancestors: Vec<bool> = marks.iter().map(|m| m.ancestor).collect();
            assert_eq!(ancestors, [true, false, true, false, true, false]);
            assert_eq!(
                (marks[1].name.clone(), marks[1].branch.clone()),
                (Some(0..3), Some(5..8))
            );
            let shot = app.driver.capture();
            for hidden in [W_UI, W_HERDR_MAIN, P_DOT] {
                shot.assert_absent(&row(hidden));
            }
            assert!(
                shot.bounds_of("panel.tree.header.count").w > 0.0,
                "AC-PANEL-11: the header keeps its count"
            );
            if !shot.backend.has_pixels() {
                return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
            }
            let spec = Spec::get();
            let (muted, fg, strong) = (spec.color("muted"), spec.color("fg"), spec.color("fg_strong"));
            for key in [P_ZK, GROUP, P_HERDR] {
                let name = shot.bounds_of(&part("name", key));
                assert!(has_ink(&shot, name, muted), "{key}: a muted ancestor");
                assert!(
                    !has_ink(&shot, name, fg) && !has_ink(&shot, name, strong),
                    "{key}: no fg ink"
                );
            }
            let swatch = |n: &str| crate::harness::spec::Rgb::parse(spec.raw["swatches"][n].as_str().expect("swatch"));
            assert!(
                has_ink(&shot, shot.bounds_of(&part("icon", P_ZK)), swatch("clay").expect("hex")),
                "an ancestor keeps its icon tint"
            );
            for key in [W_LOGIN, W_REPLAY, W_SCROLL] {
                let name = shot.bounds_of(&part("name", key));
                assert!(has_ink(&shot, name, strong), "{key}: the match is fg_strong");
                assert!(has_ink(&shot, name, fg) || key == W_REPLAY, "{key}: the rest stays fg");
            }
            // At the default 220 px panel the branch has given way (AC-TREE-06); its match is in the marks above.
            // AC-PANEL-09: no match background, the row stays bg.
            let r = shot.bounds_of(&part("name", W_LOGIN));
            assert_eq!(shot.pixel(r.x as u32, (r.y + 1.0) as u32), spec.color("bg"));
        },
    );
}

#[test]
fn ac_panel_10_12_13_project_match_no_match_and_escape() {
    case(
        "ac_panel_10_12_13_project_match_no_match_and_escape",
        Some("AC-PANEL-13"),
        "s-filter-project",
        "interact, unit",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-panel-13");
            let all = keys(&app);
            app.driver.keys("ctrl-shift-f").type_text("HERDR");
            assert_eq!(
                keys(&app),
                [P_HERDR, W_HERDR_MAIN, W_SCROLL],
                "a matching project with its subtree"
            );
            app.driver.keys("ctrl-a backspace").type_text("zzz");
            let shot = app.driver.capture();
            assert!(keys(&app).is_empty());
            assert!(shot.has_id("panel.tree.no_matches"), "AC-PANEL-12");
            assert!(shot.ids_matching("panel.tree.row:").is_empty());
            app.driver.keys("escape");
            assert_eq!(
                (query(&app), keys(&app)),
                (String::new(), all),
                "Escape clears the query"
            );
            assert!(search_focused(&mut app));
            app.driver.keys("escape");
            assert!(!search_focused(&mut app), "Escape on an empty query leaves the field");
        },
    );
}

#[test]
fn ac_panel_03_04_05_the_field_has_a_hairline_and_a_steady_caret() {
    case(
        "ac_panel_03_04_05_the_field_has_a_hairline_and_a_steady_caret",
        Some("AC-PANEL-04"),
        "s-filter-focus-empty",
        "layout, probe, perf",
        || {
            let mut app = c3_app(Backend::selected(), "ac-panel-04");
            let shot = app.driver.capture();
            let field = shot.bounds_of("panel.filter");
            let x = metric("rail", "width") + 1.0 + metric("panel", "filter_margin_x");
            assert_eq!(
                field,
                Rect {
                    x,
                    y: metric("panel", "head_height") + metric("panel", "filter_margin_top"),
                    w: metric("panel", "width") - 1.0 - 2.0 * metric("panel", "filter_margin_x"),
                    h: metric("panel", "filter_height"),
                }
            );
            let header = shot.bounds_of("panel.tree.header");
            assert_eq!(header.y, field.bottom() + metric("panel", "filter_margin_bottom"));
            let spec = Spec::get();
            if shot.backend.has_pixels() {
                let (cx, by) = (field.center().0 as u32, (field.bottom() - 0.5) as u32);
                assert_eq!(shot.pixel(cx, by), spec.color("line"), "unfocused hairline");
                assert_eq!(
                    shot.pixel(cx, (field.y + 2.0) as u32),
                    spec.color("bg"),
                    "no box or fill"
                );
                assert!(has_ink(&shot, shot.bounds_of("panel.filter.icon"), spec.color("muted")));
            }
            app.driver.keys("ctrl-shift-f");
            let focused = app.driver.capture();
            app.driver.advance(Duration::from_millis(600));
            let later = app.driver.capture();
            if !focused.backend.has_pixels() {
                return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
            }
            let (cx, by) = (field.center().0 as u32, (field.bottom() - 0.5) as u32);
            assert_eq!(focused.pixel(cx, by), spec.color("fg"), "focused hairline");
            let (x0, y0, x1, y1) = focused.device_rect(field);
            for y in y0..y1 {
                for x in x0..x1 {
                    assert_eq!(
                        focused.pixel(x, y),
                        later.pixel(x, y),
                        "AC-PANEL-05: no blink at ({x}, {y})"
                    );
                }
            }
        },
    );
}

/// c3-filter against base-c3's FakeCore: the core's rows, filtered by the scenario's steps.
#[test]
fn ac_panel_07_c3_filter_scenario_rows() {
    case(
        "ac_panel_07_c3_filter_scenario_rows",
        Some("AC-PANEL-07"),
        "c3-filter",
        "unit",
        || {
            let mut driver = Scenario::new("c3-filter").backend(Backend::NoGpu).open();
            let id = |f: &str| real_id("base-c3", f);
            let want: Vec<String> = [
                "p_zookeepr",
                "w_login",
                "g_experiments",
                "w_log_replay",
                "p_herdr_app",
                "w_scrollback_log",
            ]
            .iter()
            .map(|f| id(f))
            .collect();
            assert_eq!(row_keys(&mut driver), want);
            let root = root_of(&mut driver);
            let count = driver.cx.update(|cx| root.read(cx).projects().read(cx).tree().count());
            assert_eq!(count, Some(3));
        },
    );
}
