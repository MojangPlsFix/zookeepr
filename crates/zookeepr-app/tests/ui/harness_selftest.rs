//! Harness self-tests on real renders: every probe, scan, layout, input, contrast and golden helper is run
//! against a small scene with known tokens, at scale 1 and at a fractional scale, so a broken helper fails here
//! before an AC test relies on it.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui::{
    AppContext as _, Context, FocusHandle, Font, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window, div, font, px, rgb,
};
use zookeepr_app::ui::test_ids::ui_id;

use crate::harness::{
    Backend, Spec, case,
    contrast::contrast_ratio,
    golden::pixelmatch,
    probe::{Edge, TextRun, calibrate_text},
    render::{Driver, new_context},
    scenario::Fixture,
    scenes::mono_font,
};

const TEXT: &str = "Projects 3";
const TEXT_ORIGIN: (f32, f32) = (40.0, 140.0);
const TEXT_SIZE: f32 = 13.0;
/// cod-terminal (U+EA85) from Symbols Nerd Font Mono through the terminal font's fallback.
const GLYPH: &str = "\u{ea85}";
const GLYPH_ORIGIN: (f32, f32) = (300.0, 140.0);

fn token(name: &str) -> gpui::Rgba {
    let [r, g, b] = Spec::get().color(name).0;
    rgb(u32::from_be_bytes([0, r, g, b]))
}

#[derive(Default)]
struct Events {
    clicks: Cell<u32>,
    keys: RefCell<Vec<String>>,
    scrolled: Cell<f32>,
}

struct ProbeScene {
    focus: FocusHandle,
    events: Rc<Events>,
}

impl Render for ProbeScene {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // `metrics.hairline_snap`: a hairline is round(scale) device px, so its logical width is round(scale)/scale.
        let scale = window.scale_factor();
        let hairline = scale.round().max(1.0) / scale;
        let events = self.events.clone();
        let key_events = self.events.clone();
        let scroll_events = self.events.clone();
        let clicked = self.events.clicks.get() > 0;
        div()
            .size_full()
            .relative()
            .bg(token("bg"))
            .track_focus(&self.focus)
            .on_key_down(move |event: &KeyDownEvent, _, _| {
                let key = event
                    .keystroke
                    .key_char
                    .clone()
                    .unwrap_or_else(|| event.keystroke.unparse(gpui::OperatingSystem::Linux));
                key_events.keys.borrow_mut().push(key);
            })
            .child(ui_id(
                div()
                    .absolute()
                    .left(px(40.0))
                    .top(px(40.0))
                    .w(px(200.0))
                    .h(px(60.0))
                    .bg(token("fill_selected"))
                    .border_t(px(hairline))
                    .border_color(token("line")),
                "selftest.box",
            ))
            .child(ui_id(
                div()
                    .absolute()
                    .left(px(TEXT_ORIGIN.0))
                    .top(px(TEXT_ORIGIN.1))
                    .font(font(Spec::get().type_.ui.clone()))
                    .text_size(px(TEXT_SIZE))
                    .text_color(token("fg"))
                    .child(TEXT),
                "selftest.text",
            ))
            .child(ui_id(
                div()
                    .absolute()
                    .left(px(GLYPH_ORIGIN.0))
                    .top(px(GLYPH_ORIGIN.1))
                    .font(mono_font())
                    .text_size(px(TEXT_SIZE))
                    .text_color(token("muted"))
                    .child(GLYPH),
                "selftest.glyph",
            ))
            .child(ui_id(
                div()
                    .id("button")
                    .absolute()
                    .left(px(300.0))
                    .top(px(40.0))
                    .w(px(80.0))
                    .h(px(60.0))
                    .bg(if clicked {
                        token("fill_hover")
                    } else {
                        token("line_strong")
                    })
                    .on_scroll(move |event, _, _| {
                        let dy = f32::from(event.delta.pixel_delta(px(16.0)).y);
                        scroll_events.scrolled.set(scroll_events.scrolled.get() + dy);
                    })
                    .on_click(move |_, _, cx| {
                        events.clicks.set(events.clicks.get() + 1);
                        cx.refresh_windows();
                    }),
                "selftest.button",
            ))
    }
}

