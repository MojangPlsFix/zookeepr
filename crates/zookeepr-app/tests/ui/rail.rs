//! RAIL area, M1.U16 (TEST-PLAN §11): the environment rail rendered standalone in a headless window with the
//! c3-main data (FIXTURES §2): layout, probes, tooltips, clicks and keyboard navigation. The unit ACs
//! (AC-RAIL-03/07/17/22 data rules) live in `src/vm/rail.rs`.

use std::{cell::Cell, cell::RefCell, rc::Rc, time::Duration};

use gpui::{AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, Window, div, rgb};
use image::RgbaImage;
use zookeepr_app::{
    ui::rail::{Rail, RailAction},
    vm::rail::{
        BADGE_BOTTOM, BADGE_RIGHT, BUTTON, Distro, EnvState, GAP, GROUP_SPACING, NativeOs, PADDING_BOTTOM, PADDING_TOP,
        Provider, RailInput, RailModel, Stop, UsageInput, UsageReading, WIDTH,
    },
};

use crate::harness::{
    Backend, case,
    ids::Rect,
    render::{Driver, Shot, new_context},
    scenario::Fixture,
    spec::{Rgb, Spec},
};

const C3: (f32, f32) = (1280.0, 800.0);
const COLLAPSED: (f32, f32) = (900.0, 700.0);

fn token(name: &str) -> Rgb {
    Spec::get().color(name)
}

fn status(name: &str) -> Rgb {
    Spec::get().status[name]
}

struct Host {
    rail: Entity<Rail>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let [r, g, b] = token("bg").0;
        div()
            .size_full()
            .flex()
            .flex_row()
            .bg(rgb(u32::from_be_bytes([0, r, g, b])))
            .child(self.rail.clone())
    }
}

fn usage(provider: Provider, reading: UsageReading, tooltip: &str) -> UsageInput {
    UsageInput {
        provider,
        reading,
        tooltip: tooltip.into(),
        open: false,
    }
}

/// c3-main: native and Ubuntu connected, Arch stopped, Ubuntu selected with one blocked agent, usage 42/82/93.
fn c3_main() -> RailInput {
    RailInput {
        native: Some(EnvState::Connected),
        host: NativeOs::Windows,
        distros: vec![
            Distro {
                name: "Ubuntu".into(),
                state: EnvState::Connected,
            },
            Distro {
                name: "Arch".into(),
                state: EnvState::Stopped,
            },
        ],
        order: vec!["native".into(), "wsl:Ubuntu".into(), "wsl:Arch".into()],
        selected: Some("wsl:Ubuntu".into()),
        blocked: [("wsl:Ubuntu".to_string(), 1)].into(),
        usage: vec![
            usage(
                Provider::Claude,
                UsageReading::Percent(42),
                "Claude: 5-hour 42% · weekly 18%",
            ),
            usage(
                Provider::Codex,
                UsageReading::Percent(82),
                "Codex: 5-hour 82% · weekly 47%",
            ),
            usage(
                Provider::Copilot,
                UsageReading::Percent(93),
                "Copilot: premium requests 93%",
            ),
        ],
        ..RailInput::default()
    }
}

struct Opened {
    driver: Driver,
    rail: Entity<Rail>,
    events: Rc<RefCell<Vec<RailAction>>>,
}

fn open_sized(id: &str, input: &RailInput, logical: (f32, f32), scale: f32) -> Opened {
    let backend = Backend::selected();
    let (mut cx, missing) = new_context(backend);
    let notifies = Rc::new(Cell::new(0));
    let model = RailModel::build(input);
    let mut rail = None;
    let window = Driver::open_view(&mut cx, logical, notifies.clone(), |_, cx| {
        let entity = cx.new(|cx| Rail::new(model, cx));
        rail = Some(entity.clone());
        cx.new(|_| Host { rail: entity })
    });
    let rail = rail.unwrap_or_else(|| panic!("rail view was not built"));
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|cx| {
        cx.subscribe(&rail, move |_, event: &RailAction, _| {
            sink.borrow_mut().push(event.clone())
        })
        .detach();
    });
    let fixture = Fixture {
        id: id.into(),
        available: "M1".into(),
        base: None,
        scene: "rail".into(),
        size: Some([logical.0, logical.1]),
        scales: vec![scale],
        clock: String::new(),
        step: Vec::new(),
    };
    let driver = Driver::from_parts(cx, window, backend, &fixture, scale, logical, missing, notifies);
    Opened { driver, rail, events }
}

fn open(id: &str, input: &RailInput) -> Opened {
    open_sized(id, input, C3, 1.0)
}

