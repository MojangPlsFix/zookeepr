//! Agent status glyphs against the real core (M3.U3, M3.U4, M3.U10): FakeCore's tabs report their fixture status
//! over OSC 7501, so every glyph, count and the spinner come through the app's real status path. AC-STAT-01,
//! AC-STAT-05, AC-STAT-07, AC-STAT-16, AC-TABS-12, AC-TREE-21, AC-PERF-02/03/04; and a resumed command's note line
//! (AC-STATE-21). `glyphs`: AC-STAT-02/03/04 and AC-A11Y-07; `motion`: AC-STAT-05/06 and AC-STAT-13; `seen`:
//! AC-STAT-10.
//!
//! The working arc turns on the GPU (DECISIONS 2026-12-17): GPUI paints it once as an animated sprite and moves it
//! before each present. The harness cannot advance that pose (`Window::advance_scene_animations` is private to
//! GPUI), so captures show the arc at its starting pose; the tests check that the arc is painted animated, with the
//! spec's turn, and that turning it costs no timer and no redraw.

use std::time::Duration;

use gpui::{TimedTransformation, Transformation, radians};
use zookeepr_app::ui::{
    fonts::ui_font,
    status::{Spinner, spin},
    window::AppConfig,
};

pub(crate) mod glyphs;
mod motion;
mod seen;

use crate::harness::{
    Scenario, Spec, case,
    fake_core::real_id,
    ids::Rect,
    probe::{TextRun, calibrate_text},
    render::{Driver, Shot},
    spec::Rgb,
};

pub(crate) fn token(name: &str) -> Rgb {
    Spec::get().color(name)
}

pub(crate) fn status(name: &str) -> Rgb {
    Spec::get().status[name]
}

/// The pixel in `rect` that differs most from `bg`: the solid ink of a glyph.
pub(crate) fn peak(shot: &Shot, rect: Rect, bg: Rgb) -> Rgb {
    let (x0, y0, x1, y1) = shot.device_rect(rect);
    let image = shot.pixels();
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .map(|(x, y)| Rgb::from_pixel(image.get_pixel(x, y)))
        .max_by_key(|p| p.max_channel_delta(bg))
        .unwrap_or(bg)
}

fn assert_ink(shot: &Shot, id: &str, bg: Rgb, ink: Rgb) {
    let got = peak(shot, shot.bounds_of(id), bg);
    let tol = Spec::get().limits.text_fit_residual;
    assert!(
        got.max_channel_delta(ink) <= tol,
        "{id}: peak ink {got} != {ink} ±{tol} on {bg}"
    );
}

/// A status glyph's ink: its strongest pixel is `bg + α·(colour − bg)` with α near 1 (thin codicon strokes never
/// reach full coverage), so the hue is the state's and no other.
pub(crate) fn assert_glyph(shot: &Shot, id: &str, bg: Rgb, ink: Rgb) {
    let got = peak(shot, shot.bounds_of(id), bg);
    let (g, b, c) = (got.0.map(f32::from), bg.0.map(f32::from), ink.0.map(f32::from));
    let span: f32 = (0..3).map(|i| (c[i] - b[i]).powi(2)).sum();
    let alpha = (0..3).map(|i| (g[i] - b[i]) * (c[i] - b[i])).sum::<f32>() / span;
    let tol = f32::from(Spec::get().limits.text_fit_residual);
    let off = (0..3)
        .map(|i| (g[i] - (b[i] + alpha * (c[i] - b[i]))).abs())
        .fold(0.0, f32::max);
    assert!(
        alpha >= 0.85 && off <= tol,
        "{id}: peak ink {got} is not {ink} on {bg} (α {alpha:.2}, off {off:.1})"
    );
}

/// The device pixels of `id`'s box.
fn crop(shot: &Shot, id: &str) -> Vec<u8> {
    let (x0, y0, x1, y1) = shot.device_rect(shot.bounds_of(id));
    let image = shot.pixels();
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .flat_map(|(x, y)| image.get_pixel(x, y).0)
        .collect()
}

