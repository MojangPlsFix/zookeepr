//! The spinner is the only animation and keeps turning (AC-STAT-05/06) and a terminal's glyph changes at most
//! `motion.status_coalesce_hz` times a second (AC-STAT-13).

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui::{App, AppContext as _, IntoElement, ParentElement as _, Render, Styled as _, Transformation, div, radians};
use zookeepr_app::{
    conn::Item,
    icons::Icon,
    ui::{icons::turned, status::Spinner, test_ids::ui_id, theme},
    vm::{status::shown, tabs::TabStatus},
};
use zookeepr_proto::{
    ids::TerminalId,
    model::{AgentStatus, Shown, StatusView, Word},
    msg::{DaemonMsg, Event, EventBody},
};

use super::{assert_no_redraws, focus, glyphs::glyph_ids, token, turning_arcs};
use crate::{
    harness::{
        Scenario, Spec, case,
        fake_core::{real_id, settle},
        ids::Rect,
        render::{Backend, Driver, Shot, new_context},
        scenario::Fixture,
        spec::Rgb,
    },
    tree::root_of,
};

/// Offsets (ms) of the captures: off-period and mid-step ones catch any animation whose period divides a second.
const OFFSETS: [u64; 10] = [0, 62, 125, 250, 333, 500, 750, 1000, 1500, 2000];

/// The margin around a working glyph box that its turning may change: the antialiased rim of the arc, which turns
/// in place on a circle as wide as the box (logical px).
const SWEEP: f32 = 1.0;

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

/// With no events nothing but the working arcs moves, and they need no app timer or redraw (AC-STAT-06's
/// `AppTimers` check: the app arms its timers on the executor, so any other animation would fire one).
fn only_the_spinner_ticks(scenario: &str) {
    let mut d = Scenario::new(scenario).open();
    focus(&mut d);
    assert!(!turning_arcs(&mut d).is_empty(), "{scenario}: no working glyph turns");
    assert_no_redraws(&mut d, scenario);
}

/// The frames at [`OFFSETS`] differ only inside the working glyph boxes, and the only sprites the window turns are
/// arcs in status glyph boxes (a glyph under a popover turns unseen).
fn only_the_spinner_moves(scenario: &str) {
    let mut d = Scenario::new(scenario).open();
    focus(&mut d);
    let first = d.capture();
    let masks = working_boxes(&first);
    assert!(!masks.is_empty(), "{scenario}: no working glyph to move");
    let arcs = turning_arcs(&mut d);
    assert!(!arcs.is_empty(), "{scenario}: no working glyph turns");
    let glyphs: Vec<Rect> = glyph_ids(&first)
        .iter()
        .map(|id| first.bounds_of(id).inset(-SWEEP))
        .collect();
    for arc in &arcs {
        assert!(
            glyphs.iter().any(|g| g.contains(arc)),
            "{scenario}: a turning sprite {arc:?} outside every status glyph box"
        );
    }
    let mut at = 0;
    for &t in &OFFSETS[1..] {
        d.advance(Duration::from_millis(t - at));
        at = t;
        let shot = d.capture();
        if let Some((x, y)) = differs_outside(&first, &shot, &masks) {
            panic!("{scenario}: +{t} ms differs outside the working glyph boxes at device ({x}, {y})");
        }
    }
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

/// s-env-native shows the Ubuntu agents' working glyphs only in the Agents list (no working tab in the strip, no
/// working worktree in Windows' tree): they turn all the same, and only they do.
#[test]
fn ac_stat_05_b_a_glyph_only_the_agents_list_shows_turns() {
    case(
        "ac_stat_05_b_a_glyph_only_the_agents_list_shows_turns",
        Some("AC-STAT-05"),
        "s-env-native",
        "interact",
        || {
            let mut d = Scenario::new("s-env-native").open();
            focus(&mut d);
            let agents = d.capture().bounds_of("panel.agents");
            let arcs = turning_arcs(&mut d);
            assert!(!arcs.is_empty(), "a working glyph in the Agents list turns");
            assert!(
                arcs.iter().all(|a| agents.contains_point(a.center())),
                "the only turning glyphs are the Agents list's {agents:?}: {arcs:?}"
            );
            assert_no_redraws(&mut d, "s-env-native");
        },
    );
}

/// One working arc in the status colour on the background, at a pose the test sets.
struct ArcPose {
    deg: f32,
}

impl Render for ArcPose {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let size = theme::STATUS_GLYPH_BOX;
        let turn = Transformation::rotate(radians(self.deg.to_radians()));
        div().size_full().bg(theme::BG).p(gpui::px(16.0)).child(ui_id(
            div()
                .size(gpui::px(size))
                .child(turned(Icon::Loading, size, theme::WORKING.color, turn)),
            "arc",
        ))
    }
}