impl Opened {
    fn set_input(&mut self, input: &RailInput) {
        let (rail, model) = (self.rail.clone(), RailModel::build(input));
        self.driver
            .cx
            .update(|cx| rail.update(cx, |rail, cx| rail.set_model(model, cx)));
        self.driver.cx.run_until_parked();
    }

    fn focus(&mut self, stop: &Stop) {
        let (rail, window, stop) = (self.rail.clone(), self.driver.window, stop.clone());
        self.driver
            .cx
            .update_window(window, |_, window, cx| {
                rail.update(cx, |rail, cx| {
                    assert!(rail.focus_stop(&stop, window, cx), "no button {stop:?}")
                })
            })
            .unwrap_or_else(|e| panic!("focus: {e:#}"));
        self.driver.cx.run_until_parked();
    }

    fn focused(&mut self) -> Option<Stop> {
        let (rail, window) = (self.rail.clone(), self.driver.window);
        self.driver
            .cx
            .update_window(window, |_, window, cx| rail.read(cx).focused_stop(window))
            .unwrap_or_else(|e| panic!("focused: {e:#}"))
    }

    /// Moves focus to the next (or previous) tab stop, as the global Tab binding does.
    fn tab(&mut self, forward: bool) {
        self.driver
            .cx
            .update_window(self.driver.window, |_, window, cx| {
                if forward {
                    window.focus_next(cx)
                } else {
                    window.focus_prev(cx)
                }
            })
            .unwrap_or_else(|e| panic!("tab: {e:#}"));
        self.driver.cx.run_until_parked();
    }

    fn take_events(&self) -> Vec<RailAction> {
        std::mem::take(&mut *self.events.borrow_mut())
    }
}

fn near(got: f32, want: f32, shot: &Shot) -> bool {
    (got - want).abs() <= shot.layout_tolerance()
}

fn assert_near(shot: &Shot, what: &str, got: f32, want: f32) {
    assert!(near(got, want, shot), "{what}: {got} != {want}");
}

/// The pixel in `rect` that differs most from `bg`: the solid ink of a glyph or digit.
fn peak(shot: &Shot, rect: Rect, bg: Rgb) -> Rgb {
    let (x0, y0, x1, y1) = shot.device_rect(rect);
    let image: &RgbaImage = shot.pixels();
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .map(|(x, y)| Rgb::from_pixel(image.get_pixel(x, y)))
        .max_by_key(|p| p.max_channel_delta(bg))
        .unwrap_or(bg)
}

fn assert_ink(shot: &Shot, id: &str, bg: Rgb, ink: Rgb) {
    let got = peak(shot, shot.bounds_of(id), bg);
    // Thin strokes (11 px digits, 14 px icons) never reach full coverage: the text-fit residual applies.
    let tol = Spec::get().limits.text_fit_residual;
    assert!(
        got.max_channel_delta(ink) <= tol,
        "{id}: peak ink {got} != {ink} ±{tol} on {bg}"
    );
}

/// A point inside a button, away from its icon and badge (top-left, 5 px in).
fn fill_point(shot: &Shot, id: &str) -> (f32, f32) {
    let r = shot.bounds_of(id);
    (r.x + 5.0, r.y + 5.0)
}

