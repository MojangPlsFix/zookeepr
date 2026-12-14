//! TABS area, M1.U13 and M1.U5 (TEST-PLAN §11): the tab strip rendered standalone in a headless window with the
//! c3-main tabs (FIXTURES §2): layout against `ui-spec [metrics.strip]`, probes, hover, drag reorder, overflow
//! scrolling, rename and move through a fake daemon, and the caption regions. The unit ACs (AC-TABS-09/10 and the
//! sizing, scroll and reorder rules) live in `src/vm/tabs.rs`.
//!
//! The host draws a 1 px `line` column left of the strip, standing in for the panel's right hairline that the
//! active first tab's left hairline lies on in the root layout.

use std::{cell::Cell, cell::RefCell, rc::Rc};

use gpui::{
    AppContext as _, Context, Entity, IntoElement, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, PlatformInput, Point, Render, Styled as _, Window, div, px, rgb,
};
use image::RgbaImage;
use zookeepr_app::{
    ui::{
        fonts::ui_font,
        tabs::{Tabs, TabsEvent},
    },
    vm::tabs::{
        ADD_BUTTON, ADD_GLYPH, CAPTION_BUTTON_HEIGHT, CAPTION_BUTTON_WIDTH, COLLAPSED_TOGGLE_WIDTH, Chrome,
        HARNESS_ICON, HEIGHT, Harness, Hit, ICON_SMALL, LayoutInput, MAXIMIZE_GLYPH, MINIMIZE_GLYPH, Move,
        RENAME_TAB_PATH, Scroll, StripInput, TAB_GAP, TAB_MAX_WIDTH, TAB_MIN_WIDTH, TAB_PADDING_X, TabInput,
        TabRequests, TabStatus, WINDOW_CLOSE_GLYPH, tab_width,
    },
};

use crate::harness::{
    Backend, case,
    ids::Rect,
    probe::{TextRun, calibrate_text},
    render::{Driver, Shot, new_context},
    scenario::Fixture,
    spec::{Rgb, Spec},
};

/// The c3 work column: 1280 − rail 44 − hairline − panel 264 − hairline.
const STRIP_WIDTH: f32 = 970.0;
const WINDOW: (f32, f32) = (STRIP_WIDTH + 1.0, 120.0);
const STRIP_X: f32 = 1.0;

fn token(name: &str) -> Rgb {
    Spec::get().color(name)
}

fn hex(name: &str) -> gpui::Rgba {
    let [r, g, b] = token(name).0;
    rgb(u32::from_be_bytes([0, r, g, b]))
}

/// What the fake daemon received: `terminal.update` with an order or a title.
#[derive(Clone, Debug, PartialEq)]
enum Update {
    Order(String, usize),
    Title(String, String),
}

#[derive(Clone, Default)]
struct FakeDaemon(Rc<RefCell<Vec<Update>>>);

impl TabRequests for FakeDaemon {
    fn update_order(&mut self, id: &str, order: usize) {
        self.0.borrow_mut().push(Update::Order(id.into(), order));
    }

    fn update_title(&mut self, id: &str, title: &str) {
        self.0.borrow_mut().push(Update::Title(id.into(), title.into()));
    }
}

struct Host {
    tabs: Entity<Tabs>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_row()
            .bg(hex("bg"))
            .child(div().flex_none().w(px(1.0)).h_full().bg(hex("line")))
            .child(div().flex_1().h_full().flex().flex_col().child(self.tabs.clone()))
    }
}

fn tab(id: &str, harness: Harness, name: &str) -> TabInput {
    TabInput {
        id: id.into(),
        harness,
        name: name.into(),
        osc_title: None,
        user_title: None,
        status: None,
    }
}

/// c3-main's ui-mockups tabs: Update UI plan (claude, blocked, active), zsh, nvim; Linux CSD draws the caption
/// buttons the mockup shows.
fn c3_main() -> StripInput {
    let mut update = tab("t_update_ui_plan", Harness::Claude, "Claude Code");
    update.osc_title = Some("Update UI plan".into());
    update.status = Some(TabStatus::Blocked);
    StripInput {
        tabs: vec![
            update,
            tab("t_zsh", Harness::Shell, "zsh"),
            tab("t_nvim", Harness::Shell, "nvim"),
        ],
        active: Some("t_update_ui_plan".into()),
        ..StripInput::new(Chrome::LinuxClient)
    }
}