fn open(scale: f32) -> (Driver, Rc<Events>) {
    let backend = Backend::selected();
    let (mut cx, missing) = new_context(backend);
    let events = Rc::new(Events::default());
    let view_events = events.clone();
    let notifies = Rc::new(Cell::new(0));
    let window = Driver::open_view(&mut cx, (480.0, 200.0), notifies.clone(), |window, cx| {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.new(|_| ProbeScene {
            focus,
            events: view_events,
        })
    });
    let fixture = Fixture {
        id: "harness-selftest".into(),
        available: "M1".into(),
        base: None,
        scene: "selftest".into(),
        size: Some([480.0, 200.0]),
        scales: vec![scale],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    let driver = Driver::from_parts(cx, window, backend, &fixture, scale, (480.0, 200.0), missing, notifies);
    (driver, events)
}

#[test]
fn harness_probes_on_a_known_scene_at_1x() {
    case(
        "harness_probes_on_a_known_scene_at_1x",
        None,
        "harness-selftest",
        "probe, scan, layout",
        || probes_at(1.0),
    );
}

/// A fractional scale: hairline snapping, device rects and calibration phase.
#[test]
fn harness_probes_on_a_known_scene_at_1_5x() {
    case(
        "harness_probes_on_a_known_scene_at_1_5x",
        None,
        "harness-selftest",
        "probe, scan, layout",
        || probes_at(1.5),
    );
}

fn probes_at(scale: f32) {
    let spec = Spec::get();
    let (mut driver, _) = open(scale);
    let shot = driver.capture();
    // Pixel helpers only: `no-gpu` records skipped(backend) here.
    shot.pixels();
    shot.assert_width("selftest.box", 200.0);
    shot.assert_height("selftest.box", 60.0);
    assert_eq!(shot.ids_matching("selftest.").len(), 4);
    shot.assert_same_bottom("selftest.box", "selftest.button");
    shot.assert_absent("selftest.missing");
    shot.probe_rect("selftest.box", spec.color("fill_selected"));
    shot.probe_rect("selftest.button", spec.color("line_strong"));
    shot.probe_hairline("selftest.box", Edge::Top, spec.color("line"));
    for edge in [Edge::Bottom, Edge::Left, Edge::Right] {
        shot.probe_no_hairline("selftest.box", edge, spec.color("line"));
    }
    shot.no_accent_bar("selftest.box", spec.color("fill_selected"));
    shot.only_tokens(None, &[], &[]);
    shot.no_hue(None, &[]);
    shot.no_gradient(None, &["selftest.text", "selftest.glyph"]);
    shot.no_shadow("selftest.box", &shot, 0.0, &[]);

    // Text colour: the calibration raster tells `fg` from `fg_strong` on the real render.
    let (bg, fg) = (spec.color("bg"), spec.color("fg"));
    let region = shot.bounds_of("selftest.text");
    let run = TextRun {
        text: TEXT.into(),
        font: font(spec.type_.ui.clone()),
        size: TEXT_SIZE,
        origin: TEXT_ORIGIN,
    };
    let reference_400 = calibrate_text(&shot, &run, fg, bg);
    shot.probe_text(region, &reference_400, bg, fg);
    let strong = calibrate_text(&shot, &run, spec.color("fg_strong"), bg);
    let wrong = std::panic::catch_unwind(|| shot.probe_text(region, &strong, bg, spec.color("fg_strong")));
    assert!(wrong.is_err(), "@{scale}: probe_text accepted fg_strong for an fg run");

    let semibold = TextRun {
        font: Font {
            weight: FontWeight::SEMIBOLD,
            ..run.font.clone()
        },
        ..run
    };
    let reference_600 = calibrate_text(&shot, &semibold, fg, bg);
    shot.probe_weight(region, bg, &reference_400, &reference_600);

    let glyph = shot.bounds_of("selftest.glyph");
    let glyph_run = TextRun {
        text: GLYPH.into(),
        font: mono_font(),
        size: TEXT_SIZE,
        origin: GLYPH_ORIGIN,
    };
    let muted = spec.color("muted");
    shot.probe_glyph(glyph, &calibrate_text(&shot, &glyph_run, muted, bg), bg, muted);
    assert!(shot.missing_glyphs.is_empty(), "@{scale}: {:?}", shot.missing_glyphs);
    let measured = shot.measured_contrast(region);
    let expected = contrast_ratio(spec.color("fg"), spec.color("bg"));
    assert!(
        measured >= spec.a11y.text_contrast_min,
        "@{scale}: measured {measured:.2}"
    );
    assert!(
        measured <= expected + 0.05,
        "@{scale}: measured {measured:.2} above the token pair {expected:.2}"
    );

    let same = pixelmatch(shot.pixels(), shot.pixels(), spec.limits.golden_yiq_threshold);
    assert_eq!(same.different, 0);
}

#[test]
fn harness_input_reaches_the_window() {
    case(
        "harness_input_reaches_the_window",
        None,
        "harness-selftest",
        "interact",
        || {
            let spec = Spec::get();
            let (mut driver, events) = open(1.0);
            driver.hover("selftest.button");
            driver.click("selftest.button");
            assert_eq!(
                events.clicks.get(),
                1,
                "click at the element centre must reach on_click"
            );
            driver.keys("ctrl-shift-p");
            driver.type_text("aB");
            assert_eq!(*events.keys.borrow(), ["ctrl-shift-p", "a", "B"]);
            driver.wheel("selftest.button", 24.0);
            assert_eq!(
                events.scrolled.get(),
                24.0,
                "wheel at the element centre must reach on_scroll_wheel"
            );
            let shot = driver.capture();
            if shot.backend.has_pixels() {
                shot.probe_rect("selftest.button", spec.color("fill_hover"));
            }
            let center = shot.center_of("selftest.button");
            assert_eq!(center, (340.0, 70.0));
        },
    );
}

#[test]
fn harness_no_gpu_context_opens_without_renderer() {
    case(
        "harness_no_gpu_context_opens_without_renderer",
        None,
        "harness-selftest",
        "layout",
        || {
            let (mut cx, _) = new_context(Backend::NoGpu);
            let window = Driver::open_view(&mut cx, (100.0, 50.0), Rc::new(Cell::new(0)), |window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                cx.new(|_| ProbeScene {
                    focus,
                    events: Rc::default(),
                })
            });
            let image = cx.update_window(window, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.render_to_image()
            });
            assert!(matches!(image, Ok(Err(_))), "no-gpu must not produce pixels");
        },
    );
}