/// Gives the scenario window OS focus (HeadlessAppContext windows open unfocused).
pub(crate) fn focus(d: &mut Driver) {
    d.cx.update_window(d.window, |_, window, _| window.activate_window())
        .expect("window open");
    d.cx.run_until_parked();
    assert!(d.window_active(), "{}: the window did not take focus", d.scenario);
}

/// Whether working glyphs turn (the root's [`Spinner`]).
fn turning(d: &mut Driver) -> bool {
    d.cx.update(|cx| Spinner::turning(cx))
}

/// The sprites of a frame drawn now that the window turns before each present, in logical px.
pub(crate) fn turning_arcs(d: &mut Driver) -> Vec<Rect> {
    let scale = d.scale;
    d.glyph_sprites()
        .into_iter()
        .filter(|s| s.animated)
        .map(|s| {
            let (o, z) = (s.bounds.origin, s.bounds.size);
            Rect {
                x: o.x.0 / scale,
                y: o.y.0 / scale,
                w: z.width.0 / scale,
                h: z.height.0 / scale,
            }
        })
        .collect()
}

fn executor_now(d: &mut Driver) -> std::time::Instant {
    d.cx.update(|cx| cx.background_executor().now())
}

/// Turning glyphs cost no app work (AC-STAT-06, AC-PERF-03/04): over two seconds of fake time the root view is never
/// notified, and no timer fires in the two seconds after.
pub(crate) fn assert_no_redraws(d: &mut Driver, what: &str) {
    d.cx.run_until_parked();
    let before = d.root_notifies.get();
    d.advance(Duration::from_secs(2));
    let notifies = d.root_notifies.get() - before;
    assert_eq!(notifies, 0, "{what}: {notifies} root redraw(s) in 2 s");
    let start = executor_now(d);
    if d.advance_to_next_timer() {
        // A timer armed for later (the minute tick of the Agents ages) is past the window.
        let at = executor_now(d).duration_since(start);
        assert!(at > Duration::from_secs(2), "{what}: a timer fired at +{at:?}");
    }
}

/// The turn the spec asks for: clockwise from `motion.spinner_static_deg`, one turn per `motion.spinner_period_ms`
/// at a constant rate, presented at most `motion.spinner_fps` times a second.
fn spec_spin() -> TimedTransformation {
    let motion = &Spec::get().raw["motion"];
    let int = |k: &str| motion[k].as_integer().unwrap_or_else(|| panic!("motion.{k}"));
    let from = Transformation::rotate(radians((int("spinner_static_deg") as f32).to_radians()));
    TimedTransformation::rotation(Duration::from_millis(int("spinner_period_ms") as u64), from)
        .with_max_fps(int("spinner_fps") as f32)
}

/// c3-main's `login-fix` row: its codex is working.
fn working_glyph() -> String {
    format!("panel.tree.row.glyph:{}", real_id("base-c3", "w_login"))
}

#[test]
fn ac_stat_01_each_state_draws_its_glyph_in_its_colour() {
    case(
        "ac_stat_01_each_state_draws_its_glyph_in_its_colour",
        Some("AC-STAT-01"),
        "s-all-statuses",
        "probe",
        || {
            let base = "base-c3~s-all-statuses";
            let shot = Scenario::new("s-all-statuses").render();
            let glyph = |w: &str| format!("panel.tree.row.glyph:{}", real_id(base, w));
            // The current row (ui-mockups: blocked beats its working, done, idle and error tabs) sits on its fill.
            assert_glyph(&shot, &glyph("w_ui_mockups"), token("fill_selected"), status("blocked"));
            for (w, state) in [
                ("w_fix_pty", "error"),
                ("w_log_replay", "idle"),
                ("w_login", "working"),
                ("w_herdr_main", "working"),
                ("w_zk_main", "done"),
            ] {
                assert_glyph(&shot, &glyph(w), token("bg"), status(state));
            }
            // Tabs: the agent's glyph in its colour; the shells draw none (AC-TABS-12).
            let tab = |t: &str| real_id(base, t);
            assert_glyph(
                &shot,
                &format!("tabs.tab.glyph:{}", tab("t_update_ui_plan")),
                token("bg"),
                status("blocked"),
            );
            for shell in ["t_zsh", "t_nvim"] {
                shot.assert_absent(&format!("tabs.tab.glyph:{}", tab(shell)));
            }
        },
    );
}