/// `s-tab-overflow`: c3-main plus 15 shell tabs, the last active.
fn tab_overflow() -> StripInput {
    let mut input = c3_main();
    let titles = [
        "zsh 2",
        "cargo watch",
        "git log",
        "htop",
        "just dev",
        "tail core.log",
        "bacon",
        "lazygit",
        "python3",
        "make docs",
        "ssh build",
        "psql",
        "less PLAN.md",
        "watch df",
        "fish",
    ];
    for (i, title) in titles.into_iter().enumerate() {
        let mut t = tab(&format!("t_extra_{i}"), Harness::Shell, "zsh");
        t.osc_title = Some(title.into());
        input.tabs.push(t);
    }
    input.active = Some("t_extra_14".into());
    input
}

const LONG_TITLE: &str = "⠋ Update the UI section of docs/PLAN.md to match the round 3 design notes";

struct Opened {
    driver: Driver,
    tabs: Entity<Tabs>,
    events: Rc<RefCell<Vec<TabsEvent>>>,
    sent: Rc<RefCell<Vec<Update>>>,
}

fn open_scaled(id: &str, input: StripInput, scale: f32) -> Opened {
    let backend = Backend::selected();
    let (mut cx, missing) = new_context(backend);
    let notifies = Rc::new(Cell::new(0));
    let daemon = FakeDaemon::default();
    let sent = daemon.0.clone();
    let mut tabs = None;
    let window = Driver::open_view(&mut cx, WINDOW, notifies.clone(), |_, cx| {
        let entity = cx.new(|_| Tabs::new(input, Box::new(daemon)));
        tabs = Some(entity.clone());
        cx.new(|_| Host { tabs: entity })
    });
    let tabs = tabs.unwrap_or_else(|| panic!("tab strip was not built"));
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|cx| {
        cx.subscribe(&tabs, move |_, event: &TabsEvent, _| {
            sink.borrow_mut().push(event.clone())
        })
        .detach();
    });
    let fixture = Fixture {
        id: id.into(),
        available: "M1".into(),
        base: None,
        scene: "tabs".into(),
        size: Some([WINDOW.0, WINDOW.1]),
        scales: vec![scale],
        clock: String::new(),
        step: Vec::new(),
    };
    let driver = Driver::from_parts(cx, window, backend, &fixture, scale, WINDOW, missing, notifies);
    Opened {
        driver,
        tabs,
        events,
        sent,
    }
}

fn open(id: &str, input: StripInput) -> Opened {
    open_scaled(id, input, 1.0)
}

impl Opened {
    fn take_events(&self) -> Vec<TabsEvent> {
        std::mem::take(&mut *self.events.borrow_mut())
    }

    fn take_sent(&self) -> Vec<Update> {
        std::mem::take(&mut *self.sent.borrow_mut())
    }

    fn update<R>(&mut self, f: impl FnOnce(&mut Tabs, &mut Context<Tabs>) -> R) -> R {
        let tabs = self.tabs.clone();
        let result = self.driver.cx.update(|cx| tabs.update(cx, f));
        self.driver.cx.run_until_parked();
        result
    }

    fn dispatch(&mut self, event: PlatformInput) {
        self.driver
            .cx
            .update_window(self.driver.window, |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .unwrap_or_else(|e| panic!("dispatch: {e:#}"));
        self.driver.cx.run_until_parked();
    }

    /// Presses the left button at `from`, moves through `xs` holding it, and releases at the last point.
    fn drag(&mut self, from: (f32, f32), xs: &[f32]) {
        let at = |x: f32, y: f32| Point { x: px(x), y: px(y) };
        self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position: at(from.0, from.1),
            ..Default::default()
        }));
        self.dispatch(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at(from.0, from.1),
            click_count: 1,
            ..Default::default()
        }));
        for &x in xs {
            self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
                position: at(x, from.1),
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            }));
        }
        let end = xs.last().copied().unwrap_or(from.0);
        self.dispatch(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: at(end, from.1),
            click_count: 1,
            ..Default::default()
        }));
    }

    fn middle_click(&mut self, (x, y): (f32, f32)) {
        let position = Point { x: px(x), y: px(y) };
        self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            ..Default::default()
        }));
        for down in [true, false] {
            self.dispatch(if down {
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Middle,
                    position,
                    click_count: 1,
                    ..Default::default()
                })
            } else {
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Middle,
                    position,
                    click_count: 1,
                    ..Default::default()
                })
            });
        }
    }
}

fn near(got: f32, want: f32, shot: &Shot) -> bool {
    (got - want).abs() <= shot.layout_tolerance()
}

fn assert_near(shot: &Shot, what: &str, got: f32, want: f32) {
    assert!(near(got, want, shot), "{what}: {got} != {want}");
}

