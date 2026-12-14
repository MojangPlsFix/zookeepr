//! M0.S3 headless experiments (TEST-PLAN §12, E2E §2.6):
//! 1. `HeadlessAppContext` + `current_headless_renderer()` renders the spike scene and reads it
//!    back (`render_to_image`) on whatever adapter the environment selects (lavapipe, llvmpipe GL).
//! 2. AppDriver question: a headless window pumped only by wake-ups from a real OS thread.
//! 3. S7: AccessKit tree JSON on the TestPlatform after `simulate_accessibility_activation()`.
//!
//! Run: `cargo test --release -- --test-threads=1 --nocapture` (see measure.sh for env per backend).

use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use futures::StreamExt as _;
use gpui::{
    AppContext as _, Context, FocusHandle, HeadlessAppContext, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _,
    TestAppContext, Window, div, px, rgb, size,
};
use s3_gpui::{
    SpikeView, WINDOW_H, WINDOW_W,
    fixture::{self, FixtureView, Part},
    init_logging, install_font_set, install_fonts, report, selected_adapter,
};

fn out_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("out");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Label for output files: `S3_SHOT_LABEL`, else derived from the selected adapter.
fn label() -> String {
    std::env::var("S3_SHOT_LABEL").unwrap_or_else(|_| {
        let adapter = selected_adapter().unwrap_or_default().to_lowercase();
        let device = if adapter.contains("llvmpipe") {
            "llvmpipe"
        } else if adapter.contains("dozen") || adapter.contains("direct3d12") {
            "dozen"
        } else {
            "gpu"
        };
        let backend = if adapter.contains("(gl)") { "gl" } else { "vulkan" };
        format!("{device}-{backend}")
    })
}

/// Linux UI-test context per TEST-PLAN §1.2: no system fonts, only the embedded ones, wgpu
/// headless renderer, missing-glyph sink installed.
fn headless_cx() -> (HeadlessAppContext, Rc<RefCell<Vec<String>>>) {
    init_logging();
    let text_system = Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new_without_system_fonts("Geist"));
    let mut cx = HeadlessAppContext::with_platform(
        text_system,
        Arc::new(()),
        gpui_platform::current_headless_renderer,
    );
    let missing = cx.update(install_fonts);
    (cx, missing)
}

#[test]
fn headless_readback_spike_scene() {
    let started = Instant::now();
    let (mut cx, missing) = headless_cx();
    let window = cx
        .open_window(size(px(WINDOW_W), px(WINDOW_H)), |_, cx| {
            cx.new(|_| SpikeView::new("zookeepr · M0.S3 headless", "HeadlessAppContext + render_to_image", false))
        })
        .unwrap();
    // TestWindow starts at scale 2.0 (TEST-PLAN §1.2 rule 2).
    cx.simulate_window_scale_factor_change(window.into(), 1.0);
    cx.run_until_parked();
    let render_start = Instant::now();
    let image = cx
        .update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            window.render_to_image()
        })
        .unwrap()
        .expect("render_to_image");
    let render_ms = render_start.elapsed().as_secs_f64() * 1e3;
    // Missing-glyph reports are delivered on the foreground executor.
    cx.run_until_parked();

    let path = out_dir().join(format!("headless-{}.png", label()));
    image.save(&path).unwrap();

    assert_eq!(image.dimensions(), (WINDOW_W as u32, WINDOW_H as u32));
    // #000 background at the bottom-right corner (outside the grid) and the top-left corner.
    assert_eq!(image.get_pixel(WINDOW_W as u32 - 2, WINDOW_H as u32 - 2).0, [0, 0, 0, 255]);
    assert_eq!(image.get_pixel(1, 1).0, [0, 0, 0, 255]);
    // Grid text: rows start below the header + fixture row; count lit pixels in the grid band.
    let lit = (100..1000u32)
        .flat_map(|y| (12..1600u32).map(move |x| (x, y)))
        .filter(|&(x, y)| image.get_pixel(x, y).0[..3].iter().any(|&c| c > 64))
        .count();
    let missing = missing.borrow().clone();
    report(
        "headless-readback",
        &[
            ("adapter", format!("{:?}", selected_adapter().unwrap_or_default())),
            ("size", format!("{}x{}", image.width(), image.height())),
            ("render_ms", format!("{render_ms:.1}")),
            ("total_ms", format!("{:.1}", started.elapsed().as_secs_f64() * 1e3)),
            ("lit_pixels", lit.to_string()),
            ("missing_glyphs", missing.len().to_string()),
            ("png", path.display().to_string()),
        ],
    );
    assert!(lit > 100_000, "grid text should light many pixels, got {lit}");
    // Known gap: neither JetBrains Mono 2.304 nor Symbols Nerd Font Mono 3.5.1 has Braille
    // (U+2800-U+28FF); every other fixture glyph (NF icons, powerline, box, block) must resolve.
    let unexpected: Vec<&String> = missing
        .iter()
        .filter(|g| !g.chars().all(|c| ('\u{2800}'..='\u{28ff}').contains(&c)))
        .collect();
    assert!(unexpected.is_empty(), "missing non-Braille glyphs: {unexpected:?}");
    // Capture is repeatable without a redraw.
    let again = cx
        .update_window(window.into(), |_, window, _| window.render_to_image())
        .unwrap()
        .unwrap();
    assert_eq!(image, again);
}