#[test]
fn ac_tabs_12_shells_paint_no_glyph_agents_after_the_title() {
    case(
        "ac_tabs_12_shells_paint_no_glyph_agents_after_the_title",
        Some("AC-TABS-12"),
        "c3-main",
        "probe",
        || {
            let shot = Scenario::new("c3-main").render();
            let tab = |t: &str| real_id("base-c3", t);
            let agent = tab("t_update_ui_plan");
            let (title, glyph) = (
                shot.bounds_of(&format!("tabs.tab.title:{agent}")),
                shot.bounds_of(&format!("tabs.tab.glyph:{agent}")),
            );
            assert!(
                glyph.x >= title.right(),
                "the glyph follows the title: {glyph:?} after {title:?}"
            );
            assert_ink(
                &shot,
                &format!("tabs.tab.glyph:{agent}"),
                token("bg"),
                status("blocked"),
            );
            for shell in ["t_zsh", "t_nvim"] {
                let id = tab(shell);
                shot.assert_absent(&format!("tabs.tab.glyph:{id}"));
                // Nothing in a status colour anywhere in the shell's tab.
                let got = peak(&shot, shot.bounds_of(&format!("tabs.tab:{id}")), token("bg"));
                for state in ["working", "blocked", "done", "idle", "error", "resuming"] {
                    assert!(got.max_channel_delta(status(state)) > 8, "{shell}: {state} ink {got}");
                }
            }
        },
    );
}

#[test]
fn ac_tree_21_collapsed_project_shows_its_blocked_count() {
    case(
        "ac_tree_21_collapsed_project_shows_its_blocked_count",
        Some("AC-TREE-21"),
        "s-all-statuses",
        "probe",
        || {
            let base = "base-c3~s-all-statuses";
            let mut d = Scenario::new("s-all-statuses").open();
            // Attention and Agents take their share of the panel: dotfiles, the last project, is scrolled to.
            d.wheel("panel.tree", -10_000.0);
            let shot = d.capture();
            let count = format!("panel.tree.row.count:{}", real_id(base, "p_dotfiles"));
            assert_ink(&shot, &count, token("bg"), status("blocked"));
            let row = shot.bounds_of(&format!("panel.tree.row:{}", real_id(base, "p_dotfiles")));
            let at = shot.bounds_of(&count);
            assert!(
                row.right() - at.right() <= 12.0 + shot.layout_tolerance(),
                "right-aligned: {at:?} in {row:?}"
            );
            // It reads 1: the ink after its padding is that glyph's (another `1` elsewhere in the window would prove
            // nothing).
            let padding = crate::layout::metric("tree", "counters_padding");
            let text = Rect {
                x: at.x + padding,
                w: at.w - padding,
                ..at
            };
            let size = Spec::get().raw["type"]["roles"]["section_count"]["size"].as_integer();
            let run = TextRun {
                text: "1".into(),
                font: ui_font(500),
                size: size.expect("type.roles.section_count.size") as f32,
                origin: (text.x, text.y),
            };
            let one = calibrate_text(&shot, &run, status("blocked"), token("bg"));
            shot.probe_glyph(text, &one, token("bg"), status("blocked"));
            // No plate: only the row background and the digit's blend with it.
            shot.scan_region(Some(at), &[token("bg"), status("blocked")], &[]);
            // Unfolded projects and a dotfiles without a blocked agent (c3-main: idle) show no count.
            assert!(shot.ids_matching("panel.tree.row.count:").len() == 1);
            let c3 = Scenario::new("c3-main").render();
            assert!(c3.ids_matching("panel.tree.row.count:").is_empty());
        },
    );
}