/// The pixel in `rect` that differs most from `bg`: the solid ink of a glyph.
fn peak(shot: &Shot, rect: Rect, bg: Rgb) -> Rgb {
    let (x0, y0, x1, y1) = shot.device_rect(rect);
    let image: &RgbaImage = shot.pixels();
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .map(|(x, y)| Rgb::from_pixel(image.get_pixel(x, y)))
        .max_by_key(|p| p.max_channel_delta(bg))
        .unwrap_or(bg)
}

fn assert_ink(shot: &Shot, id: &str, ink: Rgb) {
    let bg = token("bg");
    let got = peak(shot, shot.bounds_of(id), bg);
    let tol = Spec::get().limits.text_fit_residual;
    assert!(
        got.max_channel_delta(ink) <= tol,
        "{id}: peak ink {got} != {ink} ±{tol}"
    );
}

/// The ink of the 12 px glyph in `id` equals the same glyph painted alone in `ink` (thin strokes, such as the
/// chrome glyphs', never reach full coverage, so the peak is compared with a calibration raster's).
fn assert_glyph_ink(shot: &Shot, id: &str, glyph: char, ink: Rgb) {
    let bg = token("bg");
    let b = shot.bounds_of(id);
    let run = TextRun {
        text: glyph.to_string(),
        font: ui_font(400),
        size: ICON_SMALL,
        origin: (b.x, b.y),
    };
    let calibration = calibrate_text(shot, &run, ink, bg);
    let want = calibration
        .pixels()
        .map(Rgb::from_pixel)
        .max_by_key(|p| p.max_channel_delta(bg))
        .unwrap_or(bg);
    let got = peak(shot, b, bg);
    let tol = Spec::get().limits.text_fit_residual;
    assert!(
        got.max_channel_delta(want) <= tol,
        "{id}: peak ink {got} != calibrated {want} ±{tol}"
    );
}

/// One logical row `y` across `x0..x1`.
fn row(x0: f32, x1: f32, y: f32) -> Rect {
    Rect {
        x: x0,
        y,
        w: x1 - x0,
        h: 1.0,
    }
}

const C3_TABS: [&str; 3] = ["t_update_ui_plan", "t_zsh", "t_nvim"];

#[test]
fn ac_tabs_01_strip_spans_the_column_with_a_bottom_hairline() {
    case(
        "ac_tabs_01_strip_spans_the_column_with_a_bottom_hairline",
        Some("AC-TABS-01"),
        "c3-main",
        "layout, probe",
        || {
            let shot = open("c3-main", c3_main()).driver.capture();
            let strip = shot.bounds_of("tabs");
            assert_eq!(
                (strip.x, strip.y, strip.w, strip.h),
                (STRIP_X, 0.0, STRIP_WIDTH, HEIGHT)
            );
            // The hairline is the strip's last row, from `+` to the end, and nothing is drawn below it.
            let add = shot.bounds_of("tabs.add");
            shot.probe_region(row(add.x, strip.right(), HEIGHT - 1.0), token("line"));
            shot.probe_region(
                Rect {
                    x: STRIP_X,
                    y: HEIGHT,
                    w: STRIP_WIDTH,
                    h: 20.0,
                },
                token("bg"),
            );
            assert!(
                shot.missing_glyphs.is_empty(),
                "missing glyphs: {:?}",
                shot.missing_glyphs
            );
        },
    );
}