/// A view that requests an animation frame on every render, or arms a timer once.
struct Busy;

impl Render for Busy {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        window.request_animation_frame();
        div().size_full().bg(token("bg"))
    }
}

struct Ticking;

impl Render for Ticking {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(token("bg"))
    }
}

fn driver_for<V: Render + 'static>(build: impl FnOnce(&mut gpui::App) -> gpui::Entity<V>) -> Driver {
    let backend = Backend::selected();
    let (mut cx, missing) = new_context(backend);
    let notifies = Rc::new(Cell::new(0));
    let window = Driver::open_view(&mut cx, (64.0, 64.0), notifies.clone(), |_, cx| build(cx));
    let fixture = Fixture {
        id: "harness-busy".into(),
        available: "M1".into(),
        base: None,
        scene: "selftest".into(),
        size: Some([64.0, 64.0]),
        scales: vec![1.0],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    Driver::from_parts(cx, window, backend, &fixture, 1.0, (64.0, 64.0), missing, notifies)
}

#[test]
fn harness_idle_check_catches_frames_and_timers() {
    case(
        "harness_idle_check_catches_frames_and_timers",
        None,
        "harness-selftest",
        "perf",
        || {
            let mut animating = driver_for(|cx| cx.new(|_| Busy));
            animating.by_frame = true;
            animating.capture();
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| animating.assert_idle_quiescent(1)));
            assert!(
                caught.is_err(),
                "a view requesting animation frames must fail idle quiescence"
            );

            let mut ticking = driver_for(|cx| {
                cx.new(|cx| {
                    cx.spawn(async move |_, cx| {
                        cx.background_executor().timer(std::time::Duration::from_secs(30)).await
                    })
                    .detach();
                    Ticking
                })
            });
            ticking.capture();
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ticking.assert_idle_quiescent(1)));
            assert!(caught.is_err(), "an armed timer must fail idle quiescence");
        },
    );
}
