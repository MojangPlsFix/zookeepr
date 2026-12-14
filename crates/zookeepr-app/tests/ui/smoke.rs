//! M0.S3 gate scenes through the harness (TEST-PLAN §11 M1.U0, §12): headless render + readback, exact token
//! probes, scan, layout from `ui_id` bounds, scales, the app's `--fixture` root, and the `Tracked` ↔
//! `debug_bounds` self-test.

use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, Window,
    div, px,
};
use zookeepr_app::ui::test_ids::{UiIdRecord, UiIds, ui_id};

use crate::harness::{
    Backend, Scenario, Spec, case,
    scenario::Fixture,
    scenes::{FONT_ROWS, gate},
};

#[test]
fn smoke_gate_grid_renders_and_reads_back() {
    case(
        "smoke_gate_grid_renders_and_reads_back",
        None,
        "s-gate-grid",
        "probe, scan, layout",
        || {
            let spec = Spec::get();
            let shot = Scenario::new("s-gate-grid").render();
            let (bg, fg) = (spec.color("bg"), spec.color("fg"));
            let (w, h) = shot.logical;
            // Corners outside the text are exact `bg`.
            shot.probe_px((4.0, 4.0), bg);
            shot.probe_px((w - 5.0, h - 5.0), bg);
            // Layout: the whole grid lies inside the window, below the title, 60 lines of round(13 × 1.15) px.
            shot.assert_inside("gate.grid", "window");
            shot.assert_inside("gate.title", "window");
            shot.assert_vertical_order(&["gate.title", "gate.grid"]);
            shot.assert_height("gate.grid", gate::ROWS as f32 * spec.terminal_line_px());
            let grid = shot.bounds_of("gate.grid");
            assert_eq!((grid.x, grid.y), (gate::MARGIN, gate::GRID_TOP));
            // Every grid pixel is bg, fg or an anti-aliased blend of the two; the grid is full of ink.
            shot.scan_region(Some(grid), &[bg, fg], &[]);
            let (x0, y0, x1, y1) = shot.device_rect(grid);
            let image = shot.pixels();
            let lit = (y0..y1)
                .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                .filter(|&(x, y)| image.get_pixel(x, y).0[0] > 0x80)
                .count();
            let cells = gate::ROWS * gate::COLS;
            assert!(lit > cells * 4, "grid lit {lit} device px for {cells} cells");
            assert!(
                shot.missing_glyphs.is_empty(),
                "missing glyphs: {:?}",
                shot.missing_glyphs
            );
        },
    );
}

#[test]
fn smoke_gate_grid_golden() {
    case("smoke_gate_grid_golden", None, "s-gate-grid", "golden", || {
        Scenario::new("s-gate-grid").render().golden();
    });
}

#[test]
fn smoke_font_fixture_every_scale() {
    case(
        "smoke_font_fixture_every_scale",
        None,
        "s-font-fixture",
        "probe, layout",
        || {
            let spec = Spec::get();
            for &scale in &spec.a11y.scales {
                let shot = Scenario::new("s-font-fixture").scale(scale).render();
                // Readback size is checked in capture; rows are present in order and inside the window.
                let rows: Vec<String> = (1..=9).map(|n| format!("font.row:{n}")).collect();
                let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
                shot.assert_vertical_order(&rows);
                for row in &rows {
                    shot.assert_inside(row, "window");
                }
                let (w, h) = shot.logical;
                shot.probe_px((w - 5.0, h - 5.0), spec.color("bg"));
                // Embedded fonts only: the one expected gap is Braille (row 5), which becomes a sprite (D28, M1.U6).
                let braille = FONT_ROWS
                    .iter()
                    .find(|(id, _)| *id == "5")
                    .map(|(_, text)| *text)
                    .unwrap_or_default();
                let unexpected: Vec<&String> = shot
                    .missing_glyphs
                    .iter()
                    .filter(|g| !g.chars().all(|c| braille.contains(c)))
                    .collect();
                assert!(
                    unexpected.is_empty(),
                    "@{scale}: missing non-Braille glyphs {unexpected:?}"
                );
            }
        },
    );
}