#[test]
fn ac_tabs_02_tabs_are_content_sized_within_88_200() {
    case(
        "ac_tabs_02_tabs_are_content_sized_within_88_200",
        Some("AC-TABS-02"),
        "c3-main",
        "layout",
        || {
            let shot = open("c3-main", c3_main()).driver.capture();
            let mut x = STRIP_X;
            for id in C3_TABS {
                let t = shot.bounds_of(&format!("tabs.tab:{id}"));
                let icon = shot.bounds_of(&format!("tabs.tab.icon:{id}"));
                let title = shot.bounds_of(&format!("tabs.tab.title:{id}"));
                let glyph = shot.id(&format!("tabs.tab.glyph:{id}")).map(|b| b.bounds);
                assert_near(&shot, &format!("{id} x"), t.x, x);
                assert_near(&shot, &format!("{id} height"), t.h, HEIGHT);
                let active = id == "t_update_ui_plan";
                assert_near(
                    &shot,
                    &format!("{id} width"),
                    t.w,
                    tab_width(title.w, glyph.is_some(), active),
                );
                assert!((TAB_MIN_WIDTH..=TAB_MAX_WIDTH).contains(&t.w), "{id} width {}", t.w);
                // icon · title · status glyph, with tab_padding_x and tab_gap.
                assert_near(&shot, &format!("{id} icon x"), icon.x, t.x + TAB_PADDING_X);
                assert_near(&shot, &format!("{id} icon w"), icon.w, HARNESS_ICON);
                assert_near(&shot, &format!("{id} title x"), title.x, icon.right() + TAB_GAP);
                if let Some(glyph) = glyph {
                    assert_near(&shot, &format!("{id} glyph x"), glyph.x, title.right() + TAB_GAP);
                }
                x = t.right();
            }
            // The mockup's widths: the short shell titles sit at the minimum.
            for id in ["t_zsh", "t_nvim"] {
                shot.assert_width(&format!("tabs.tab:{id}"), TAB_MIN_WIDTH);
            }
            // The active tab's close sits in its slot, tab_padding_x and the right hairline from the edge.
            let active = shot.bounds_of("tabs.tab:t_update_ui_plan");
            let close = shot.bounds_of("tabs.tab.close:t_update_ui_plan");
            assert_near(
                &shot,
                "close right",
                close.right(),
                active.right() - 1.0 - TAB_PADDING_X,
            );
            let glyph = shot.bounds_of("tabs.tab.glyph:t_update_ui_plan");
            assert_near(&shot, "glyph → close gap", close.x - glyph.right(), TAB_GAP);
        },
    );
}

#[test]
fn ac_tabs_02_long_title_is_capped_and_truncated() {
    case(
        "ac_tabs_02_long_title_is_capped_and_truncated",
        Some("AC-TABS-02"),
        "s-tab-long-title",
        "layout",
        || {
            let mut input = c3_main();
            input.tabs[0].osc_title = Some(LONG_TITLE.into());
            let opened = open("s-tab-long-title", input);
            let title = opened
                .tabs
                .read_with(&opened.driver.cx, |tabs, _| tabs.model().tabs()[0].title.clone());
            assert_eq!(title, "Update the UI section of docs/PLAN.md to");
            let mut driver = opened.driver;
            let shot = driver.capture();
            shot.assert_width("tabs.tab:t_update_ui_plan", TAB_MAX_WIDTH);
            // The title box shrinks (ellipsis) so the glyph and close keep their places.
            let title = shot.bounds_of("tabs.tab.title:t_update_ui_plan");
            let glyph = shot.bounds_of("tabs.tab.glyph:t_update_ui_plan");
            let close = shot.bounds_of("tabs.tab.close:t_update_ui_plan");
            assert!(
                title.right() + TAB_GAP <= glyph.x + shot.layout_tolerance(),
                "{title:?} {glyph:?}"
            );
            assert_near(&shot, "glyph → close gap", close.x - glyph.right(), TAB_GAP);
            let next = shot.bounds_of("tabs.tab:t_zsh");
            assert_near(&shot, "next tab x", next.x, STRIP_X + TAB_MAX_WIDTH);
        },
    );
}

#[test]
fn ac_tabs_03_boxed_hairlines() {
    case(
        "ac_tabs_03_boxed_hairlines",
        Some("AC-TABS-03"),
        "c3-main",
        "probe",
        || {
            for scale in [1.0, 2.0] {
                let mut input = c3_main();
                // zsh active: its left hairline lies on the previous tab's right one.
                input.active = Some("t_zsh".into());
                let shot = open_scaled("c3-main", input, scale).driver.capture();
                for id in C3_TABS {
                    shot.probe_hairline(
                        &format!("tabs.tab:{id}"),
                        crate::harness::probe::Edge::Right,
                        token("line"),
                    );
                }
                let zsh = shot.bounds_of("tabs.tab:t_zsh");
                let update = shot.bounds_of("tabs.tab:t_update_ui_plan");
                let nvim = shot.bounds_of("tabs.tab:t_nvim");
                // The left hairline sits one px left of the tab's footprint, over the previous right hairline
                // (the mockup's `margin-left: -1px`): one line, not two.
                let column = |x: f32| Rect {
                    x,
                    y: 1.0,
                    w: 1.0,
                    h: HEIGHT - 2.0,
                };
                shot.probe_region(column(zsh.x - 1.0), token("line"));
                shot.probe_region(column(zsh.x), token("bg"));
                // No bottom hairline under the active tab; inactive tabs keep it.
                let bottom = HEIGHT - 1.0;
                shot.probe_region(row(zsh.x + 1.0, zsh.right() - 1.0, bottom), token("bg"));
                shot.probe_region(row(update.x + 1.0, update.right() - 1.0, bottom), token("line"));
                shot.probe_region(row(nvim.x + 1.0, nvim.right() - 1.0, bottom), token("line"));
            }
            // c3-main: the first tab is active; its left hairline is the column left of the strip.
            let shot = open("c3-main", c3_main()).driver.capture();
            let active = shot.bounds_of("tabs.tab:t_update_ui_plan");
            shot.probe_region(row(active.x + 1.0, active.right() - 1.0, HEIGHT - 1.0), token("bg"));
            assert_eq!(shot.pixel(0, 16), token("line"));
        },
    );
}