/// The working arc turns smoothly in place: it is one animated sprite centred on its glyph box, turned by the spec's
/// rotation, and every frame drawn meanwhile shows the same box.
#[test]
fn ac_stat_05_the_working_glyph_turns_smoothly_in_place() {
    case(
        "ac_stat_05_the_working_glyph_turns_smoothly_in_place",
        Some("AC-STAT-05"),
        "s-spinner-steps",
        "interact",
        || {
            let mut d = Scenario::new("s-spinner-steps").open();
            focus(&mut d);
            assert!(
                turning(&mut d),
                "a shown window with motion allowed turns the working glyph"
            );
            assert_eq!(spin(), spec_spin(), "the arc's turn");
            let id = working_glyph();
            let first = d.capture();
            let glyph = first.bounds_of(&id);
            let arcs = turning_arcs(&mut d);
            let mine: Vec<_> = arcs.iter().filter(|a| glyph.contains_point(a.center())).collect();
            assert_eq!(mine.len(), 1, "one turning arc in {id} {glyph:?}: {arcs:?}");
            let (ax, ay) = mine[0].center();
            let (gx, gy) = glyph.center();
            assert!(
                (ax - gx).abs() <= 0.5 && (ay - gy).abs() <= 0.5,
                "the arc turns about its box centre: arc {:?} in {glyph:?}",
                mine[0]
            );
            let still = crop(&first, &id);
            for t in [125, 333, 500, 1000] {
                d.advance(Duration::from_millis(t));
                let shot = d.capture();
                assert_eq!(shot.bounds_of(&id), glyph, "+{t} ms: the glyph box moved");
                assert_eq!(crop(&shot, &id), still, "+{t} ms: a redraw moved the arc");
            }
        },
    );
}

/// `config.toml` with `[ui] reduce_motion` (`s-reduced-motion`), never changing.
#[derive(Clone)]
struct ReduceMotionConfig;

impl zookeepr_app::vm::config::ConfigFs for ReduceMotionConfig {
    fn mtime(&self, _: &std::path::Path) -> std::io::Result<zookeepr_app::vm::config::Stamp> {
        Ok(Some(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1)))
    }
    fn read(&self, _: &std::path::Path) -> std::io::Result<Option<String>> {
        Ok(Some("[ui]\nreduce_motion = true\n".to_owned()))
    }
    fn create_new(&self, _: &std::path::Path, _: &str) -> std::io::Result<()> {
        Err(std::io::ErrorKind::AlreadyExists.into())
    }
}

/// Redraws the root, as a config reload or the OS setting's `set_reduce_motion` does.
fn redraw(d: &mut Driver) {
    d.cx.update(|cx| cx.refresh_windows());
    d.cx.run_until_parked();
    d.capture();
}

/// Reduced motion: the working glyph holds `motion.spinner_static_deg` (the pose a capture shows), nothing in the
/// frame turns, and two seconds change nothing and arm no timer.
fn assert_static(d: &mut Driver, what: &str) {
    assert!(!turning(d), "{what}: the spinner turns");
    assert_eq!(turning_arcs(d), Vec::<Rect>::new(), "{what}: a turning sprite");
    let id = working_glyph();
    let first = crop(&d.capture(), &id);
    assert_no_redraws(d, what);
    assert_eq!(crop(&d.capture(), &id), first, "{what}: the glyph moved");
}

#[test]
fn ac_stat_07_a_config_reduce_motion_holds_the_glyph() {
    case(
        "ac_stat_07_a_config_reduce_motion_holds_the_glyph",
        Some("AC-STAT-07"),
        "s-reduced-motion",
        "interact, perf",
        || {
            use zookeepr_app::vm::config::ConfigPaths;
            let mut d = Scenario::new("s-reduced-motion").open();
            let dir = crate::panel::state_dir("ac-stat-07-config");
            let config = AppConfig::new(
                Box::new(ReduceMotionConfig),
                ConfigPaths::new(&dir.join("cfg"), &dir.join("state")),
                Vec::new(),
            );
            d.cx.update(|cx| cx.set_global(config));
            focus(&mut d);
            redraw(&mut d);
            assert_static(&mut d, "ui.reduce_motion");
        },
    );
}

