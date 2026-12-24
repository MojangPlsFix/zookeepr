//! R9 section headers on c3-main's tree (fed directly, as `tree.rs` does): the Projects header's geometry, type and
//! count (AC-PANEL-14) and its zero letter-spacing (AC-PANEL-15). Attention and Agents are M3 sections; at M2 the
//! tree's Projects header is the only one drawn.

use gpui::{SharedString, TextRun as Run, px};
use zookeepr_app::ui::fonts::ui_font;

use crate::harness::{
    Backend, Spec, case,
    ids::Rect,
    probe::{TextRun, calibrate_text},
    render::{Driver, Shot},
};
use crate::layout::metric;
use crate::tree::c3_app;

/// AC-PANEL-11 on c3-filter (query `log`): no match counter is painted and the Projects header keeps the total.
#[test]
fn ac_panel_11_no_match_counter_and_the_header_keeps_the_total() {
    case(
        "ac_panel_11_no_match_counter_and_the_header_keeps_the_total",
        Some("AC-PANEL-11"),
        "c3-filter",
        "text",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-panel-11");
            app.driver.keys("ctrl-shift-s").type_text("log");
            let (query, count, rows) = app.root.read_with(&app.driver.cx, |root, cx| {
                let tree = root.projects().read(cx).tree();
                (tree.query().to_owned(), tree.count(), tree.rows().len())
            });
            assert_eq!((query.as_str(), count), ("log", Some(3)));
            assert!(rows < 12, "the query filters the tree ({rows} rows)");
            let painted = app.driver.text_dump();
            let strings = painted.strings();
            assert!(
                strings.iter().all(|s| !s.to_lowercase().contains("match")),
                "a match counter is painted: {strings:?}"
            );
            let shot = app.driver.capture();
            let count = shot.bounds_of("panel.tree.header.count");
            assert!(shot.bounds_of("panel.tree.header").contains(&count));
            assert!(painted.has("3"), "the header count reads 3: {strings:?}");
        },
    );
}

/// `[type.roles] <role>.<key>`.
fn role(role: &str, key: &str) -> f32 {
    let v = &Spec::get().raw["type"]["roles"][role][key];
    v.as_float()
        .or_else(|| v.as_integer().map(|i| i as f64))
        .unwrap_or_else(|| panic!("type.roles.{role}.{key}")) as f32
}

fn copy(key: &str) -> String {
    Spec::get().raw["copy"][key].as_str().unwrap_or_default().to_owned()
}

/// The shaped width of `text` in Geist at `role`'s size and weight, with no letter-spacing.
fn shaped_width(driver: &mut Driver, text: &str, role_name: &str) -> f32 {
    let (size, weight) = (role(role_name, "size"), role(role_name, "weight") as u16);
    driver
        .cx
        .update_window(driver.window, |_, window, _| {
            let run = Run {
                len: text.len(),
                font: ui_font(weight),
                color: gpui::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            f32::from(
                window
                    .text_system()
                    .shape_line(SharedString::from(text.to_owned()), px(size), &[run], None)
                    .width,
            )
        })
        .expect("window open")
}

/// The header's title box: from the side padding to the count, on the count's line box.
fn title_box(shot: &Shot) -> Rect {
    let (header, count) = (
        shot.bounds_of("panel.tree.header"),
        shot.bounds_of("panel.tree.header.count"),
    );
    let padding = Spec::get().raw["metrics"]["panel_side_padding"]
        .as_integer()
        .expect("panel_side_padding") as f32;
    let x = header.x + padding;
    Rect {
        x,
        y: count.y,
        w: count.x - metric("panel", "section_header_gap") - x,
        h: count.h,
    }
}

#[test]
fn ac_panel_14_15_projects_header_metrics_type_and_count() {
    case(
        "ac_panel_14_15_projects_header_metrics_type_and_count",
        Some("AC-PANEL-14"),
        "c3-main",
        "layout, probe",
        || {
            let mut app = c3_app(Backend::selected(), "ac-panel-14");
            let shot = app.driver.capture();
            let painted = app.driver.text_dump();
            assert!(painted.has(&copy("section_projects")), "{:?}", painted.strings());
            let header_runs: Vec<_> = painted
                .text_runs()
                .filter(|r| r.text == copy("section_projects") || r.text == "3")
                .map(|r| (r.text.clone(), r.size, r.weight()))
                .collect();
            let (size, weight) = (role("section_header", "size"), role("section_header", "weight") as u16);
            assert!(
                header_runs
                    .iter()
                    .any(|(t, s, w)| *t == copy("section_projects") && (*s, *w) == (size, weight)),
                "the title at type.roles.section_header: {header_runs:?}"
            );
            assert_eq!(role("section_header", "size"), role("section_count", "size"));
            let (panel, header) = (shot.bounds_of("panel"), shot.bounds_of("panel.tree.header"));
            shot.assert_height("panel.tree.header", metric("panel", "section_header_height"));
            assert_eq!(header.x, panel.x, "the header starts at the panel edge");
            // The count sits `section_header_gap` after the title, whose ink starts at the side padding.
            let title = title_box(&shot);
            // Layout sizes a text box to the shaped width rounded up to a whole px (DirectWrite advances are
            // fractional); any tracking would add to every one of the title's gaps.
            let width = shaped_width(&mut app.driver, &copy("section_projects"), "section_header");
            assert!(
                (title.w - width.ceil()).abs() <= shot.layout_tolerance(),
                "AC-PANEL-15: the title box is {} wide, the shaped string {width}",
                title.w
            );
            let count_width = shaped_width(&mut app.driver, "3", "section_count");
            shot.assert_width("panel.tree.header.count", count_width.ceil());
            if shot.backend.has_pixels() {
                let spec = Spec::get();
                assert_eq!(role("section_header", "letter_spacing"), 0.0);
                let (bg, muted) = (spec.color("bg"), spec.color("muted"));
                let run = |text: &str, at: Rect| TextRun {
                    text: text.into(),
                    font: ui_font(role("section_header", "weight") as u16),
                    size: role("section_header", "size"),
                    origin: (at.x, at.y),
                };
                // Title and count in `muted`, each matching the same string painted alone (no tracking).
                shot.probe_text(
                    title,
                    &calibrate_text(&shot, &run(&copy("section_projects"), title), muted, bg),
                    bg,
                    muted,
                );
                let count = shot.bounds_of("panel.tree.header.count");
                shot.probe_text(count, &calibrate_text(&shot, &run("3", count), muted, bg), bg, muted);
                shot.scan_region(Some(header), &[bg, muted], &[]);
            }
        },
    );
}