#[test]
fn ac_rail_01_rail_column_and_hairline() {
    case(
        "ac_rail_01_rail_column_and_hairline",
        Some("AC-RAIL-01"),
        "c3-main",
        "layout, probe",
        || {
            let shot = open("c3-main", &c3_main()).driver.capture();
            let rail = shot.bounds_of("rail");
            assert_eq!((rail.x, rail.y, rail.w, rail.h), (0.0, 0.0, WIDTH, C3.1));
            // The hairline is the 1 px column right of the rail.
            shot.probe_region(
                Rect {
                    x: WIDTH,
                    y: 0.0,
                    w: 1.0,
                    h: C3.1,
                },
                token("line"),
            );
            // Nothing but the hairline is painted beyond the rail.
            shot.probe_region(
                Rect {
                    x: WIDTH + 1.0,
                    y: 0.0,
                    w: 40.0,
                    h: C3.1,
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
fn ac_rail_01_hairline_is_one_device_pixel_at_every_scale() {
    case(
        "ac_rail_01_hairline_is_one_device_pixel_at_every_scale",
        Some("AC-RAIL-01"),
        "c3-main",
        "probe",
        || {
            for scale in [1.0, 2.0] {
                let shot = open_sized("c3-main", &c3_main(), (640.0, 400.0), scale)
                    .driver
                    .capture();
                let run = scale.round() as u32;
                let line = token("line");
                let x0 = (WIDTH * scale).round() as u32;
                for y in [20u32, 200, 399] {
                    let y = (y as f32 * scale) as u32;
                    for dx in 0..run {
                        assert_eq!(shot.pixel(x0 + dx, y), line, "scale {scale}: hairline pixel {dx}");
                    }
                    assert_eq!(
                        shot.pixel(x0 + run, y),
                        token("bg"),
                        "scale {scale}: no blend right of the line"
                    );
                }
            }
        },
    );
}

#[test]
fn ac_rail_02_buttons_are_32_square_and_centred() {
    case(
        "ac_rail_02_buttons_are_32_square_and_centred",
        Some("AC-RAIL-02"),
        "c3-main",
        "layout",
        || {
            let shot = open("c3-main", &c3_main()).driver.capture();
            let ids = [
                "rail.env:native",
                "rail.env:wsl:Ubuntu",
                "rail.env:wsl:Arch",
                "rail.search",
                "rail.config",
            ];
            for id in ids {
                let b = shot.bounds_of(id);
                assert_near(&shot, &format!("{id} width"), b.w, BUTTON);
                assert_near(&shot, &format!("{id} height"), b.h, BUTTON);
                assert_near(&shot, &format!("{id} centre x"), b.center().0, WIDTH / 2.0);
            }
            let first = shot.bounds_of("rail.env:native");
            assert_near(&shot, "first button top", first.y, PADDING_TOP);
            let (a, b, c) = (
                shot.bounds_of("rail.env:native"),
                shot.bounds_of("rail.env:wsl:Ubuntu"),
                shot.bounds_of("rail.env:wsl:Arch"),
            );
            assert_near(&shot, "native → Ubuntu gap", b.y - a.bottom(), GAP);
            assert_near(&shot, "Ubuntu → Arch gap", c.y - b.bottom(), GAP);
        },
    );
}

#[test]
fn ac_rail_03_order_groups_and_bottom_edge() {
    case(
        "ac_rail_03_order_groups_and_bottom_edge",
        Some("AC-RAIL-03"),
        "c3-main",
        "layout",
        || {
            let shot = open("c3-main", &c3_main()).driver.capture();
            shot.assert_vertical_order(&[
                "rail.env:native",
                "rail.env:wsl:Ubuntu",
                "rail.env:wsl:Arch",
                "rail.search",
                "rail.usage:claude",
                "rail.usage:codex",
                "rail.usage:copilot",
                "rail.config",
            ]);
            let config = shot.bounds_of("rail.config");
            assert_near(&shot, "settings bottom", config.bottom(), C3.1 - PADDING_BOTTOM);
            let (search, claude, copilot) = (
                shot.bounds_of("rail.search"),
                shot.bounds_of("rail.usage:claude"),
                shot.bounds_of("rail.usage:copilot"),
            );
            // layout-c3: 12 px between the groups (a 4 px spacer inside a 4 px flex gap).
            assert_near(&shot, "search → usage", claude.y - search.bottom(), GROUP_SPACING);
            assert_near(&shot, "usage → settings", config.y - copilot.bottom(), GROUP_SPACING);
            // The environments are far above: flexible space between the groups.
            assert!(search.y - shot.bounds_of("rail.env:wsl:Arch").bottom() > 100.0);
        },
    );
}

#[test]
fn ac_rail_03_without_usage_settings_follows_search() {
    case(
        "ac_rail_03_without_usage_settings_follows_search",
        Some("AC-RAIL-03"),
        "f3-empty",
        "layout",
        || {
            let mut input = c3_main();
            input.usage.clear();
            let shot = open("f3-empty", &input).driver.capture();
            shot.assert_absent("rail.usage:claude");
            let (search, config) = (shot.bounds_of("rail.search"), shot.bounds_of("rail.config"));
            assert_near(&shot, "search → settings", config.y - search.bottom(), GROUP_SPACING);
            assert_near(&shot, "settings bottom", config.bottom(), C3.1 - PADDING_BOTTOM);
        },
    );
}

#[test]
fn ac_rail_04_selected_environment_fill_and_ink() {
    case(
        "ac_rail_04_selected_environment_fill_and_ink",
        Some("AC-RAIL-04"),
        "c3-main",
        "probe",
        || {
            let shot = open("c3-main", &c3_main()).driver.capture();
            let id = "rail.env:wsl:Ubuntu";
            let (fill, bg) = (token("fill_selected"), token("bg"));
            let b = shot.bounds_of(id);
            for p in [
                fill_point(&shot, id),
                (b.right() - 5.0, b.y + 5.0),
                (b.x + 5.0, b.bottom() - 5.0),
            ] {
                shot.probe_px(p, fill);
            }
            assert_ink(&shot, "rail.env.icon:wsl:Ubuntu", fill, token("fg_strong"));
            // No side pill or bar: every column left of the button is bg for the button's full height.
            shot.probe_region(
                Rect {
                    x: 0.0,
                    y: b.y,
                    w: b.x - 1.0,
                    h: b.h,
                },
                bg,
            );
            // The button's edge is only the fill: no outline while it is not keyboard-focused.
            for (x, y) in [
                (b.x + 0.5, b.center().1),
                (b.right() - 0.5, b.center().1),
                (b.center().0, b.y + 0.5),
            ] {
                let (dx, dy) = shot.device_point((x, y));
                assert_eq!(shot.pixel(dx, dy), fill, "edge pixel at ({x}, {y})");
            }
        },
    );
}

#[test]
fn ac_rail_05_unselected_and_stopped_ink() {
    case(
        "ac_rail_05_unselected_and_stopped_ink",
        Some("AC-RAIL-05"),
        "c3-main",
        "probe",
        || {
            let shot = open("c3-main", &c3_main()).driver.capture();
            let bg = token("bg");
            for id in ["rail.env:native", "rail.env:wsl:Arch", "rail.search", "rail.config"] {
                shot.probe_px(fill_point(&shot, id), bg);
            }
            assert_ink(&shot, "rail.env.icon:native", bg, token("muted"));
            assert_ink(&shot, "rail.search.icon", bg, token("muted"));
            assert_ink(&shot, "rail.config.icon", bg, token("muted"));
            assert_ink(&shot, "rail.env.icon:wsl:Arch", bg, token("faint"));
        },
    );
}

#[test]
fn ac_rail_06_badge_digit_at_the_corner_without_a_plate() {
    case(
        "ac_rail_06_badge_digit_at_the_corner_without_a_plate",
        Some("AC-RAIL-06"),
        "c3-main",
        "probe",
        || {
            let shot = open("c3-main", &c3_main()).driver.capture();
            let (button, badge) = (
                shot.bounds_of("rail.env:wsl:Ubuntu"),
                shot.bounds_of("rail.env.badge:wsl:Ubuntu"),
            );
            assert_near(&shot, "badge right inset", button.right() - badge.right(), BADGE_RIGHT);
            assert_near(
                &shot,
                "badge bottom inset",
                button.bottom() - badge.bottom(),
                BADGE_BOTTOM,
            );
            let (fill, blocked) = (token("fill_selected"), status("blocked"));
            assert_ink(&shot, "rail.env.badge:wsl:Ubuntu", fill, blocked);
            // Only the fill, the digit's blend with it and the digit itself: no plate behind the digit.
            shot.scan_region(Some(badge), &[fill, blocked], &["rail.env.badge:wsl:Ubuntu"]);
            shot.assert_absent("rail.env.badge:native");
            shot.assert_absent("rail.env.badge:wsl:Arch");
        },
    );
}

#[test]
fn ac_rail_07_badge_follows_the_next_status_event() {
    case(
        "ac_rail_07_badge_follows_the_next_status_event",
        Some("AC-RAIL-07"),
        "s-attention-empty",
        "interact",
        || {
            let mut opened = open("s-attention-empty", &c3_main());
            assert!(opened.driver.capture().has_id("rail.env.badge:wsl:Ubuntu"));
            let mut input = c3_main();
            input.blocked.clear();
            opened.set_input(&input);
            let shot = opened.driver.capture();
            assert!(shot.ids_matching("rail.env.badge:").is_empty(), "badge absent at 0");
            input.blocked.insert("wsl:Arch".into(), 3);
            opened.set_input(&input);
            let shot = opened.driver.capture();
            assert!(shot.has_id("rail.env.badge:wsl:Arch"));
            assert_ink(&shot, "rail.env.badge:wsl:Arch", token("bg"), status("blocked"));
        },
    );
}

#[test]
fn ac_rail_08_usage_buttons_icons_and_value_tones() {
    case(
        "ac_rail_08_usage_buttons_icons_and_value_tones",
        Some("AC-RAIL-08"),
        "c3-main",
        "layout, probe",
        || {
            let shot = open("c3-main", &c3_main()).driver.capture();
            let bg = token("bg");
            for provider in ["claude", "codex", "copilot"] {
                let b = shot.bounds_of(&format!("rail.usage:{provider}"));
                assert_near(&shot, "usage width", b.w, 32.0);
                assert_near(&shot, "usage height", b.h, 40.0);
                assert_near(&shot, "usage centre x", b.center().0, WIDTH / 2.0);
                let icon = shot.bounds_of(&format!("rail.usage.icon:{provider}"));
                assert_near(&shot, "usage icon size", icon.w, 14.0);
                // Icon above the value, 4 px apart.
                let value = shot.bounds_of(&format!("rail.usage.value:{provider}"));
                assert_near(&shot, "icon → value gap", value.y - icon.bottom(), 4.0);
                assert_ink(&shot, &format!("rail.usage.icon:{provider}"), bg, token("muted"));
            }
            let (claude, codex) = (shot.bounds_of("rail.usage:claude"), shot.bounds_of("rail.usage:codex"));
            assert_near(&shot, "usage button pitch", codex.y - claude.bottom(), GAP);
            assert_ink(&shot, "rail.usage.value:claude", bg, token("muted"));
            assert_ink(&shot, "rail.usage.value:codex", bg, status("blocked"));
            assert_ink(&shot, "rail.usage.value:copilot", bg, status("error"));
        },
    );
}

#[test]
fn ac_rail_11_errored_provider_shows_the_icon_alone() {
    case(
        "ac_rail_11_errored_provider_shows_the_icon_alone",
        Some("AC-RAIL-11"),
        "s-usage-error",
        "probe",
        || {
            let mut input = c3_main();
            input.usage[1] = usage(
                Provider::Codex,
                UsageReading::Error,
                "Codex updates the next time Codex runs",
            );
            let shot = open("s-usage-error", &input).driver.capture();
            assert!(shot.has_id("rail.usage.icon:codex"));
            shot.assert_absent("rail.usage.value:codex");
            assert!(shot.has_id("rail.usage.value:claude"));
        },
    );
}

#[test]
fn ac_rail_12_open_usage_trigger_is_a_plain_fill() {
    case(
        "ac_rail_12_open_usage_trigger_is_a_plain_fill",
        Some("AC-RAIL-12"),
        "c3-usage",
        "probe",
        || {
            let mut input = c3_main();
            input.usage[0].open = true;
            let shot = open("c3-usage", &input).driver.capture();
            let (id, fill) = ("rail.usage:claude", token("fill_selected"));
            let b = shot.bounds_of(id);
            shot.probe_px((b.x + 5.0, b.y + 5.0), fill);
            shot.probe_px((b.right() - 5.0, b.y + 5.0), fill);
            for (x, y) in [
                (b.x + 0.5, b.center().1),
                (b.right() - 0.5, b.center().1),
                (b.center().0, b.bottom() - 0.5),
            ] {
                let (dx, dy) = shot.device_point((x, y));
                assert_eq!(
                    shot.pixel(dx, dy),
                    fill,
                    "edge pixel at ({x}, {y}) is not the plain fill"
                );
            }
            assert_ink(&shot, "rail.usage.icon:claude", fill, token("fg_strong"));
            // The other buttons stay unfilled.
            shot.probe_px(fill_point(&shot, "rail.usage:codex"), token("bg"));
        },
    );
}

#[test]
fn ac_rail_13_tooltips_appear_on_hover() {
    case(
        "ac_rail_13_tooltips_appear_on_hover",
        Some("AC-RAIL-13"),
        "c3-main",
        "interact",
        || {
            let mut opened = open("c3-main", &c3_main());
            let mut widths = Vec::new();
            for id in ["rail.env:native", "rail.env:wsl:Arch", "rail.config", "rail.search"] {
                opened.driver.hover(id);
                opened.driver.advance(Duration::from_millis(600));
                let shot = opened.driver.capture();
                assert!(shot.has_id("tooltip"), "no tooltip after hovering {id}");
                let tip = shot.bounds_of("tooltip");
                assert!(tip.w > 20.0 && tip.h > 10.0, "{id}: tooltip {tip:?}");
                // #000 with a 1 px line_strong edge, text in fg.
                let (dx, dy) = shot.device_point((tip.x + 0.5, tip.center().1));
                assert_eq!(shot.pixel(dx, dy), token("line_strong"), "{id}: tooltip edge");
                assert_ink(&shot, "tooltip", token("bg"), token("fg"));
                widths.push(tip.w);
            }
            // `Windows` < `WSL · Arch (stopped)`; `Settings` < `Go to session  Ctrl+Shift+O`.
            assert!(widths[0] < widths[1], "{widths:?}");
            assert!(widths[2] < widths[3], "{widths:?}");
        },
    );
}

#[test]
fn ac_rail_14_click_selects_the_environment() {
    case(
        "ac_rail_14_click_selects_the_environment",
        Some("AC-RAIL-14"),
        "c3-main",
        "interact",
        || {
            let mut opened = open("c3-main", &c3_main());
            opened.driver.click("rail.env:wsl:Arch");
            assert_eq!(opened.take_events(), [RailAction::SelectEnv("wsl:Arch".into())]);
            opened.driver.click("rail.env:native");
            assert_eq!(opened.take_events(), [RailAction::SelectEnv("native".into())]);
            // The root applies the selection; the fill and the ink follow.
            let mut input = c3_main();
            input.selected = Some("wsl:Arch".into());
            opened.set_input(&input);
            let shot = opened.driver.capture();
            let fill = token("fill_selected");
            shot.probe_px(fill_point(&shot, "rail.env:wsl:Arch"), fill);
            assert_ink(&shot, "rail.env.icon:wsl:Arch", fill, token("faint"));
            shot.probe_px(fill_point(&shot, "rail.env:wsl:Ubuntu"), token("bg"));
            assert_ink(&shot, "rail.env.icon:wsl:Ubuntu", token("bg"), token("muted"));
        },
    );
}

#[test]
fn ac_rail_15_search_and_settings_ask_for_their_palettes() {
    case(
        "ac_rail_15_search_and_settings_ask_for_their_palettes",
        Some("AC-RAIL-15"),
        "c3-main",
        "interact",
        || {
            let mut opened = open("c3-main", &c3_main());
            opened.driver.click("rail.config");
            assert_eq!(opened.take_events(), [RailAction::OpenSettings]);
            opened.driver.click("rail.search");
            assert_eq!(opened.take_events(), [RailAction::OpenSearch]);
            opened.driver.click("rail.usage:codex");
            assert_eq!(opened.take_events(), [RailAction::OpenUsage(Provider::Codex)]);
            // Escape in the palette returns focus here.
            opened.focus(&Stop::Config);
            assert_eq!(opened.focused(), Some(Stop::Config));
        },
    );
}

#[test]
fn ac_rail_16_collapsed_panel_window_keeps_the_rail_bounds() {
    case(
        "ac_rail_16_collapsed_panel_window_keeps_the_rail_bounds",
        Some("AC-RAIL-16"),
        "c3-collapsed",
        "layout",
        || {
            let main = open("c3-main", &c3_main()).driver.capture();
            let narrow = open_sized("c3-collapsed", &c3_main(), COLLAPSED, 1.0).driver.capture();
            let top = [
                "rail.env:native",
                "rail.env:wsl:Ubuntu",
                "rail.env:wsl:Arch",
                "rail.search",
                "rail.usage:claude",
            ];
            for id in top {
                let (a, b) = (main.bounds_of(id), narrow.bounds_of(id));
                assert_eq!((a.x, a.w, a.h), (b.x, b.w, b.h), "{id}");
            }
            for id in ["rail.env:native", "rail.env:wsl:Ubuntu", "rail.env:wsl:Arch"] {
                assert_eq!(main.bounds_of(id).y, narrow.bounds_of(id).y, "{id}");
            }
            let (rail, config) = (narrow.bounds_of("rail"), narrow.bounds_of("rail.config"));
            assert_eq!((rail.w, rail.h), (WIDTH, COLLAPSED.1));
            assert_near(
                &narrow,
                "settings bottom",
                config.bottom(),
                COLLAPSED.1 - PADDING_BOTTOM,
            );
        },
    );
}

#[test]
fn ac_rail_17_every_icon_draws_ink_from_the_icon_font() {
    case(
        "ac_rail_17_every_icon_draws_ink_from_the_icon_font",
        Some("AC-RAIL-17"),
        "c3-main",
        "probe",
        || {
            let mut input = c3_main();
            input.distros.push(Distro {
                name: "Debian".into(),
                state: EnvState::Connected,
            });
            input.order.clear();
            let shot = open("c3-main", &input).driver.capture();
            assert!(
                shot.missing_glyphs.is_empty(),
                "missing glyphs: {:?}",
                shot.missing_glyphs
            );
            let icons = shot.ids_matching("rail.env.icon:");
            assert_eq!(icons.len(), 4);
            let bg = token("bg");
            for icon in icons {
                let ink = peak(&shot, icon.bounds, bg);
                let ink = ink.max_channel_delta(bg);
                // The selected one sits on fill_selected, whose own distance from bg is small.
                assert!(ink > 0x40, "{}: no ink ({ink})", icon.id);
            }
            // All four glyph shapes differ: the icon boxes hold distinct ink masks.
            let masks: Vec<Vec<bool>> = ["native", "wsl:Ubuntu", "wsl:Arch", "wsl:Debian"]
                .iter()
                .map(|env| {
                    let rect = shot.bounds_of(&format!("rail.env.icon:{env}"));
                    let fill = if *env == "wsl:Ubuntu" {
                        token("fill_selected")
                    } else {
                        bg
                    };
                    crate::harness::probe::ink_mask(shot.pixels(), shot.device_rect(rect), fill)
                })
                .collect();
            for i in 0..masks.len() {
                for j in i + 1..masks.len() {
                    assert_ne!(masks[i], masks[j], "icons {i} and {j} look the same");
                }
            }
        },
    );
}

#[test]
fn ac_rail_22_hidden_distro_has_no_button() {
    case(
        "ac_rail_22_hidden_distro_has_no_button",
        Some("AC-RAIL-22"),
        "s-hidden-distro",
        "layout",
        || {
            let mut input = c3_main();
            input.hidden = vec!["wsl:Arch".into()];
            for name in ["docker-desktop", "docker-desktop-data"] {
                input.distros.push(Distro {
                    name: name.into(),
                    state: EnvState::Stopped,
                });
            }
            let shot = open("s-hidden-distro", &input).driver.capture();
            let envs: Vec<&str> = shot.ids_matching("rail.env:").iter().map(|b| b.id.as_str()).collect();
            assert_eq!(envs, ["rail.env:native", "rail.env:wsl:Ubuntu"]);
        },
    );
}

#[test]
fn rail_starting_environment_is_faint_and_static() {
    case(
        "rail_starting_environment_is_faint_and_static",
        None,
        "s-env-starting",
        "probe",
        || {
            let mut input = c3_main();
            input.selected = Some("wsl:Arch".into());
            input.distros[1].state = EnvState::Starting;
            let mut opened = open("s-env-starting", &input);
            let first = opened.driver.capture();
            let fill = token("fill_selected");
            first.probe_px(fill_point(&first, "rail.env:wsl:Arch"), fill);
            assert_ink(&first, "rail.env.icon:wsl:Arch", fill, token("faint"));
            // Nothing animates (D27): a frame a spinner step later is pixel-identical.
            opened.driver.advance(Duration::from_millis(125));
            let later = opened.driver.capture();
            assert_eq!(first.pixels(), later.pixels(), "starting state must not animate");
            // Connected at +2 s: the same selected button turns fg_strong.
            input.distros[1].state = EnvState::Connected;
            opened.set_input(&input);
            let connected = opened.driver.capture();
            assert_ink(&connected, "rail.env.icon:wsl:Arch", fill, token("fg_strong"));
        },
    );
}

#[test]
fn rail_chrome_has_no_hue_beyond_badge_and_usage_values() {
    case(
        "rail_chrome_has_no_hue_beyond_badge_and_usage_values",
        Some("AC-TOK-01"),
        "c3-main",
        "scan",
        || {
            let shot = open("c3-main", &c3_main()).driver.capture();
            let rail = shot.bounds_of("rail");
            shot.no_hue(
                Some(rail),
                &[
                    "rail.env.badge:wsl:Ubuntu",
                    "rail.usage.value:codex",
                    "rail.usage.value:copilot",
                ],
            );
            shot.no_accent_bar("rail.env:wsl:Ubuntu", token("fill_selected"));
        },
    );
}

#[test]
fn rail_tab_visits_buttons_in_visual_order() {
    case(
        "rail_tab_visits_buttons_in_visual_order",
        Some("AC-A11Y-04"),
        "s-keyboard-walk",
        "interact",
        || {
            let mut opened = open("s-keyboard-walk", &c3_main());
            opened.driver.capture();
            let mut visited = Vec::new();
            for _ in 0..8 {
                opened.tab(true);
                visited.push(opened.focused().map(|s| s.element_id()).unwrap_or_default());
            }
            assert_eq!(
                visited,
                [
                    "rail.env:native",
                    "rail.env:wsl:Ubuntu",
                    "rail.env:wsl:Arch",
                    "rail.search",
                    "rail.usage:claude",
                    "rail.usage:codex",
                    "rail.usage:copilot",
                    "rail.config",
                ]
            );
            opened.tab(false);
            assert_eq!(opened.focused(), Some(Stop::Usage(Provider::Copilot)));
        },
    );
}

#[test]
fn rail_arrow_keys_move_focus_and_show_a_one_pixel_ring() {
    case(
        "rail_arrow_keys_move_focus_and_show_a_one_pixel_ring",
        Some("AC-A11Y-04"),
        "s-keyboard-walk",
        "interact, probe",
        || {
            let mut opened = open("s-keyboard-walk", &c3_main());
            opened.driver.capture();
            opened.focus(&Stop::Env("native".into()));
            opened.driver.keys("down");
            assert_eq!(opened.focused(), Some(Stop::Env("wsl:Ubuntu".into())));
            opened.driver.keys("down down");
            assert_eq!(opened.focused(), Some(Stop::Search));
            opened.driver.keys("up");
            assert_eq!(opened.focused(), Some(Stop::Env("wsl:Arch".into())));
            opened.driver.keys("end");
            assert_eq!(opened.focused(), Some(Stop::Config));
            opened.driver.keys("down");
            assert_eq!(opened.focused(), Some(Stop::Config), "no wrap at the bottom");
            opened.driver.keys("home");
            assert_eq!(opened.focused(), Some(Stop::Env("native".into())));
            opened.driver.keys("up");
            assert_eq!(opened.focused(), Some(Stop::Env("native".into())), "no wrap at the top");

            // The ring is a 1 px inset `muted` outline on the focused button only.
            let shot = opened.driver.capture();
            let muted = token("muted");
            let b = shot.bounds_of("rail.env:native");
            for (x, y) in [
                (b.x + 0.5, b.center().1),
                (b.right() - 0.5, b.center().1),
                (b.center().0, b.y + 0.5),
            ] {
                let (dx, dy) = shot.device_point((x, y));
                assert_eq!(shot.pixel(dx, dy), muted, "ring pixel at ({x}, {y})");
            }
            // One ring: the pixel just inside it is the button's own bg, and no other button has an edge.
            let (dx, dy) = shot.device_point((b.x + 1.5, b.center().1));
            assert_eq!(shot.pixel(dx, dy), token("bg"));
            let other = shot.bounds_of("rail.env:wsl:Arch");
            let (dx, dy) = shot.device_point((other.x + 0.5, other.center().1));
            assert_eq!(shot.pixel(dx, dy), token("bg"));

            // A mouse click focuses but draws no ring (R3).
            opened.driver.click("rail.env:wsl:Arch");
            let shot = opened.driver.capture();
            let other = shot.bounds_of("rail.env:wsl:Arch");
            let (dx, dy) = shot.device_point((other.x + 0.5, other.center().1));
            assert_ne!(shot.pixel(dx, dy), token("muted"), "no ring after a click");
        },
    );
}

#[test]
fn rail_enter_space_and_brackets_act_once() {
    case(
        "rail_enter_space_and_brackets_act_once",
        Some("AC-RAIL-14"),
        "c3-main",
        "interact",
        || {
            let mut opened = open("c3-main", &c3_main());
            opened.driver.capture();
            opened.focus(&Stop::Env("wsl:Arch".into()));
            opened.driver.keys("enter");
            assert_eq!(opened.take_events(), [RailAction::SelectEnv("wsl:Arch".into())]);
            opened.focus(&Stop::Config);
            opened.driver.keys("space");
            assert_eq!(opened.take_events(), [RailAction::OpenSettings]);
            opened.focus(&Stop::Search);
            opened.driver.keys("enter");
            assert_eq!(opened.take_events(), [RailAction::OpenSearch]);
            // `[` and `]` select the neighbour of the selected environment (Ubuntu), wherever focus is.
            opened.driver.keys("]");
            assert_eq!(opened.take_events(), [RailAction::SelectEnv("wsl:Arch".into())]);
            opened.driver.keys("[");
            assert_eq!(opened.take_events(), [RailAction::SelectEnv("native".into())]);
            opened.driver.keys("escape");
            assert_eq!(opened.take_events(), [RailAction::Leave]);
            // Modified chords are the global keymap's, not the rail's.
            opened.driver.keys("ctrl-shift-]");
            assert_eq!(opened.take_events(), []);
        },
    );
}

#[test]
fn rail_hover_fills_an_unselected_button_only() {
    case(
        "rail_hover_fills_an_unselected_button_only",
        Some("AC-RAIL-04"),
        "c3-main",
        "interact, probe",
        || {
            let mut opened = open("c3-main", &c3_main());
            opened.driver.hover("rail.env:native");
            let shot = opened.driver.capture();
            shot.probe_px(fill_point(&shot, "rail.env:native"), token("fill_hover"));
            opened.driver.hover("rail.env:wsl:Ubuntu");
            let shot = opened.driver.capture();
            shot.probe_px(fill_point(&shot, "rail.env:wsl:Ubuntu"), token("fill_selected"));
            shot.probe_px(fill_point(&shot, "rail.env:native"), token("bg"));
        },
    );
}
