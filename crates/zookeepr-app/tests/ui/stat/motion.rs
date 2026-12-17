//! The spinner is the only animation (AC-STAT-06) and a terminal's glyph changes at most
//! `motion.status_coalesce_hz` times a second (AC-STAT-13).

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui::App;
use zookeepr_app::{
    conn::Item,
    vm::{status::shown, tabs::TabStatus},
};
use zookeepr_proto::{
    ids::TerminalId,
    model::{AgentStatus, Shown, StatusView, Word},
    msg::{DaemonMsg, Event, EventBody},
};

use super::{focus, glyphs::glyph_ids, spinner_steps};
use crate::{
    harness::{
        Scenario, Spec, case,
        fake_core::real_id,
        ids::Rect,
        render::{Driver, Shot},
        spec::Rgb,
    },
    tree::root_of,
};

/// Offsets (ms) of the captures: off-period and mid-step ones catch any animation whose period divides a second.
const OFFSETS: [u64; 10] = [0, 62, 125, 250, 333, 500, 750, 1000, 1500, 2000];

/// How far the turning arc reaches past its box (logical px).
const SWEEP: f32 = 3.0;

/// The boxes of the glyphs drawn in the working colour: the only pixels allowed to change.
fn working_boxes(shot: &Shot) -> Vec<Rect> {
    let states = ["working", "blocked", "done", "idle", "error", "resuming"];
    let mut out = Vec::new();
    for id in glyph_ids(shot) {
        let rect = shot.bounds_of(&id);
        let (x0, y0, _, _) = shot.device_rect(rect);
        let bg = shot.pixel(x0, y0);
        let ink = super::peak(shot, rect, bg);
        let from_bg = |c: Rgb| -> [f32; 3] { std::array::from_fn(|i| f32::from(c.0[i]) - f32::from(bg.0[i])) };
        let v = from_bg(ink);
        let norm = |v: [f32; 3]| v.iter().map(|c| c * c).sum::<f32>().sqrt();
        if norm(v) == 0.0 {
            continue;
        }
        let cos = |state: &str| {
            let u = from_bg(super::status(state));
            v.iter().zip(&u).map(|(a, b)| a * b).sum::<f32>() / (norm(v) * norm(u))
        };
        let nearest = states
            .iter()
            .max_by(|a, b| cos(a).total_cmp(&cos(b)))
            .copied()
            .unwrap_or("idle");
        // The arc turns about the box centre and its tips sweep up to about 2.2 px past the 14 px box.
        if nearest == "working" {
            out.push(rect.inset(-SWEEP));
        }
    }
    out
}

/// The first pixel (device x, y) where `a` and `b` differ outside `masks`: rows compare as byte slices, cut around
/// the masked spans.
fn differs_outside(a: &Shot, b: &Shot, masks: &[Rect]) -> Option<(usize, usize)> {
    let (ia, ib) = (a.pixels(), b.pixels());
    let width = ia.width() as usize;
    let (ra, rb) = (ia.as_raw(), ib.as_raw());
    let boxes: Vec<_> = masks.iter().map(|m| a.device_rect(*m)).collect();
    for y in 0..ia.height() as usize {
        let mut spans: Vec<(usize, usize)> = boxes
            .iter()
            .filter(|(_, y0, _, y1)| (*y0 as usize..*y1 as usize).contains(&y))
            .map(|(x0, _, x1, _)| (*x0 as usize, *x1 as usize))
            .collect();
        spans.sort_unstable();
        let mut from = 0;
        for (x0, x1) in spans.into_iter().chain([(width, width)]) {
            if x0 > from {
                let (s, e) = ((y * width + from) * 4, (y * width + x0) * 4);
                if ra[s..e] != rb[s..e] {
                    let i = ra[s..e].iter().zip(&rb[s..e]).position(|(p, q)| p != q).unwrap_or(0);
                    return Some((from + i / 4, y));
                }
            }
            from = from.max(x1);
        }
    }
    None
}

fn executor_now(d: &mut Driver) -> std::time::Instant {
    d.cx.update(|cx| cx.background_executor().now())
}