/// Ink (sum of the brightest channel) in a device-pixel rectangle, clamped to the image.
fn ink(image: &image::RgbaImage, x0: u32, y0: u32, w: u32, h: u32) -> u64 {
    let (x1, y1) = ((x0 + w).min(image.width()), (y0 + h).min(image.height()));
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .map(|(x, y)| *image.get_pixel(x, y).0[..3].iter().max().unwrap() as u64)
        .filter(|&v| v > 40)
        .sum()
}

fn lit(image: &image::RgbaImage, x: u32, y: u32) -> bool {
    image.get_pixel(x, y).0[..3].iter().any(|&c| c > 128)
}

/// The real M0.B9 fixture (`crates/zookeepr-testkit/fixtures/fonts/`) with `assets/fonts/` only and
/// no system fonts, at every manifest scale, in a 1280x800 device-pixel window. Checks the
/// manifest's cell positions/kinds/widths, `no_notdef` + `no_system_fonts` (no missing-glyph
/// report), `sprites_edge_to_edge`, `icon_ink_inside_cells` and `cells_independent_of_scale`.
#[test]
fn b9_font_fixture_all_scales() {
    let manifest = fixture::load_manifest();
    let grid = fixture::load_grid(&manifest);
    let errors = fixture::check_manifest(&manifest, &grid);
    assert!(errors.is_empty(), "manifest vs VT grid: {errors:#?}");
    init_logging();
    let text_system = Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new_without_system_fonts("Geist"));
    let mut cx = HeadlessAppContext::with_platform(
        text_system,
        Arc::new(()),
        gpui_platform::current_headless_renderer,
    );
    let missing = cx.update(|cx| install_font_set(fixture::asset_fonts(&manifest), cx));
    let [w, h] = manifest.grid.window_px;
    let cell = |id: &str| manifest.glyph.iter().find(|g| g.id == id).map(|g| (g.row - 1, g.col - 1)).unwrap();
    for spec in &manifest.scale {
        let s = spec.scale;
        let mut render = |part: Part, icons_only: bool| {
            let mut view = FixtureView::new(&manifest, grid.clone(), part);
            view.icons_only = icons_only;
            let (metrics, bands) = (view.metrics.clone(), view.bands.clone());
            let window = cx.open_window(size(px(w / s), px(h / s)), |_, cx| cx.new(|_| view)).unwrap();
            cx.simulate_window_scale_factor_change(window.into(), s);
            cx.run_until_parked();
            let image = cx
                .update_window(window.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                    window.render_to_image()
                })
                .unwrap()
                .expect("render_to_image");
            cx.run_until_parked();
            let (metrics, bands) = (*metrics.borrow(), bands.borrow().clone());
            (image, metrics, bands)
        };
        let (image, m, _) = render(Part::Grid, false);
        let (icons, _, _) = render(Part::Grid, true);
        let (chrome, _, bands) = render(Part::Chrome, false);
        let (cw, lh) = (m.cell_w_dev as u32, m.line_h_dev as u32);
        let origin = |(row, col): (usize, usize)| (col as u32 * cw, row as u32 * lh);
        let t = s.round().max(1.0) as u32;
        let stroke_off = |len: u32| ((len as f32 - t as f32) / 2.0).round() as u32;

        // sprites_edge_to_edge: full block fills its cell; ─ touches both side edges; │ both ends.
        let (bx, by) = origin(cell("block-full-block-tight"));
        let full_block = (by..by + lh).all(|y| (bx..bx + cw).all(|x| lit(&image, x, y)));
        let (hx, hy) = origin(cell("box-light-horizontal-tight"));
        let horizontal = lit(&image, hx, hy + stroke_off(lh)) && lit(&image, hx + cw - 1, hy + stroke_off(lh));
        let (vx, vy) = origin(cell("box-light-vertical-tight"));
        let vertical = lit(&image, vx + stroke_off(cw), vy) && lit(&image, vx + stroke_off(cw), vy + lh - 1);
        let edge_to_edge = full_block && horizontal && vertical;

        // icon_ink_inside_cells: with only icons painted, each icon has ink in its box and none in
        // the cells right before and after it.
        let mut ink_errors = Vec::new();
        for glyph in manifest.glyph.iter().filter(|g| g.render == "icon-fit") {
            let (x, y) = origin((glyph.row - 1, glyph.col - 1));
            let inside = ink(&icons, x, y, cw * glyph.cells as u32, lh);
            let after = ink(&icons, x + cw * glyph.cells as u32, y, cw, lh);
            let before = ink(&icons, x - cw, y, cw, lh);
            if inside == 0 || after > 0 || before > 0 {
                ink_errors.push(format!("{} inside={inside} before={before} after={after}", glyph.id));
            }
        }

        // Variable-font weights: ink of the Geist lines per size, 400/500/600.
        let band_ink = |band: &fixture::ChromeBand| {
            let (y0, y1) = ((band.y0 * s) as u32, (band.y1 * s).ceil() as u32);
            ink(&chrome, 0, y0, chrome.width(), y1 - y0)
        };
        let geist: Vec<String> =
            bands.iter().filter(|b| b.id == "chrome-geist").map(|b| format!("{}:{}", b.label, band_ink(b))).collect();
        let chrome_inked = bands.iter().all(|b| band_ink(b) > 0);

        let label = label();
        let shot = out_dir().join(format!("b9-fixture-{}-{}.png", label, spec.percent));
        image.save(&shot).unwrap();
        chrome.save(out_dir().join(format!("b9-chrome-{}-{}.png", label, spec.percent))).unwrap();
        report(
            "b9-fixture",
            &[
                ("scale", s.to_string()),
                ("image", format!("{}x{}", image.width(), image.height())),
                ("advance_px", format!("{:.3}", m.advance)),
                ("cell_dev", format!("{cw}x{lh}")),
                ("manifest_cell", format!("{}x{}", spec.mono_cell_w_px, spec.line_h_px)),
                ("manifest_errors", errors.len().to_string()),
                ("missing_glyphs", missing.borrow().len().to_string()),
                ("edge_to_edge", edge_to_edge.to_string()),
                ("icon_ink_inside", ink_errors.is_empty().to_string()),
                ("arrow_run_ligated", m.arrow_run_ligated.to_string()),
                ("chrome_inked", chrome_inked.to_string()),
                ("geist_ink", geist.join(",")),
                ("png", shot.display().to_string()),
            ],
        );
        assert!(edge_to_edge, "sprites not edge to edge at {s}: block={full_block} ─={horizontal} │={vertical}");
        assert!(ink_errors.is_empty(), "icon ink outside its cells at {s}: {ink_errors:#?}");
        assert!(chrome_inked, "a chrome surface line has no ink at {s}");
    }
    let missing = missing.borrow().clone();
    assert!(missing.is_empty(), "missing glyphs with assets/fonts only: {missing:?}");
}