/// The arc turns in place: at every pose (each 15°, the poses between the old steps included) its ink stays inside
/// the glyph box and lies on the box's rim, farther than a third of the box from its centre: one ring segment
/// turning about its own centre. (Turned about its ink box instead, the half ring's top passes 3.8 px from the
/// centre and the arc swings around the box.)
#[test]
fn ac_stat_05_c_the_arc_turns_in_place_inside_its_box() {
    case(
        "ac_stat_05_c_the_arc_turns_in_place_inside_its_box",
        Some("AC-STAT-05"),
        "s-spinner-steps",
        "interact",
        || {
            let backend = Backend::selected();
            let (mut cx, missing) = new_context(backend);
            let logical = (46.0, 46.0);
            let notifies = Rc::new(Cell::new(0));
            let mut pose = None;
            let window = Driver::open_view(&mut cx, logical, notifies.clone(), |_, cx| {
                let view = cx.new(|_| ArcPose { deg: 0.0 });
                pose = Some(view.clone());
                view
            });
            let pose = pose.expect("view built");
            let fixture = Fixture {
                id: "arc-pose".into(),
                available: "M3".into(),
                base: None,
                scene: "arc-pose".into(),
                size: Some([logical.0, logical.1]),
                scales: vec![2.0],
                clock: String::new(),
                config: String::new(),
                step: Vec::new(),
            };
            let mut d = Driver::from_parts(cx, window, backend, &fixture, 2.0, logical, missing, notifies);
            let bg = token("bg");
            for k in 0..24 {
                let deg = k as f32 * 15.0;
                d.cx.update(|cx| {
                    pose.update(cx, |p, cx| {
                        p.deg = deg;
                        cx.notify();
                    })
                });
                let shot = d.capture();
                let rect = shot.bounds_of("arc");
                let (bx0, by0, bx1, by1) = shot.device_rect(rect);
                let (x0, y0, x1, y1) = shot.device_rect(rect.inset(-4.0));
                let (cx, cy) = ((bx0 + bx1) as f32 / 2.0, (by0 + by1) as f32 / 2.0);
                let hole = (bx1 - bx0) as f32 / 3.0;
                let image = shot.pixels();
                let mut inked = 0;
                for y in y0..y1 {
                    for x in x0..x1 {
                        if Rgb::from_pixel(image.get_pixel(x, y)).max_channel_delta(bg) <= 24 {
                            continue;
                        }
                        inked += 1;
                        assert!(
                            (bx0..bx1).contains(&x) && (by0..by1).contains(&y),
                            "{deg}°: ink at device ({x}, {y}) outside the glyph box {:?}",
                            (bx0, by0, bx1, by1)
                        );
                        let r = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
                        assert!(
                            r > hole,
                            "{deg}°: ink at device ({x}, {y}) is {r:.1} px from the box centre"
                        );
                    }
                }
                assert!(inked > 0, "{deg}°: no arc drawn");
            }
        },
    );
}

/// Another app's window: activating it takes OS focus from the scenario window.
struct OtherApp;