#[test]
fn ac_tabs_04_ink_and_no_fill() {
    case(
        "ac_tabs_04_ink_and_no_fill",
        Some("AC-TABS-04"),
        "c3-main",
        "probe",
        || {
            let shot = open("c3-main", c3_main()).driver.capture();
            for id in C3_TABS {
                let ink = if id == "t_update_ui_plan" {
                    token("fg_strong")
                } else {
                    token("muted")
                };
                assert_ink(&shot, &format!("tabs.tab.title:{id}"), ink);
                assert_ink(&shot, &format!("tabs.tab.icon:{id}"), ink);
                // The interior beside the text and the strip's top row are `bg`.
                let t = shot.bounds_of(&format!("tabs.tab:{id}"));
                shot.probe_region(row(t.x + 1.0, t.right() - 1.0, 0.0), token("bg"));
                shot.probe_region(
                    Rect {
                        x: t.x + 1.0,
                        y: 1.0,
                        w: TAB_PADDING_X - 2.0,
                        h: HEIGHT - 3.0,
                    },
                    token("bg"),
                );
            }
            assert_ink(&shot, "tabs.tab.glyph:t_update_ui_plan", Spec::get().status["blocked"]);
        },
    );
}

#[test]
fn ac_tabs_05_close_on_active_and_hover_without_fill() {
    case(
        "ac_tabs_05_close_on_active_and_hover_without_fill",
        Some("AC-TABS-05"),
        "s-hover-tab",
        "probe",
        || {
            let mut opened = open("s-hover-tab", c3_main());
            let shot = opened.driver.capture();
            assert!(shot.has_id("tabs.tab.close:t_update_ui_plan"));
            shot.assert_absent("tabs.tab.close:t_zsh");
            shot.assert_absent("tabs.tab.close:t_nvim");
            shot.assert_width("tabs.tab.close:t_update_ui_plan", ICON_SMALL);
            assert_ink(&shot, "tabs.tab.close:t_update_ui_plan", token("muted"));
            let before = shot.bounds_of("tabs.tab:t_zsh");
            opened.driver.hover("tabs.tab:t_zsh");
            let shot = opened.driver.capture();
            assert!(shot.has_id("tabs.tab.close:t_zsh"));
            shot.assert_absent("tabs.tab.close:t_nvim");
            assert_ink(&shot, "tabs.tab.close:t_zsh", token("muted"));
            // The close slot is reserved: hover does not resize the tab, and adds no fill.
            assert_eq!(shot.bounds_of("tabs.tab:t_zsh"), before);
            shot.probe_region(
                Rect {
                    x: before.x + 1.0,
                    y: 1.0,
                    w: TAB_PADDING_X - 2.0,
                    h: HEIGHT - 3.0,
                },
                token("bg"),
            );
            // Moving on to nvim moves the close with it.
            opened.driver.hover("tabs.tab:t_nvim");
            let shot = opened.driver.capture();
            shot.assert_absent("tabs.tab.close:t_zsh");
            assert!(shot.has_id("tabs.tab.close:t_nvim"));
        },
    );
}

#[test]
fn ac_tabs_06_add_button_after_last_tab() {
    case(
        "ac_tabs_06_add_button_after_last_tab",
        Some("AC-TABS-06"),
        "c3-main",
        "probe",
        || {
            let shot = open("c3-main", c3_main()).driver.capture();
            let add = shot.bounds_of("tabs.add");
            let last = shot.bounds_of("tabs.tab:t_nvim");
            assert_near(&shot, "add x", add.x, last.right());
            assert_near(&shot, "add y", add.y, 0.0);
            shot.assert_width("tabs.add", ADD_BUTTON);
            shot.assert_height("tabs.add", ADD_BUTTON);
            assert_glyph_ink(&shot, "tabs.add", ADD_GLYPH, token("muted"));
            // No border or fill: the corners inside the square are `bg`.
            for (x, y) in [
                (add.x + 2.0, add.y + 2.0),
                (add.right() - 3.0, add.y + 2.0),
                (add.x + 2.0, add.bottom() - 4.0),
            ] {
                assert_eq!(shot.pixel(x as u32, y as u32), token("bg"), "({x}, {y})");
            }
        },
    );
}