/// With no events, every timer that fires within two seconds is the spinner's (AC-STAT-06's `AppTimers` check: the
/// app arms its timers on the executor, so a timer of any other purpose would fire without a spinner step).
fn only_the_spinner_ticks(scenario: &str) {
    let mut d = Scenario::new(scenario).open();
    focus(&mut d);
    let fps = Spec::get().raw["motion"]["spinner_fps"]
        .as_integer()
        .expect("motion.spinner_fps") as u32;
    let steps = spinner_steps(&mut d);
    let start = executor_now(&mut d);
    let mut fired = 0;
    while d.advance_to_next_timer() {
        // A timer armed for later (the minute tick of the Agents ages) is not an animation: it is past the window.
        if executor_now(&mut d).duration_since(start) > Duration::from_secs(2) {
            break;
        }
        fired += 1;
        assert_eq!(
            steps.get(),
            fired,
            "{scenario}: timer {fired} within 2 s was not a spinner step"
        );
    }
    assert_eq!(fired, 2 * fps, "{scenario}: spinner steps in 2 s");
}

/// The frames at [`OFFSETS`] differ only inside the working glyph boxes.
fn only_the_spinner_moves(scenario: &str) {
    let mut d = Scenario::new(scenario).open();
    focus(&mut d);
    let first = d.capture();
    let masks = working_boxes(&first);
    assert!(!masks.is_empty(), "{scenario}: no working glyph to move");
    let inside = |shot: &Shot| masks.iter().map(|m| shot.device_rect(*m)).collect::<Vec<_>>();
    let ink = |shot: &Shot| {
        let image = shot.pixels();
        inside(shot)
            .into_iter()
            .flat_map(|(x0, y0, x1, y1)| (y0..y1).flat_map(move |y| (x0..x1).map(move |x| (x, y))))
            .flat_map(|(x, y)| image.get_pixel(x, y).0)
            .collect::<Vec<u8>>()
    };
    let turning = ink(&first);
    let mut turned = false;
    let mut at = 0;
    for &t in &OFFSETS[1..] {
        d.advance(Duration::from_millis(t - at));
        at = t;
        let shot = d.capture();
        if let Some((x, y)) = differs_outside(&first, &shot, &masks) {
            panic!("{scenario}: +{t} ms differs outside the working glyph boxes at device ({x}, {y})");
        }
        turned |= ink(&shot) != turning;
    }
    assert!(turned, "{scenario}: the working glyph never turned in 2 s");
}

#[test]
fn ac_stat_06_d_no_other_timer_fires_in_the_main_window() {
    case(
        "ac_stat_06_d_no_other_timer_fires_in_the_main_window",
        Some("AC-STAT-06"),
        "c3-main",
        "perf",
        || only_the_spinner_ticks("c3-main"),
    );
}

#[test]
fn ac_stat_06_e_no_other_timer_fires_behind_the_palette() {
    case(
        "ac_stat_06_e_no_other_timer_fires_behind_the_palette",
        Some("AC-STAT-06"),
        "f3-palette",
        "perf",
        || only_the_spinner_ticks("f3-palette"),
    );
}

#[test]
fn ac_stat_06_f_no_other_timer_fires_behind_a_dialog() {
    case(
        "ac_stat_06_f_no_other_timer_fires_behind_a_dialog",
        Some("AC-STAT-06"),
        "f3-confirm",
        "perf",
        || only_the_spinner_ticks("f3-confirm"),
    );
}

/// A frame drawn at a step boundary before the spinner timer's task runs (a redraw for output or input due at the
/// same instant) leaves the step to the timer: one step, not two.
#[test]
fn ac_stat_06_g_a_frame_at_a_step_boundary_steps_the_spinner_once() {
    case(
        "ac_stat_06_g_a_frame_at_a_step_boundary_steps_the_spinner_once",
        Some("AC-STAT-06"),
        "c3-main",
        "perf",
        || {
            let mut d = Scenario::new("c3-main").open();
            focus(&mut d);
            let steps = spinner_steps(&mut d);
            for boundary in 1..=3 {
                let executor = d.cx.background_executor().clone();
                let armed = executor
                    .dispatcher()
                    .as_test()
                    .is_some_and(|t| t.advance_clock_to_next_timer());
                assert!(armed, "the spinner timer is armed");
                // The frame is drawn before any task runs at the new instant, the timer's included.
                d.cx.update_window(d.window, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                })
                .expect("window open");
                d.cx.run_until_parked();
                assert_eq!(steps.get(), boundary, "one step per boundary");
            }
        },
    );
}

#[test]
fn ac_stat_06_a_only_the_spinner_animates_in_the_main_window() {
    case(
        "ac_stat_06_a_only_the_spinner_animates_in_the_main_window",
        Some("AC-STAT-06"),
        "c3-main",
        "scan",
        || only_the_spinner_moves("c3-main"),
    );
}

#[test]
fn ac_stat_06_b_only_the_spinner_animates_behind_the_palette() {
    case(
        "ac_stat_06_b_only_the_spinner_animates_behind_the_palette",
        Some("AC-STAT-06"),
        "f3-palette",
        "scan",
        || only_the_spinner_moves("f3-palette"),
    );
}