/// A view whose whole surface is one colour, changed by messages from the "connection" thread.
struct Pumped {
    color: u32,
    received: Vec<Duration>,
}

impl Render for Pumped {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(rgb(self.color))
    }
}

/// Drives a headless window the way an E2E `AppDriver` build would: a real OS thread (standing in
/// for a `core connect` reader) sends on a futures channel; a foreground task applies messages;
/// the driver loop runs `run_until_parked`, draws, and otherwise blocks in `thread::park` until the
/// scheduler's cross-thread wake unparks it. There is no polling and no fake-clock advance.
fn pump_from_external_thread(allow_parking: bool) {
    let (mut cx, _) = headless_cx();
    if allow_parking {
        cx.allow_parking();
    }
    let window = cx
        .open_window(size(px(64.), px(64.)), |_, cx| {
            cx.new(|_| Pumped {
                color: 0x000000,
                received: Vec::new(),
            })
        })
        .unwrap();
    cx.simulate_window_scale_factor_change(window.into(), 1.0);
    let view = cx.read_window(&window, |view, _| view).unwrap();

    let (tx, mut rx) = futures::channel::mpsc::unbounded::<(u32, Instant)>();
    {
        let view = view.clone();
        cx.update(|cx| {
            cx.spawn(async move |cx| {
                while let Some((color, sent)) = rx.next().await {
                    cx.update(|cx| {
                        view.update(cx, |view, cx| {
                            view.color = color;
                            view.received.push(sent.elapsed());
                            cx.notify();
                        })
                    });
                }
            })
            .detach()
        });
    }

    const COLORS: [u32; 6] = [0xff0000, 0x00ff00, 0x0000ff, 0xffffff, 0x123456, 0xf08020];
    let producer = std::thread::Builder::new()
        .name("fake-connection".into())
        .spawn(move || {
            for color in COLORS {
                // Real IO-like gaps, longer than any scheduler tick.
                std::thread::sleep(Duration::from_millis(60));
                tx.unbounded_send((color, Instant::now())).unwrap();
            }
        })
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    let (mut applied, mut parks, mut timeouts) = (0usize, 0u32, 0u32);
    while applied < COLORS.len() {
        cx.run_until_parked();
        let received = cx.read_entity(&view, |view, _| view.received.len());
        if received > applied {
            applied = received;
            let color = cx.read_entity(&view, |view, _| view.color);
            let image = cx
                .update_window(window.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                    window.render_to_image()
                })
                .unwrap()
                .unwrap();
            let [r, g, b] = [(color >> 16) as u8, (color >> 8) as u8, color as u8];
            assert_eq!(image.get_pixel(32, 32).0, [r, g, b, 255], "frame for message {applied}");
            continue;
        }
        assert!(Instant::now() < deadline, "driver starved: {applied}/{} applied", COLORS.len());
        // Blocks until the TestScheduler unparks this thread (it does on every cross-thread
        // schedule) or 2 s pass; a timeout here means a wake-up was lost.
        let park_start = Instant::now();
        std::thread::park_timeout(Duration::from_secs(2));
        parks += 1;
        if park_start.elapsed() >= Duration::from_secs(2) {
            timeouts += 1;
        }
    }
    producer.join().unwrap();
    let latencies: Vec<f64> = cx.read_entity(&view, |view, _| {
        view.received.iter().map(|d| d.as_secs_f64() * 1e3).collect()
    });
    let max = latencies.iter().copied().fold(0.0, f64::max);
    report(
        "appdriver-pump",
        &[
            ("allow_parking", allow_parking.to_string()),
            ("messages", COLORS.len().to_string()),
            ("parks", parks.to_string()),
            ("park_timeouts", timeouts.to_string()),
            ("max_wake_to_apply_ms", format!("{max:.2}")),
            ("adapter", format!("{:?}", selected_adapter().unwrap_or_default())),
        ],
    );
    assert_eq!(timeouts, 0, "every message must wake the parked driver");
    if allow_parking {
        assert!(max < 50.0, "wake-to-apply latency {max:.2} ms");
    }
}

