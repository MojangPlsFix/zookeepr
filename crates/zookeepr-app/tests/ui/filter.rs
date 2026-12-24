//! M2.U4 the project filter through the harness: `Ctrl+Shift+S` or the Projects header's glyph opens `panel.filter`
//! under the header, typing filters the PROJECTS tree (matches, muted ancestors, bright matched characters), `No
//! matches`, Escape, when the line and the glyph show, the field's geometry and hairline, the steady caret, and
//! c3-filter against base-c3's FakeCore. AC-PANEL-04 – 08, 10 – 13, 46, AC-KEY-06.

use std::time::Duration;

use crate::harness::{Backend, Scenario, Spec, case, fake_core::real_id, ids::Rect, render::Driver};
use crate::layout::metric;
use crate::pal::{terminal_focused, tree_focused};
use crate::panel::App;
use crate::tree::{
    GROUP, P_DOT, P_HERDR, P_ZK, W_HERDR_MAIN, W_LOGIN, W_REPLAY, W_SCROLL, W_UI, c3_app, has_ink, part, root_of, row,
    row_keys,
};
use crate::tree_actions::{blank, muted_icon};
use zookeepr_app::icons::Icon;

const HEADER: &str = "panel.tree.header";
const GLYPH: &str = "panel.tree.header.filter";

/// `[copy] <key>`.
fn copy(key: &str) -> &'static str {
    Spec::get().raw["copy"][key].as_str().expect("a copy string")
}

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

fn filter_focused(app: &mut App) -> bool {
    let root = app.root.clone();
    app.driver
        .cx
        .update_window(app.driver.window, |_, window, cx| {
            root.read(cx).projects().read(cx).filter_focused(window, cx)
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
            assert!(!filter_focused(&mut app));
            app.driver.keys("ctrl-shift-s");
            assert!(filter_focused(&mut app), "AC-KEY-06: the chord focuses the filter");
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
            app.driver.keys("ctrl-shift-s");
            assert!(app.root.read_with(&app.driver.cx, |r, _| r.ui_state().panel.visible));
            assert!(filter_focused(&mut app));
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
            app.driver.keys("ctrl-shift-s").type_text("log");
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
            app.driver.keys("ctrl-shift-s").type_text("HERDR");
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
            assert!(filter_focused(&mut app));
            app.driver.keys("escape");
            assert!(!filter_focused(&mut app), "Escape on an empty query leaves the field");
        },
    );
}

/// AC-PANEL-46: the line stands directly under the Projects header, inside its margins, and pushes only the tree down.
#[test]
fn ac_panel_04_05_46_the_line_has_a_hairline_and_a_steady_caret() {
    case(
        "ac_panel_04_05_46_the_line_has_a_hairline_and_a_steady_caret",
        Some("AC-PANEL-04"),
        "s-filter-focus-empty",
        "layout, probe, perf",
        || {
            let mut app = c3_app(Backend::selected(), "ac-panel-04");
            let closed = app.driver.capture();
            closed.assert_absent("panel.filter");
            app.driver.keys("ctrl-shift-s");
            let focused = app.driver.capture();
            app.driver.advance(Duration::from_millis(600));
            let later = app.driver.capture();
            let header = focused.bounds_of(HEADER);
            assert_eq!(header, closed.bounds_of(HEADER));
            let field = focused.bounds_of("panel.filter");
            assert_eq!(
                field,
                Rect {
                    x: metric("rail", "width") + 1.0 + metric("panel", "filter_margin_x"),
                    y: header.bottom(),
                    w: metric("panel", "width") - 1.0 - 2.0 * metric("panel", "filter_margin_x"),
                    h: metric("panel", "filter_height"),
                }
            );
            let moved = focused.bounds_of(&row(P_ZK)).y - closed.bounds_of(&row(P_ZK)).y;
            assert_eq!(moved, field.h + metric("panel", "filter_margin_bottom"));
            if !focused.backend.has_pixels() {
                return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
            }
            let spec = Spec::get();
            let (cx, by) = (field.center().0 as u32, (field.bottom() - 0.5) as u32);
            assert_eq!(focused.pixel(cx, by), spec.color("fg"), "focused hairline");
            assert_eq!(
                focused.pixel(cx, (field.y + 2.0) as u32),
                spec.color("bg"),
                "no box or fill"
            );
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
            // With a text and the focus elsewhere the line stays, its hairline at rest.
            app.driver.type_text("log").keys("tab");
            let rest = app.driver.capture();
            assert_eq!(rest.pixel(cx, by), spec.color("line"), "unfocused hairline");
        },
    );
}