#[test]
fn ac_stat_06_c_only_the_spinner_animates_behind_a_dialog() {
    case(
        "ac_stat_06_c_only_the_spinner_animates_behind_a_dialog",
        Some("AC-STAT-06"),
        "f3-confirm",
        "scan",
        || only_the_spinner_moves("f3-confirm"),
    );
}

#[test]
fn ac_stat_15_a_only_the_spinner_animates_behind_the_usage_popover() {
    case(
        "ac_stat_15_a_only_the_spinner_animates_behind_the_usage_popover",
        Some("AC-STAT-15"),
        "c3-usage",
        "scan",
        || only_the_spinner_moves("c3-usage"),
    );
}

#[test]
fn ac_stat_15_b_no_other_timer_fires_behind_the_usage_popover() {
    case(
        "ac_stat_15_b_no_other_timer_fires_behind_the_usage_popover",
        Some("AC-STAT-15"),
        "c3-usage",
        "perf",
        || only_the_spinner_ticks("c3-usage"),
    );
}

/// A status event of the daemon for `terminal`, as its link would deliver it.
fn status_event(terminal: &TerminalId, n: u64, word: Word, state: Shown) -> Item {
    let view = StatusView {
        status: AgentStatus {
            word: Some(word),
            seq: n,
            ..AgentStatus::default()
        },
        state: Some(state),
        error: false,
        seen: false,
    };
    Item::Msg(DaemonMsg::Event(Event {
        seq: 10_000 + n,
        body: EventBody::Status {
            terminal: terminal.clone(),
            status: serde_json::to_value(view).expect("status json"),
        },
    }))
}

/// AC-STAT-13: twenty status events for one terminal, 50 ms apart, change its glyph at most
/// `motion.status_coalesce_hz` times within the second, and the last one shows once its window ends.
#[test]
fn ac_stat_13_twenty_status_events_in_a_second_repaint_the_glyph_at_most_four_times() {
    case(
        "ac_stat_13_twenty_status_events_in_a_second_repaint_the_glyph_at_most_four_times",
        Some("AC-STAT-13"),
        "c3-main",
        "perf",
        || {
            let mut d = Scenario::new("c3-main").open();
            focus(&mut d);
            let hz = Spec::get().raw["motion"]["status_coalesce_hz"]
                .as_integer()
                .expect("motion.status_coalesce_hz") as u32;
            let root = root_of(&mut d);
            let terminal: TerminalId = real_id("base-c3", "t_login_codex").parse().expect("terminal id");
            let glyph = {
                let (root, terminal) = (root.clone(), terminal.clone());
                move |cx: &App| {
                    let root = root.read(cx);
                    let info = root.terminals().iter().find(|t| t.id == terminal);
                    info.and_then(|t| shown(t.status.as_ref(), false))
                }
            };
            assert_eq!(d.cx.update(|cx| glyph(cx)), Some(TabStatus::Working));
            // Every change of what the glyph shows, seen as the root view reports it.
            let changes = Rc::new(Cell::new(0u32));
            let last = Rc::new(Cell::new(d.cx.update(|cx| glyph(cx))));
            d.cx.update(|cx| {
                let (changes, last, glyph) = (changes.clone(), last.clone(), glyph.clone());
                cx.observe(&root, move |_, cx| {
                    let now = glyph(cx);
                    if now != last.get() {
                        last.set(now);
                        changes.set(changes.get() + 1);
                    }
                })
                .detach();
            });
            // Blocked, done, working, blocked, …: every event differs from the one before it.
            let cycle = [
                (Word::Blocked, Shown::Blocked),
                (Word::Done, Shown::Done),
                (Word::Working, Shown::Working),
            ];
            for n in 0..20u64 {
                let (word, state) = cycle[n as usize % cycle.len()];
                let item = status_event(&terminal, n, word, state);
                d.deliver(item);
                // The twentieth event lands at +950 ms; the count is read at +999 ms.
                d.advance(Duration::from_millis(if n < 19 { 50 } else { 49 }));
            }
            let in_a_second = changes.get();
            assert!(
                in_a_second <= hz,
                "{in_a_second} glyph changes in 1 s, at most {hz} allowed"
            );
            assert!(in_a_second >= 2, "the glyph followed the agent: {in_a_second} changes");
            // The last event shows when its window ends.
            d.advance(Duration::from_millis(251));
            assert_eq!(
                d.cx.update(|cx| glyph(cx)),
                Some(TabStatus::Done),
                "the 20th event's state"
            );
        },
    );
}