#[test]
fn appdriver_external_thread_pumps_headless_window() {
    pump_from_external_thread(true);
}

/// Without `allow_parking`, cross-thread wakes still schedule and unpark, but every foreign wake
/// captures a symbolized backtrace for the TestScheduler's "not deterministic" error (hundreds of
/// ms with debuginfo), which `#[gpui::test]`'s `end_test` would turn into a panic.
/// `HeadlessAppContext` never calls `end_test`, so the pump still works, only slowly.
#[test]
fn appdriver_pump_without_allow_parking() {
    pump_from_external_thread(false);
}

/// S7: names, roles, keyboard focus in the AccessKit tree for div-based controls.
struct A11yProbe {
    root: FocusHandle,
    new_session: FocusHandle,
    settings: FocusHandle,
}

impl Render for A11yProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("root")
            .role(Role::Application)
            .aria_label("zookeepr")
            .track_focus(&self.root)
            .size_full()
            .child(
                div()
                    .id("rail-new-session")
                    .role(Role::Button)
                    .aria_label("New session")
                    .aria_keyshortcuts("Control+Shift+N")
                    .track_focus(&self.new_session)
                    .tab_index(0)
                    .child("New"),
            )
            .child(
                div()
                    .id("rail-settings")
                    .role(Role::Button)
                    .aria_label("Settings")
                    .track_focus(&self.settings)
                    .tab_index(1)
                    .child("Settings"),
            )
            .child(div().id("status").role(Role::Label).aria_label("2 agents need attention"))
    }
}