#[test]
fn ac_stat_07_b_the_os_setting_is_followed_live() {
    case(
        "ac_stat_07_b_the_os_setting_is_followed_live",
        Some("AC-STAT-07"),
        "s-os-reduced-motion",
        "interact, perf",
        || {
            let mut d = Scenario::new("s-os-reduced-motion").open();
            d.cx.update(|cx| cx.set_reduce_motion(true));
            focus(&mut d);
            redraw(&mut d);
            assert_static(&mut d, "OS reduced motion");
            // At +2 s the OS setting turns off: the spinner turns again.
            d.cx.update(|cx| cx.set_reduce_motion(false));
            redraw(&mut d);
            assert!(turning(&mut d), "motion is back");
            assert!(!turning_arcs(&mut d).is_empty(), "the working glyph turns again");
        },
    );
}

/// A visible working agent costs presents only: at most `motion.spinner_fps` (≤ `motion.max_animation_fps`) a
/// second while nothing else changes, with no timer and no redraw.
#[test]
fn ac_perf_03_a_visible_working_agent_is_presented_at_most_spinner_fps() {
    case(
        "ac_perf_03_a_visible_working_agent_is_presented_at_most_spinner_fps",
        Some("AC-PERF-03"),
        "c3-main",
        "perf",
        || {
            let mut d = Scenario::new("c3-main").open();
            focus(&mut d);
            let motion = &Spec::get().raw["motion"];
            let fps = motion["spinner_fps"].as_integer().expect("motion.spinner_fps");
            let max = motion["max_animation_fps"]
                .as_integer()
                .expect("motion.max_animation_fps");
            assert!(fps <= max, "spinner_fps {fps} > max_animation_fps {max}");
            assert_eq!(spin(), spec_spin(), "presented at most spinner_fps times a second");
            assert!(!turning_arcs(&mut d).is_empty(), "the working glyph turns");
            assert_no_redraws(&mut d, "c3-main");
        },
    );
}

/// An unfocused window keeps turning its working glyphs, still without a timer or a redraw (DECISIONS 2026-12-17):
/// "it just stopped while testing" was the glyph freezing as focus went to another app.
#[test]
fn ac_perf_04_no_spinner_timer_focused_or_not() {
    case(
        "ac_perf_04_no_spinner_timer_focused_or_not",
        Some("AC-PERF-04"),
        "s-unfocused",
        "perf",
        || {
            let mut d = Scenario::new("s-unfocused").open();
            assert!(!d.window_active());
            assert!(!turning_arcs(&mut d).is_empty(), "unfocused: the working glyph turns");
            assert_no_redraws(&mut d, "unfocused");
            focus(&mut d);
            assert!(!turning_arcs(&mut d).is_empty(), "focused: the working glyph turns");
            assert_no_redraws(&mut d, "focused");
        },
    );
}

#[test]
fn ac_perf_02_tray_only_requests_no_spinner_frames() {
    case(
        "ac_perf_02_tray_only_requests_no_spinner_frames",
        Some("AC-PERF-02"),
        "s-tray-only",
        "perf",
        || {
            let mut d = Scenario::new("s-tray-only").open();
            focus(&mut d);
            assert!(!turning_arcs(&mut d).is_empty(), "the window turns its working glyph");
            d.close_window();
            assert_eq!(d.window_count(), 0, "closed to the tray");
            let start = executor_now(&mut d);
            if d.advance_to_next_timer() {
                let at = executor_now(&mut d).duration_since(start);
                assert!(at > Duration::from_secs(2), "a timer fired at +{at:?} without a window");
            }
        },
    );
}