#[test]
fn ac_tabs_07_caption_buttons_and_drag_gap() {
    case(
        "ac_tabs_07_caption_buttons_and_drag_gap",
        Some("AC-TABS-07"),
        "c3-main",
        "layout",
        || {
            let shot = open("c3-main", c3_main()).driver.capture();
            let strip = shot.bounds_of("tabs");
            let mut right = strip.right();
            for (key, glyph) in [
                ("close", WINDOW_CLOSE_GLYPH),
                ("max", MAXIMIZE_GLYPH),
                ("min", MINIMIZE_GLYPH),
            ] {
                let id = format!("tabs.ctl:{key}");
                let b = shot.bounds_of(&id);
                shot.assert_width(&id, CAPTION_BUTTON_WIDTH);
                shot.assert_height(&id, CAPTION_BUTTON_HEIGHT);
                assert_near(&shot, &format!("{id} right"), b.right(), right);
                assert_near(&shot, &format!("{id} y"), b.y, 0.0);
                assert_glyph_ink(&shot, &format!("tabs.ctl.icon:{key}"), glyph, token("muted"));
                shot.assert_width(&format!("tabs.ctl.icon:{key}"), ICON_SMALL);
                right = b.x;
            }
            let drag = shot.bounds_of("tabs.drag");
            assert_near(&shot, "drag x", drag.x, shot.bounds_of("tabs.add").right());
            assert_near(&shot, "drag right", drag.right(), shot.bounds_of("tabs.ctl:min").x);
            // The strip paints no window title.
            assert!(shot.ids_matching("tabs.title").is_empty());
        },
    );
}

#[test]
fn ac_tabs_08_server_decorations_draw_no_caption_buttons() {
    case(
        "ac_tabs_08_server_decorations_draw_no_caption_buttons",
        Some("AC-TABS-08"),
        "s-linux-ssd",
        "layout",
        || {
            let input = StripInput {
                chrome: Chrome::LinuxServer,
                ..c3_main()
            };
            let shot = open("s-linux-ssd", input).driver.capture();
            assert!(shot.ids_matching("tabs.ctl").is_empty(), "caption buttons drawn");
            let drag = shot.bounds_of("tabs.drag");
            assert_near(
                &shot,
                "drag reaches the end",
                drag.right(),
                shot.bounds_of("tabs").right(),
            );
        },
    );
}

#[test]
fn ac_tabs_09_drawn_regions_match_the_hit_test_map() {
    case(
        "ac_tabs_09_drawn_regions_match_the_hit_test_map",
        Some("AC-TABS-09"),
        "c3-main",
        "unit",
        || {
            let input = StripInput {
                chrome: Chrome::Windows,
                ..c3_main()
            };
            let shot = open("c3-main", input).driver.capture();
            let content: f32 = C3_TABS
                .iter()
                .map(|id| shot.bounds_of(&format!("tabs.tab:{id}")).w)
                .sum();
            let layout = LayoutInput {
                chrome: Chrome::Windows,
                label_width: None,
                content,
                active: None,
            }
            .layout(STRIP_WIDTH, &mut Scroll::default());
            for (id, want) in [
                ("tabs.tab:t_zsh", Hit::Client),
                ("tabs.add", Hit::Client),
                ("tabs.drag", Hit::Caption),
                ("tabs.ctl:min", Hit::Min),
                ("tabs.ctl:max", Hit::Max),
                ("tabs.ctl:close", Hit::Close),
            ] {
                let b = shot.bounds_of(id);
                for x in [b.x + 0.5, b.center().0, b.right() - 0.5] {
                    assert_eq!(layout.hit(x - STRIP_X, b.center().1), want, "{id} at x {x}");
                }
            }
        },
    );
}