impl Render for OtherApp {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

/// The working glyph turns now and two seconds later (`what` names the step for the failure).
fn assert_turning(d: &mut Driver, what: &str) {
    for when in ["now", "2 s later"] {
        assert!(
            d.cx.update(|cx| Spinner::turning(cx)),
            "{what}, {when}: the spinner stopped"
        );
        assert!(
            !turning_arcs(d).is_empty(),
            "{what}, {when}: the working glyph stopped turning"
        );
        d.advance(Duration::from_secs(2));
    }
}

/// "It just stopped while testing": c3-main's working glyph keeps turning through a redraw, the palette opening and
/// closing, a switch to another environment and back, a dialog, and the window losing and regaining OS focus.
#[test]
fn ac_stat_05_d_the_spinner_keeps_turning_through_redraws_overlays_switches_and_focus() {
    case(
        "ac_stat_05_d_the_spinner_keeps_turning_through_redraws_overlays_switches_and_focus",
        Some("AC-STAT-05"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            focus(&mut d);
            assert_turning(&mut d, "opened");
            d.cx.update(|cx| cx.refresh_windows());
            assert_turning(&mut d, "a redraw");
            d.keys("ctrl-shift-p");
            assert_turning(&mut d, "palette open");
            d.keys("escape");
            assert_turning(&mut d, "palette closed");
            d.click("rail.env:native");
            settle(&mut d);
            assert_turning(&mut d, "native selected");
            d.click("rail.env:wsl:Ubuntu");
            settle(&mut d);
            assert_turning(&mut d, "back on Ubuntu");
            d.click(&format!("panel.tree.row:{}", real_id("base-c3", "w_login")));
            d.keys("ctrl-shift-w");
            // The close decision waits for the core's `terminal.list`.
            settle(&mut d);
            assert!(d.capture().has_id("dialog.btn:cancel"), "the close dialog is open");
            assert_turning(&mut d, "dialog open");
            d.click("dialog.btn:cancel");
            assert_turning(&mut d, "dialog closed");
            let other = Driver::open_view(&mut d.cx, (200.0, 200.0), Rc::new(Cell::new(0)), |_, cx| {
                cx.new(|_| OtherApp)
            });
            d.cx.update_window(other, |_, window, _| window.activate_window())
                .expect("other window open");
            d.cx.run_until_parked();
            assert!(!d.window_active(), "the other window took focus");
            assert_turning(&mut d, "focus lost");
            focus(&mut d);
            assert_turning(&mut d, "focus regained");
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

/// AC-STAT-13 across a window close: a status held for its terminal's window when the window closes still shows
/// once the window ends, and the glyph keeps following the agent once a window shows the root again. (A question
/// answered within the window kept its blocked glyph for good: the held working waited for a timer of the closed
/// window, and every later status waited behind it.)
#[test]
fn ac_stat_13_a_status_held_when_the_window_closes_still_shows() {
    case(
        "ac_stat_13_a_status_held_when_the_window_closes_still_shows",
        Some("AC-STAT-13"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            focus(&mut d);
            let root = root_of(&mut d);
            let terminal: TerminalId = real_id("base-c3", "t_login_codex").parse().expect("terminal id");
            let glyph = |d: &mut Driver| {
                d.cx.update(|cx| {
                    let root = root.read(cx);
                    let info = root.terminals().iter().find(|t| t.id == terminal);
                    info.and_then(|t| shown(t.status.as_ref(), false))
                })
            };
            let window = Duration::from_millis(300);
            d.advance(window);
            d.deliver(status_event(&terminal, 1, Word::Blocked, Shown::Blocked));
            d.advance(Duration::from_millis(1));
            assert_eq!(glyph(&mut d), Some(TabStatus::Blocked));
            d.deliver(status_event(&terminal, 2, Word::Working, Shown::Working));
            d.advance(Duration::from_millis(1));
            assert_eq!(
                glyph(&mut d),
                Some(TabStatus::Blocked),
                "the answer waits for the window"
            );

            // Closed to the tray before the window ends.
            d.close_window();
            d.cx.update(|cx| root.update(cx, |r, cx| r.detach_window(cx)));
            d.advance(window);
            assert_eq!(
                glyph(&mut d),
                Some(TabStatus::Working),
                "the held status, with no window"
            );

            // A window again: later statuses still show.
            let reopened =
                d.cx.open_window(gpui::size(gpui::px(1280.0), gpui::px(800.0)), |_, _| root.clone())
                    .expect("a new window");
            d.cx.update_window(reopened.into(), |_, window, cx| {
                root.update(cx, |r, cx| r.attach_window(window, cx))
            })
            .expect("attach");
            d.advance(window);
            d.deliver(status_event(&terminal, 3, Word::Blocked, Shown::Blocked));
            d.advance(Duration::from_millis(1));
            d.deliver(status_event(&terminal, 4, Word::Done, Shown::Done));
            d.advance(window);
            assert_eq!(glyph(&mut d), Some(TabStatus::Done), "the agent's latest status");
        },
    );
}