/// AC-PANEL-46: the line shows while it has focus or a text. A click on the header's glyph opens it with focus, a second
/// one closes it while it is empty and focuses it while it filters; Escape clears, then closes and returns focus to the
/// terminal; leaving it empty any other way closes it too.
#[test]
fn ac_panel_46_a_the_filter_line_opens_and_closes() {
    case(
        "ac_panel_46_a_the_filter_line_opens_and_closes",
        Some("AC-PANEL-46"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").backend(Backend::NoGpu).open();
            let shown = |d: &mut Driver| d.capture().has_id("panel.filter");
            let typed = |d: &mut Driver| {
                let root = root_of(d);
                d.cx.update(|cx| root.read(cx).projects().read(cx).tree().query().to_owned())
            };
            assert!(!shown(&mut d));
            d.hover(HEADER).click(GLYPH);
            assert_eq!(d.capture().focus(), Some("panel.filter.input"));
            d.click(GLYPH);
            assert!(!shown(&mut d), "a second click closes the empty line");
            assert!(terminal_focused(&mut d));

            d.click(GLYPH);
            d.type_text("log").keys("tab");
            assert!(tree_focused(&mut d), "Tab goes on to the tree");
            assert!(shown(&mut d), "a filter keeps its line");
            d.click(GLYPH);
            assert_eq!(d.capture().focus(), Some("panel.filter.input"));
            assert_eq!(typed(&mut d), "log", "the glyph never drops a filter");
            d.keys("escape");
            assert_eq!(typed(&mut d), "");
            assert!(shown(&mut d), "Escape clears first");
            d.keys("escape");
            assert!(
                !shown(&mut d) && terminal_focused(&mut d),
                "then closes, back to the terminal"
            );

            // Left empty by Tab, by a click elsewhere and by the search.
            d.keys("ctrl-shift-s tab");
            assert!(!shown(&mut d) && tree_focused(&mut d));
            d.keys("ctrl-shift-s");
            d.click("term");
            assert!(!shown(&mut d));
            d.keys("ctrl-shift-s ctrl-shift-o");
            assert!(!shown(&mut d));
            d.keys("escape");
            assert!(terminal_focused(&mut d));
        },
    );
}

/// AC-PANEL-46: the header's glyph draws nothing at rest and shows, `muted`, while the header is hovered and as long as a
/// filter is on; hovering it names it with its chord. It stands beside the `+`.
#[test]
fn ac_panel_46_b_the_header_glyph_shows_on_hover_and_while_filtering() {
    case(
        "ac_panel_46_b_the_header_glyph_shows_on_hover_and_while_filtering",
        Some("AC-PANEL-46"),
        "s-hover-header",
        "probe",
        || {
            let mut app = c3_app(Backend::selected(), "ac-panel-46");
            let rest = app.driver.capture();
            let (glyph, add) = (rest.bounds_of(GLYPH), rest.bounds_of("panel.tree.header.add"));
            assert_eq!(
                (glyph.right() + metric("panel", "section_header_gap"), glyph.y),
                (add.x, add.y)
            );
            app.driver.hover(HEADER);
            let hovered = app.driver.capture();
            app.driver.hover(GLYPH).advance(Duration::from_millis(600));
            let tip = copy("tooltip_filter");
            let text = app.driver.text_dump();
            assert!(text.has(tip), "{:?}", text.strings());
            app.driver
                .keys("ctrl-shift-s")
                .type_text("log")
                .keys("tab")
                .hover(&row(P_ZK));
            let filtering = app.driver.capture();
            if !rest.backend.has_pixels() {
                return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
            }
            assert!(blank(&rest, GLYPH), "absent at rest");
            assert!(muted_icon(&hovered, GLYPH, Icon::Filter), "shown on hover");
            assert!(
                muted_icon(&filtering, GLYPH, Icon::Filter),
                "shown while a filter is on"
            );
            assert!(blank(&filtering, "panel.tree.header.add"), "the `+` is not");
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