#[test]
fn ac_tabs_14_drag_reorders_through_terminal_update() {
    case(
        "ac_tabs_14_drag_reorders_through_terminal_update",
        Some("AC-TABS-14"),
        "c3-main",
        "interact",
        || {
            let mut opened = open("c3-main", c3_main());
            let shot = opened.driver.capture();
            let update = shot.bounds_of("tabs.tab:t_update_ui_plan");
            let nvim = shot.bounds_of("tabs.tab:t_nvim");
            let from = (update.x + 20.0, 16.0);
            // Past the far end of nvim, in steps.
            let xs = [from.0 + 10.0, from.0 + 60.0, from.0 + 120.0, nvim.right() + 40.0];
            opened.drag(from, &xs);
            assert_eq!(opened.take_sent(), [Update::Order("t_update_ui_plan".into(), 2)]);
            let order: Vec<String> = opened.tabs.read_with(&opened.driver.cx, |tabs, _| {
                tabs.model().tabs().iter().map(|t| t.id.clone()).collect()
            });
            assert_eq!(order, ["t_zsh", "t_nvim", "t_update_ui_plan"]);
            let shot = opened.driver.capture();
            let (zsh, nvim, update) = (
                shot.bounds_of("tabs.tab:t_zsh"),
                shot.bounds_of("tabs.tab:t_nvim"),
                shot.bounds_of("tabs.tab:t_update_ui_plan"),
            );
            assert_near(&shot, "zsh first", zsh.x, STRIP_X);
            assert_near(&shot, "nvim second", nvim.x, zsh.right());
            assert_near(&shot, "update last", update.x, nvim.right());
            // A drag released where it started sends nothing.
            let zsh = shot.bounds_of("tabs.tab:t_zsh");
            opened.drag((zsh.x + 20.0, 16.0), &[zsh.x + 30.0, zsh.x + 22.0]);
            assert!(opened.take_sent().is_empty());
        },
    );
}

#[test]
fn ac_tabs_15_add_and_tab_new_open_a_shell() {
    case(
        "ac_tabs_15_add_and_tab_new_open_a_shell",
        Some("AC-TABS-15"),
        "c3-main",
        "interact",
        || {
            let mut opened = open(
                "c3-main",
                StripInput {
                    last_used: Some(Harness::Codex),
                    ..c3_main()
                },
            );
            opened.driver.click("tabs.add");
            assert_eq!(opened.take_events(), [TabsEvent::NewTab(Harness::Shell)]);
            opened.update(|tabs, cx| tabs.new_tab(cx));
            assert_eq!(opened.take_events(), [TabsEvent::NewTab(Harness::Shell)]);
        },
    );
}

#[test]
fn tab_click_activates_and_close_closes() {
    case(
        "tab_click_activates_and_close_closes",
        None,
        "c3-main",
        "interact",
        || {
            let mut opened = open("c3-main", c3_main());
            opened.driver.click("tabs.tab.title:t_zsh");
            assert_eq!(opened.take_events(), [TabsEvent::Activate("t_zsh".into())]);
            opened.driver.click("tabs.tab.close:t_update_ui_plan");
            assert_eq!(opened.take_events(), [TabsEvent::Close("t_update_ui_plan".into())]);
            let nvim = opened.driver.bounds_now("tabs.tab:t_nvim").center();
            opened.middle_click(nvim);
            assert_eq!(opened.take_events(), [TabsEvent::Close("t_nvim".into())]);
            // Linux CSD: the caption close asks the host to close the window.
            opened.driver.click("tabs.ctl:close");
            assert_eq!(opened.take_events(), [TabsEvent::CloseWindow]);
        },
    );
}

#[test]
fn ac_tabs_22_overflow_scrolls_active_into_view_without_a_chip() {
    case(
        "ac_tabs_22_overflow_scrolls_active_into_view_without_a_chip",
        Some("AC-TABS-22"),
        "s-tab-overflow",
        "layout, interact",
        || {
            let mut opened = open("s-tab-overflow", tab_overflow());
            let shot = opened.driver.capture();
            let viewport = shot.bounds_of("tabs.viewport");
            let ids: Vec<String> = opened.tabs.read_with(&opened.driver.cx, |tabs, _| {
                tabs.model().tabs().iter().map(|t| t.id.clone()).collect()
            });
            assert_eq!(ids.len(), 18);
            let content: f32 = ids
                .iter()
                .map(|id| shot.id(&format!("tabs.tab:{id}")).map_or(0.0, |b| b.bounds.w))
                .sum();
            assert!(content > shot.bounds_of("tabs").w, "content {content} fits");
            shot.assert_inside("tabs.tab:t_extra_14", "tabs.viewport");
            assert_near(
                &shot,
                "active at the right edge",
                shot.bounds_of("tabs.tab:t_extra_14").right(),
                viewport.right(),
            );
            assert!(!shot.has_id("tabs.tab:t_update_ui_plan"), "first tab scrolled out");
            assert!(shot.ids_matching("tabs.overflow").is_empty());
            // `+` stays right of the viewport; the drag gap stays free.
            assert_near(&shot, "add x", shot.bounds_of("tabs.add").x, viewport.right());
            assert!(shot.bounds_of("tabs.drag").w >= CAPTION_BUTTON_WIDTH - shot.layout_tolerance());
            // The wheel scrolls freely back to the start.
            opened.driver.wheel("tabs.viewport", 10_000.0);
            let shot = opened.driver.capture();
            assert_near(
                &shot,
                "first tab at start",
                shot.bounds_of("tabs.tab:t_update_ui_plan").x,
                STRIP_X,
            );
            assert!(!shot.has_id("tabs.tab:t_extra_14"));
            // Activating the first tab from the host keeps it in view.
            opened.update(|tabs, cx| {
                tabs.set_input(
                    StripInput {
                        active: Some("t_extra_0".into()),
                        ..tab_overflow()
                    },
                    cx,
                )
            });
            let shot = opened.driver.capture();
            shot.assert_inside("tabs.tab:t_extra_0", "tabs.viewport");
        },
    );
}