#[test]
fn ac_stat_16_the_glyph_tooltip_names_the_state_and_the_message() {
    case(
        "ac_stat_16_the_glyph_tooltip_names_the_state_and_the_message",
        Some("AC-STAT-16"),
        "s-hover-status",
        "interact, text",
        || {
            let mut d = Scenario::new("s-hover-status").open();
            let tab = real_id("base-c3", "t_update_ui_plan");
            d.hover(&format!("tabs.tab.glyph:{tab}"));
            d.advance(Duration::from_millis(600));
            let shot = d.capture();
            assert!(shot.has_id("tooltip"), "no tooltip over the glyph");
            let text = d.text_dump();
            let lines = text.strings();
            let at = lines
                .iter()
                .position(|l| l == "Blocked")
                .unwrap_or_else(|| panic!("no `Blocked` line: {lines:?}"));
            // The message follows the state, unless the Attention row shaped the same line earlier in the frame
            // (GPUI shapes an identical line once per frame, however often it is drawn).
            let msg = "Allow edit to docs/PLAN.md?";
            let shaped_before = lines[..at].iter().any(|l| l == msg);
            assert!(
                shaped_before || lines.get(at + 1).map(String::as_str) == Some(msg),
                "{lines:?}"
            );
            let tip = shot.bounds_of("tooltip");
            // The message line is muted: no pixel of the tooltip is brighter than `fg` and its lower half peaks at muted.
            let lower = Rect {
                y: tip.center().1,
                h: tip.h / 2.0 - 2.0,
                ..tip
            };
            let ink = peak(&shot, lower, token("bg"));
            let tol = Spec::get().limits.text_fit_residual;
            assert!(
                ink.max_channel_delta(token("muted")) <= tol,
                "message ink {ink} != muted"
            );
        },
    );
}

/// AC-STATE-21 (s-resuming): the command tab `t_login_watch`, back after a crash as a fresh shell, shows exactly one
/// line `copy.resumed_command_note` with `cargo watch -x test`, in `colors.muted`: the core's note bytes
/// (`zookeepr_proto::terminal::command_note`) through the app's real attach, mirror and grid paint.
#[test]
fn ac_state_21_resumed_command_shows_one_muted_note() {
    case(
        "ac_state_21_resumed_command_shows_one_muted_note",
        Some("AC-STATE-21"),
        "s-resuming",
        "unit",
        || {
            let base = "base-c3~s-resuming";
            // Opened first: its connect seeds the core untimed.
            let mut d = Scenario::new("s-resuming").open();
            let tab = real_id(base, "t_login_watch");
            d.click(&format!("tabs.tab:{tab}"));
            let note = Spec::get().raw["copy"]["resumed_command_note"]
                .as_str()
                .expect("copy.resumed_command_note")
                .replace("{command}", "cargo watch -x test");
            // Settled once the tab's seeded screen (the note above it) is painted.
            crate::harness::fake_core::settle(&mut d);
            let root = crate::tree::root_of(&mut d);
            let (active, text) = d.cx.update(|cx| {
                let r = root.read(cx);
                let text = r.terminal_view(&tab).and_then(|v| v.read(cx).text(200).ok());
                (r.active_tab().map(str::to_owned), text.unwrap_or_default())
            });
            assert_eq!(active.as_deref(), Some(tab.as_str()));
            let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
            assert_eq!(lines.iter().filter(|l| **l == note).count(), 1, "{lines:#?}");
            assert_eq!(
                lines.iter().filter(|l| l.contains("not re-run")).count(),
                1,
                "{lines:#?}"
            );
            // The note is the grid's first row: its ink is `muted`, no brighter and no other hue.
            let shot = d.capture();
            let term = shot.bounds_of("term");
            let metrics = &Spec::get().raw["metrics"]["terminal"];
            let pad = |k: &str| metrics[k].as_integer().expect("terminal padding") as f32;
            let row = Rect {
                x: term.x + pad("padding_x"),
                y: term.y + pad("padding_y"),
                w: term.w - 2.0 * pad("padding_x"),
                h: Spec::get().terminal_line_px(),
            };
            let ink = peak(&shot, row, token("bg"));
            let tol = Spec::get().limits.text_fit_residual;
            assert!(ink.max_channel_delta(token("muted")) <= tol, "note ink {ink} != muted");
        },
    );
}