#[test]
fn smoke_app_fixture_first_frame_is_bg() {
    case(
        "smoke_app_fixture_first_frame_is_bg",
        None,
        "s-first-frame",
        "probe, layout",
        || {
            let shot = Scenario::new("s-first-frame").render();
            shot.probe_region(shot.window_rect(), Spec::get().color("bg"));
            assert_eq!(shot.bounds_of("window.root"), shot.window_rect());
        },
    );
}

#[test]
fn smoke_no_gpu_backend_keeps_layout_and_skips_pixels() {
    case(
        "smoke_no_gpu_backend_keeps_layout_and_skips_pixels",
        None,
        "s-first-frame",
        "layout",
        || {
            let shot = Scenario::new("s-first-frame")
                .backend(Backend::NoGpu)
                .size(640.0, 400.0)
                .render();
            assert!(shot.image.is_none());
            assert_eq!(shot.logical, (640.0, 400.0));
            assert_eq!(shot.bounds_of("window.root"), shot.window_rect());
            let skipped =
                std::panic::catch_unwind(|| shot.pixels().width()).expect_err("pixels on no-gpu must not pass");
            let message = skipped.downcast_ref::<String>().cloned().unwrap_or_default();
            assert!(message.starts_with("skipped(backend)"), "{message}");
        },
    );
}

#[test]
fn smoke_adapter_recorded() {
    case("smoke_adapter_recorded", None, "s-first-frame", "report", || {
        let shot = Scenario::new("s-first-frame").render();
        if shot.backend.has_pixels() {
            assert!(!shot.adapter.is_empty(), "the renderer logged no adapter line");
        }
    });
}

#[test]
fn harness_every_fixture_loads_with_a_known_scene() {
    for fixture in Fixture::all() {
        assert!(
            ["app-fixture", "gate-grid", "font-fixture"].contains(&fixture.scene.as_str()),
            "{}: {}",
            fixture.id,
            fixture.scene
        );
        assert!(
            fixture.available.starts_with('M'),
            "{}: available {}",
            fixture.id,
            fixture.available
        );
    }
}

#[test]
#[should_panic(expected = "unknown scenario")]
fn harness_scenario_without_fixture_is_refused() {
    let _ = Scenario::new("s-no-such-scenario");
}

#[test]
fn harness_backend_names_round_trip() {
    for backend in [Backend::GpuHeadless, Backend::GpuNativeHidden, Backend::NoGpu] {
        assert_eq!(Backend::parse(backend.name()), Some(Some(backend)));
    }
    assert_eq!(Backend::parse("auto"), Some(None));
    assert_eq!(Backend::parse("warp"), None);
}

/// A box with both a `debug_selector` and a `ui_id`, for the §12.5 self-test.
struct BoundsProbe;

impl Render for BoundsProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p(px(13.0)).child(ui_id(
            div()
                .id("probe")
                .debug_selector(|| "smoke.box".into())
                .w(px(123.0))
                .h(px(45.0))
                .ml(px(7.0)),
            "smoke.box",
        ))
    }
}

/// TEST-PLAN §12.5: `Tracked` element bounds equal `debug_bounds` for the same id.
#[gpui::test]
fn harness_tracked_bounds_equal_debug_bounds(cx: &mut TestAppContext) {
    let (_, cx) = cx.add_window_view(|_, _| BoundsProbe);
    let records: Vec<UiIdRecord> = cx.update(|window, cx| {
        UiIds::clear(cx);
        window.refresh();
        window.draw(cx).clear(cx);
        UiIds::take(cx)
    });
    let tracked = records
        .iter()
        .find(|r| r.id.as_ref() == "smoke.box")
        .expect("smoke.box recorded");
    let debug = cx.debug_bounds("smoke.box").expect("debug_bounds smoke.box");
    assert_eq!(tracked.bounds, debug);
    assert!(tracked.visible);
    // Padding 13 + margin 7: the recorded box is the child's, not the wrapper's parent.
    assert_eq!((f32::from(debug.origin.x), f32::from(debug.origin.y)), (20.0, 13.0));
}