#[test]
fn ac_tabs_23_rename_sends_one_title() {
    case(
        "ac_tabs_23_rename_sends_one_title",
        Some("AC-TABS-23"),
        "s-rename-tab",
        "interact, unit",
        || {
            let mut opened = open("s-rename-tab", c3_main());
            let prompt = opened.update(|tabs, _| tabs.rename_prompt("t_zsh")).expect("tab");
            assert_eq!((prompt.path, prompt.query.as_str()), (RENAME_TAB_PATH, "zsh"));
            let before = opened.driver.bounds_now("tabs.tab.title:t_zsh");
            assert!(opened.update(|tabs, cx| tabs.rename("t_zsh", "build", cx)));
            assert_eq!(opened.take_sent(), [Update::Title("t_zsh".into(), "build".into())]);
            // `build` is wider than `zsh`: the title box grew with the new text.
            let after = opened.driver.bounds_now("tabs.tab.title:t_zsh");
            assert!(after.w > before.w, "{before:?} → {after:?}");
            assert!(!opened.update(|tabs, cx| tabs.rename("t_zsh", "", cx)));
            assert!(opened.take_sent().is_empty());
        },
    );
}

#[test]
fn ac_tabs_24_move_tab_left_right() {
    case(
        "ac_tabs_24_move_tab_left_right",
        Some("AC-TABS-24"),
        "c3-main",
        "interact",
        || {
            let mut opened = open("c3-main", c3_main());
            assert!(!opened.update(|tabs, cx| tabs.move_active(Move::Left, cx)));
            assert!(opened.take_sent().is_empty());
            assert!(opened.update(|tabs, cx| tabs.move_active(Move::Right, cx)));
            assert_eq!(opened.take_sent(), [Update::Order("t_update_ui_plan".into(), 1)]);
            let shot = opened.driver.capture();
            assert_near(
                &shot,
                "moved after zsh",
                shot.bounds_of("tabs.tab:t_update_ui_plan").x,
                shot.bounds_of("tabs.tab:t_zsh").right(),
            );
            assert!(opened.update(|tabs, cx| tabs.move_active(Move::Right, cx)));
            assert!(!opened.update(|tabs, cx| tabs.move_active(Move::Right, cx)));
            assert_eq!(opened.take_sent(), [Update::Order("t_update_ui_plan".into(), 2)]);
        },
    );
}

#[test]
fn ac_tabs_17_collapsed_label_precedes_tabs() {
    case(
        "ac_tabs_17_collapsed_label_precedes_tabs",
        Some("AC-TABS-17"),
        "c3-collapsed",
        "layout, probe",
        || {
            let input = StripInput {
                worktree_label: Some("ui-mockups".into()),
                ..c3_main()
            };
            let mut opened = open("c3-collapsed", input);
            let shot = opened.driver.capture();
            let label = shot.bounds_of("tabs.worktree");
            let toggle = shot.bounds_of("tabs.show_panel");
            assert_near(&shot, "label x", label.x, STRIP_X);
            shot.assert_width("tabs.show_panel", COLLAPSED_TOGGLE_WIDTH);
            assert_near(&shot, "toggle x", toggle.x, label.x + 4.0);
            assert_near(
                &shot,
                "first tab after label",
                shot.bounds_of("tabs.tab:t_update_ui_plan").x,
                label.right(),
            );
            shot.probe_hairline("tabs.worktree", crate::harness::probe::Edge::Right, token("line"));
            opened.driver.click("tabs.show_panel");
            assert_eq!(opened.take_events(), [TabsEvent::ShowPanel]);
        },
    );
}