#[gpui::test]
fn a11y_tree_exposes_names_roles_and_focus(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| A11yProbe {
        root: cx.focus_handle(),
        // Tab order lives on the focus handle (TabStopMap reads `FocusHandle::tab_stop`).
        new_session: cx.focus_handle().tab_index(0).tab_stop(true),
        settings: cx.focus_handle().tab_index(1).tab_stop(true),
    });
    cx.simulate_accessibility_activation();
    let settings = cx.read(|cx| view.read(cx).settings.clone());
    cx.update(|window, cx| window.focus(&settings, cx));
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let (active, json) = cx.update(|window, _| (window.is_a11y_active(), window.debug_a11y_tree_json()));
    let json = json.expect("a11y tree after activation");
    std::fs::write(out_dir().join("a11y-tree.json"), &json).unwrap();
    report("a11y", &[("active", active.to_string()), ("json_bytes", json.len().to_string())]);
    assert!(active);
    for needle in ["New session", "Settings", "Control+Shift+N", "2 agents need attention", "button"] {
        assert!(json.to_lowercase().contains(&needle.to_lowercase()), "{needle} missing in {json}");
    }
    // Focus moves with Tab order too.
    cx.update(|window, cx| window.focus_prev(cx));
    cx.run_until_parked();
    let focused_new = cx.update(|window, cx| {
        let new_session = view.read(cx).new_session.clone();
        new_session.is_focused(window)
    });
    assert!(focused_new, "focus_prev from Settings should reach New session");
}
