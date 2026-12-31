//! zookeepr's own notifications in the app (AC-NOTIF-07, AC-NOTIF-25 to 29): who shows and plays what for each choice, when
//! nothing is shown, and the window: how it comes, what a click does, and that nothing is left once it went. What decides is
//! tested in `vm/notices_tests.rs`; from the tray, with a real core, in `tray/notices.rs`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{Entity, Modifiers};
use serde_json::json;
use zookeepr_app::conn::Item;
use zookeepr_app::tray_sys::TrayEvent;
use zookeepr_app::ui::notices::{self, Desk, Notices, NoticesEvent};
use zookeepr_app::ui::root::{RootView, Sounds, Toasts};
use zookeepr_app::vm::attention::{Order, Route, Toast};
use zookeepr_app::vm::display::{Desktop, Display};
use zookeepr_app::vm::notices::{GAP, WIDTH, height};
use zookeepr_proto::msg::{DaemonMsg, Event};

use crate::config::edit;
use crate::harness::fake_core::real_id;
use crate::harness::{case, render::Driver, scenario::Scenario};

/// The desktop the app is on, as the test has it.
struct World {
    free: Arc<AtomicBool>,
    away: Arc<AtomicBool>,
    /// Its displays, and where he is on them.
    displays: Arc<Mutex<Option<Desktop>>>,
    clicked: Arc<Mutex<Vec<u64>>>,
    /// What the desktop was told to show.
    desktop: Rc<RefCell<Vec<Toast>>>,
    heard: Rc<RefCell<usize>>,
    own: Entity<Notices>,
}

fn world(d: &mut Driver) -> World {
    let (free, away) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(false)));
    let clicked: Arc<Mutex<Vec<u64>>> = Arc::default();
    let displays: Arc<Mutex<Option<Desktop>>> = Arc::default();
    let desktop: Rc<RefCell<Vec<Toast>>> = Rc::default();
    let heard: Rc<RefCell<usize>> = Rc::default();
    let desk = {
        let (free, away, clicked, displays) = (free.clone(), away.clone(), clicked.clone(), displays.clone());
        Desk {
            free: Arc::new(move || free.load(Ordering::SeqCst)),
            away: Arc::new(move || away.load(Ordering::SeqCst)),
            desktop: Arc::new(move || displays.lock().expect("the displays").clone()),
            click: Arc::new(move |event| {
                if let TrayEvent::Toast(id) = event {
                    clicked.lock().expect("the clicks").push(id);
                }
            }),
        }
    };
    let (shown, played) = (desktop.clone(), heard.clone());
    let own = d.cx.update(|cx| {
        let platform = move |order| {
            if let Order::Show(toast) = order {
                shown.borrow_mut().push(*toast);
            }
        };
        Toasts::install(cx, Route::FdoAppIcon, Box::new(platform));
        Sounds::install(cx, Box::new(move |_| *played.borrow_mut() += 1));
        notices::install(cx, desk);
        let own = notices::get(cx).expect("just installed");
        // As the app's owner does.
        cx.subscribe(&own, |own, event, cx| match event {
            NoticesEvent::Open => own.update(cx, |own, cx| own.open(cx)),
            NoticesEvent::NoWindow => {}
        })
        .detach();
        own
    });
    World {
        free,
        away,
        displays,
        clicked,
        desktop,
        heard,
        own,
    }
}

impl World {
    /// How many zookeepr itself shows, the desktop was told to, and were heard since the last call.
    fn since(&self, d: &mut Driver) -> (usize, usize, usize) {
        d.cx.run_until_parked();
        let own = d.cx.update(|cx| self.own.read(cx).stack().notices().len());
        let desktop = std::mem::take(&mut *self.desktop.borrow_mut()).len();
        (own, desktop, std::mem::take(&mut *self.heard.borrow_mut()))
    }

    /// A driver over the notifications' window.
    fn look<R>(&self, d: &mut Driver, at: impl FnOnce(&mut Driver) -> R) -> R {
        d.cx.run_until_parked();
        let window = d.cx.update(|cx| self.own.read(cx).window()).expect("a window");
        // The test window takes a new size when it is told of its scale.
        d.cx.simulate_window_scale_factor_change(window, d.scale);
        let size = d.cx.update_window(window, |_, window, _| window.viewport_size());
        let size = size.expect("it is open");
        let main = std::mem::replace(&mut d.window, window);
        let logical = std::mem::replace(&mut d.logical, (f32::from(size.width), f32::from(size.height)));
        let seen = at(d);
        (d.window, d.logical) = (main, logical);
        seen
    }

    fn runs(&self, d: &mut Driver) -> bool {
        d.cx.update(|cx| self.own.read(cx).runs())
    }
}

fn send(d: &mut Driver, event: serde_json::Value) {
    let event: Event = serde_json::from_value(event).expect("an event");
    d.deliver(Item::Msg(DaemonMsg::Event(event)));
}

/// A program in the tab `tab` (fixture id) says `body` by `notify`.
fn say(d: &mut Driver, tab: &str, body: &str) {
    let tab = real_id("base-c3", tab);
    send(d, json!({"seq": 90_000, "ev": "notify", "terminal": tab, "body": body}));
}

/// The core says that the agent in the tab `tab` asks for the user.
fn asks(d: &mut Driver, tab: &str, reason: &str) {
    send(
        d,
        json!({"seq": 90_000, "ev": "attention", "terminal": tab, "reason": reason}),
    );
}

fn seconds(d: &mut Driver, s: u64) {
    d.advance(Duration::from_secs(s));
}

/// AC-NOTIF-07: the table of the four choices. Each change of the file counts for the next one.
#[test]
fn each_choice_shows_and_plays_what_it_says() {
    case(
        "each_choice_shows_and_plays_what_it_says",
        Some("AC-NOTIF-07"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let w = world(&mut d);
            for (show, told) in [
                ("", (1, 0, 1)),
                ("show = \"system\"", (0, 1, 0)),
                ("show = \"sound\"", (0, 0, 1)),
                ("show = \"off\"", (0, 0, 0)),
                ("os_toasts = false", (0, 0, 0)),
                ("os_toasts = true", (1, 0, 1)),
                ("show = \"zookeepr\"", (1, 0, 1)),
            ] {
                edit(&mut d, &format!("[notify]\n{show}\n"));
                say(&mut d, "t_herdr_omp", "tests passed");
                if show == "show = \"system\"" {
                    assert!(!w.desktop.borrow()[0].silent, "the system makes its own sound");
                }
                assert_eq!(w.since(&mut d), told, "{show}");
                // Its time is over, and that of the limit for one tab.
                seconds(&mut d, 9);
                assert_eq!(w.since(&mut d), (0, 0, 0), "{show}");
            }
            // A switched off event is neither shown nor heard, whoever shows them.
            for show in ["zookeepr", "system", "sound"] {
                edit(&mut d, &format!("[notify]\nshow = \"{show}\"\ncommands = false\n"));
                let ended = json!({"seq": 90_000, "ev": "command_ended", "terminal": "t_x", "ms": 60_000, "code": 0});
                send(&mut d, ended);
                assert_eq!(w.since(&mut d), (0, 0, 0), "{show}");
            }
        },
    );
}

/// AC-NOTIF-29: in a game, a presentation or do not disturb nothing comes, then or later.
#[test]
fn nothing_is_shown_while_he_is_not_to_be_disturbed() {
    case(
        "nothing_is_shown_while_he_is_not_to_be_disturbed",
        Some("AC-NOTIF-29"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let w = world(&mut d);
            w.free.store(false, Ordering::SeqCst);
            say(&mut d, "t_herdr_omp", "tests passed");
            assert_eq!(w.since(&mut d).0, 0);
            assert!(!w.runs(&mut d));
            w.free.store(true, Ordering::SeqCst);
            seconds(&mut d, 10);
            assert_eq!(w.since(&mut d).0, 0, "not later");
        },
    );
}

/// AC-NOTIF-26: an agent that goes on within the second is not told of, one that still asks is, once.
#[test]
fn only_an_agent_that_still_asks_is_told_of() {
    case(
        "only_an_agent_that_still_asks_is_told_of",
        Some("AC-NOTIF-26"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let w = world(&mut d);
            // This one is blocked, that one works.
            let (blocked, works) = (
                real_id("base-c3", "t_update_ui_plan"),
                real_id("base-c3", "t_herdr_omp"),
            );
            asks(&mut d, &blocked, "blocked");
            asks(&mut d, &works, "blocked");
            assert_eq!(w.since(&mut d), (0, 0, 0), "not at once");
            seconds(&mut d, 1);
            assert_eq!(w.since(&mut d), (1, 0, 1));
            let of =
                d.cx.update(|cx| w.own.read(cx).stack().notices()[0].toast.terminal.clone());
            assert_eq!(of, Some(blocked.clone()));
            // Two that come one after the other each have their own second.
            seconds(&mut d, 9);
            assert_eq!(w.since(&mut d), (0, 0, 0));
            let idle = real_id("base-c3", "t_dot_pi");
            asks(&mut d, &blocked, "blocked");
            d.advance(Duration::from_millis(400));
            asks(&mut d, &idle, "unknown");
            d.advance(Duration::from_millis(600));
            assert_eq!(w.since(&mut d).0, 1);
            d.advance(Duration::from_millis(399));
            assert_eq!(w.since(&mut d).0, 1);
            d.advance(Duration::from_millis(1));
            assert_eq!(w.since(&mut d).0, 2);
        },
    );
}

/// AC-NOTIF-19, AC-NOTIF-26: an agent that paused for a moment and then waits for good is told of, though the core is silent about
/// the second time: it raises one event in 5 s.
#[test]
fn a_short_wait_does_not_hide_the_long_one() {
    case(
        "a_short_wait_does_not_hide_the_long_one",
        Some("AC-NOTIF-19"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let w = world(&mut d);
            let tab = real_id("base-c3", "t_herdr_omp");
            let says = |d: &mut Driver, word: &str| {
                let view = json!({"word": word, "app": "omp", "seq": 9, "state": word});
                send(
                    d,
                    json!({"seq": 90_000, "ev": "status", "terminal": tab, "status": view}),
                );
            };
            says(&mut d, "blocked");
            asks(&mut d, &tab, "blocked");
            d.advance(Duration::from_millis(300));
            says(&mut d, "working");
            d.advance(Duration::from_millis(2_700));
            says(&mut d, "blocked");
            assert_eq!(w.since(&mut d), (0, 0, 0));
            seconds(&mut d, 1);
            assert_eq!(w.since(&mut d), (1, 0, 1));
            seconds(&mut d, 20);
            assert_eq!(w.since(&mut d), (0, 0, 0), "once");
        },
    );
}

/// AC-NOTIF-27, AC-NOTIF-28: one window, as large as what stands in it; the cross takes one away and opens nothing, the time
/// stands still under the pointer, and with the last one the window, its view and its clock are gone.
#[test]
fn the_window_comes_with_the_first_and_goes_with_the_last() {
    case(
        "the_window_comes_with_the_first_and_goes_with_the_last",
        Some("AC-NOTIF-28"),
        "c3-main",
        "interact, layout",
        || {
            let mut d = Scenario::new("c3-main").open();
            let w = world(&mut d);
            assert_eq!((d.window_count(), w.runs(&mut d)), (1, false));
            let long = "All 1166 tests passed, which took a while, and this sentence goes on for so long that nobody \
                        would read all of it in a corner of the screen, whatever else it has to say to him.";
            for (tab, body) in [
                ("t_update_ui_plan", "x"),
                ("t_herdr_omp", ""),
                ("t_login_codex", "short"),
                ("t_nvim", long),
            ] {
                say(&mut d, tab, body);
            }
            d.cx.run_until_parked();
            assert_eq!(d.window_count(), 2);
            let of = |lines| height(lines, true);
            let size = w.look(&mut d, |d| {
                let shot = d.layout();
                assert!(!shot.has_id("notice:1"), "the oldest made room");
                let boxes = [2, 3, 4].map(|id| shot.bounds_of(&format!("notice:{id}")));
                assert_eq!(boxes.map(|b| b.h), [of(0), of(1), of(2)]);
                assert!(
                    boxes[0].y < boxes[1].y && boxes[1].y < boxes[2].y,
                    "the newest is lowest"
                );
                assert_eq!(boxes[0].y, 0.0);
                assert_eq!(boxes[2].bottom(), d.logical.1);
                // It says what two lines hold.
                let says =
                    |d: &mut Driver, text: &str| d.text_dump().raw_lines().iter().any(|line| line.contains(text));
                assert!(says(d, "All 1166 tests passed") && !says(d, "to say to him"));
                d.click("notice.close:3");
                d.logical
            });
            assert_eq!(size, (WIDTH, of(0) + of(1) + of(2) + 2.0 * GAP));
            assert_eq!(w.clicked.lock().expect("the clicks").len(), 0);
            w.look(&mut d, |d| {
                assert_eq!(d.logical.1, of(0) + of(2) + GAP);
                d.hover("notice:4");
            });
            seconds(&mut d, 60);
            assert_eq!(w.since(&mut d).0, 2, "the pointer is on one");
            w.look(&mut d, |d| {
                let window = d.window;
                let away = gpui::MouseExitEvent {
                    position: Default::default(),
                    pressed_button: None,
                    modifiers: Modifiers::default(),
                };
                d.cx.update_window(window, |_, window, cx| {
                    window.dispatch_event(gpui::PlatformInput::MouseExited(away), cx);
                })
                .expect("it is open");
            });
            seconds(&mut d, 8);
            assert_eq!(w.since(&mut d).0, 0);
            assert_eq!((d.window_count(), w.runs(&mut d)), (1, false));
        },
    );
}

/// AC-NOTIF-27: each new one comes on the display he works on then, at that display's scale, and those that stand go there with
/// it; without a new one nothing moves.
#[test]
fn a_new_one_brings_the_others_to_where_he_works() {
    case(
        "a_new_one_brings_the_others_to_where_he_works",
        Some("AC-NOTIF-27"),
        "c3-main",
        "interact, layout",
        || {
            let mut d = Scenario::new("c3-main").open();
            let w = world(&mut d);
            // GPUI's test display is 1920 px wide: the left one has 100 %, the primary one 150 %.
            let (left, right) = (([-1_920, 0, 0, 1_080], 1_920), ([0, 0, 2_880, 1_620], 2_880));
            let works = |w: &World, on: [i32; 4]| {
                let display = |id, (bounds, whole): ([i32; 4], i32)| Display {
                    id,
                    bounds,
                    work: [bounds[0], bounds[1], bounds[2], bounds[3] - 48],
                    primary: id == 8,
                    whole,
                };
                *w.displays.lock().expect("the displays") = Some(Desktop {
                    displays: vec![display(7, left), display(8, right)],
                    front: None,
                    pointer: Some((on[0] + 5, on[1] + 5)),
                });
            };
            let corner = |d: &mut Driver, w: &World| {
                d.cx.run_until_parked();
                let window = d.cx.update(|cx| w.own.read(cx).window()).expect("a window");
                let at = d.cx.update_window(window, |_, window, _| window.bounds());
                let end = at.expect("it is open").bottom_right();
                (window, f32::from(end.x), f32::from(end.y))
            };
            works(&w, left.0);
            say(&mut d, "t_update_ui_plan", "one");
            let first = corner(&mut d, &w);
            assert_eq!((first.1, first.2), (-16.0, 1_080.0 - 48.0 - 16.0));

            works(&w, right.0);
            seconds(&mut d, 1);
            assert_eq!(corner(&mut d, &w), first, "nothing new came");
            say(&mut d, "t_herdr_omp", "two");
            let second = corner(&mut d, &w);
            assert_eq!((second.1, second.2), (1_920.0 - 16.0, (1_620.0 - 48.0) / 1.5 - 16.0));
            assert_ne!(second.0, first.0);
            assert_eq!(d.window_count(), 2, "the old one is gone");
            assert_eq!(w.since(&mut d).0, 2);
            w.look(&mut d, |d| {
                let shot = d.layout();
                assert!(shot.has_id("notice:1") && shot.has_id("notice:2"));
            });

            say(&mut d, "t_login_codex", "three");
            assert_eq!(corner(&mut d, &w).0, second.0, "the same display, the same window");
            works(&w, left.0);
            w.look(&mut d, |d| {
                d.click("notice.close:3");
            });
            assert_eq!(corner(&mut d, &w).0, second.0, "one that goes moves nothing");
        },
    );
}

/// AC-NOTIF-28: while nobody is there the time does not start.
#[test]
fn it_waits_until_he_is_back() {
    case(
        "it_waits_until_he_is_back",
        Some("AC-NOTIF-28"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let w = world(&mut d);
            w.away.store(true, Ordering::SeqCst);
            say(&mut d, "t_herdr_omp", "tests passed");
            for _ in 0..70 {
                seconds(&mut d, 1);
            }
            assert_eq!(w.since(&mut d).0, 1);
            w.look(&mut d, |d| assert!(d.text_dump().has("1m"), "when it came"));
            w.away.store(false, Ordering::SeqCst);
            seconds(&mut d, 1);
            seconds(&mut d, 7);
            assert_eq!(w.since(&mut d).0, 1);
            seconds(&mut d, 1);
            assert_eq!((w.since(&mut d).0, w.runs(&mut d)), (0, false));
        },
    );
}

/// The system takes the notifications' window, as a compositor does with the display it stood on.
fn take_window(d: &mut Driver, w: &World) {
    d.cx.run_until_parked();
    let window = d.cx.update(|cx| w.own.read(cx).window()).expect("a window");
    d.cx.update_window(window, |_, window, _| window.remove_window())
        .expect("it is open");
    d.cx.run_until_parked();
}

/// AC-NOTIF-28: a window the system took comes back with all that stood in it, whether he was away or pointed at one, and
/// their time goes on only then. Where no window lasts, the desktop shows them, and the next one is tried anew.
#[test]
fn a_window_that_was_taken_comes_back() {
    case(
        "a_window_that_was_taken_comes_back",
        Some("AC-NOTIF-28"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let w = world(&mut d);
            w.away.store(true, Ordering::SeqCst);
            say(&mut d, "t_update_ui_plan", "one");
            seconds(&mut d, 60);
            take_window(&mut d, &w);
            say(&mut d, "t_herdr_omp", "two");
            assert_eq!((d.window_count(), w.since(&mut d).0), (1, 2), "not at once");
            seconds(&mut d, 1);
            assert_eq!((d.window_count(), w.since(&mut d).0), (2, 2));
            w.away.store(false, Ordering::SeqCst);
            seconds(&mut d, 1);
            w.look(&mut d, |d| {
                d.hover("notice:1");
            });
            seconds(&mut d, 60);
            take_window(&mut d, &w);
            seconds(&mut d, 1);
            assert_eq!(d.window_count(), 2, "with the pointer on it");
            seconds(&mut d, 8);
            assert_eq!((w.since(&mut d).0, w.runs(&mut d)), (0, false), "their time goes on");
            assert_eq!(w.desktop.borrow().len(), 0);

            say(&mut d, "t_login_codex", "three");
            for _ in 0..3 {
                take_window(&mut d, &w);
                seconds(&mut d, 1);
            }
            assert_eq!((w.since(&mut d).0, w.runs(&mut d)), (0, false));
            say(&mut d, "t_nvim", "four");
            assert_eq!((d.window_count(), w.since(&mut d).0), (2, 1));
        },
    );
}

/// AC-NOTIF-28: only windows that were taken one after the other count: one that went with its last notification begins anew.
#[test]
fn a_window_that_went_by_itself_is_none_that_was_taken() {
    case(
        "a_window_that_went_by_itself_is_none_that_was_taken",
        Some("AC-NOTIF-28"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let w = world(&mut d);
            for tab in ["t_update_ui_plan", "t_herdr_omp", "t_login_codex", "t_nvim"] {
                say(&mut d, tab, "one");
                take_window(&mut d, &w);
                seconds(&mut d, 1);
                assert_eq!((d.window_count(), w.since(&mut d)), (2, (1, 0, 1)), "{tab}");
                seconds(&mut d, 8);
                assert!(!w.runs(&mut d));
            }
        },
    );
}

/// AC-NOTIF-07: where no window comes the desktop shows those that stood, and one that was still asked about is not lost.
#[test]
fn one_that_is_asked_about_outlives_the_window() {
    case(
        "one_that_is_asked_about_outlives_the_window",
        Some("AC-NOTIF-07"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let w = world(&mut d);
            say(&mut d, "t_update_ui_plan", "one");
            d.cx.run_until_parked();
            d.cx.update(|cx| {
                w.own.update(cx, |own, cx| {
                    let mut second = own.stack().notices()[0].toast.clone();
                    second.id += 1;
                    own.show(second, cx);
                    own.give_up(cx);
                })
            });
            let (own, desktop, _) = w.since(&mut d);
            assert_eq!((own, desktop), (1, 1));
        },
    );
}

/// AC-NOTIF-28: the time of the others goes on when one is taken back.
#[test]
fn one_that_is_taken_back_leaves_the_time_of_the_others() {
    case(
        "one_that_is_taken_back_leaves_the_time_of_the_others",
        Some("AC-NOTIF-28"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let w = world(&mut d);
            say(&mut d, "t_update_ui_plan", "one");
            seconds(&mut d, 1);
            say(&mut d, "t_herdr_omp", "two");
            seconds(&mut d, 6);
            d.cx.update(|cx| {
                w.own.update(cx, |own, cx| {
                    let first = own.stack().notices()[0].toast.id;
                    own.take(&[first], cx);
                })
            });
            seconds(&mut d, 1);
            assert_eq!(w.since(&mut d).0, 1);
            seconds(&mut d, 1);
            assert_eq!(w.since(&mut d).0, 0, "8 s after it came");
        },
    );
}

/// AC-NOTIF-27: when displays change, those that stand are placed anew without a new one, unless theirs is as it was.
#[test]
fn they_leave_a_display_that_is_gone() {
    case(
        "they_leave_a_display_that_is_gone",
        Some("AC-NOTIF-27"),
        "c3-main",
        "interact, layout",
        || {
            let mut d = Scenario::new("c3-main").open();
            let w = world(&mut d);
            let display = |id, left| Display {
                id,
                bounds: [left, 0, left + 1_920, 1_080],
                work: [left, 0, left + 1_920, 1_032],
                primary: left == 0,
                whole: 1_920,
            };
            let set = |d: &mut Driver, displays: Vec<Display>, x: i32| {
                *w.displays.lock().expect("the displays") = Some(Desktop {
                    displays,
                    front: None,
                    pointer: Some((x, 5)),
                });
                d.cx.update(|cx| w.own.update(cx, |own, cx| own.displays_changed(cx)));
                seconds(d, 1);
            };
            let ends = |d: &mut Driver| {
                let window = d.cx.update(|cx| w.own.read(cx).window()).expect("a window");
                let at = d.cx.update_window(window, |_, window, _| window.bounds());
                (window, f32::from(at.expect("it is open").right()))
            };
            set(&mut d, vec![display(7, -1_920), display(8, 0)], -5);
            say(&mut d, "t_herdr_omp", "one");
            d.cx.run_until_parked();
            let first = ends(&mut d);
            assert_eq!(first.1, -16.0);
            set(&mut d, vec![display(7, -1_920), display(8, 0), display(9, 1_920)], 5);
            assert_eq!(ends(&mut d), first, "its display is as it was");
            set(&mut d, vec![display(8, 0)], 5);
            assert_eq!(ends(&mut d).1, 1_904.0);
            assert_eq!((d.window_count(), w.since(&mut d).0), (2, 1));
        },
    );
}

/// AC-NOTIF-28 (D15): while one waits for him nothing is drawn but its new age, and one that was taken back before its window
/// came leaves none, and says so.
#[test]
fn one_that_waits_is_drawn_only_with_its_age() {
    case(
        "one_that_waits_is_drawn_only_with_its_age",
        Some("AC-NOTIF-28"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let w = world(&mut d);
            w.away.store(true, Ordering::SeqCst);
            say(&mut d, "t_herdr_omp", "one");
            d.cx.run_until_parked();
            let (drawn, none) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
            d.cx.update(|cx| {
                let (drawn, none) = (drawn.clone(), none.clone());
                cx.observe(&w.own, move |_, _| drawn.set(drawn.get() + 1)).detach();
                cx.subscribe(&w.own, move |_, event, _| {
                    if matches!(event, NoticesEvent::NoWindow) {
                        none.set(none.get() + 1);
                    }
                })
                .detach();
            });
            for _ in 0..50 {
                seconds(&mut d, 1);
            }
            assert_eq!(drawn.get(), 0);
            for _ in 0..20 {
                seconds(&mut d, 1);
            }
            assert_eq!(drawn.get(), 1, "a minute old");
            d.cx.update(|cx| {
                w.own.update(cx, |own, cx| {
                    own.clear(cx);
                    own.open(cx);
                })
            });
            d.cx.run_until_parked();
            assert_eq!((none.get(), w.runs(&mut d)), (1, false));
        },
    );
}

/// AC-NOTIF-09, AC-NOTIF-22: a click tells which one, which leads to its tab; a look at the tab takes the notification along.
#[test]
fn a_click_opens_the_tab_and_a_look_takes_it_back() {
    case(
        "a_click_opens_the_tab_and_a_look_takes_it_back",
        Some("AC-NOTIF-09"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let w = world(&mut d);
            let tab = real_id("base-c3", "t_herdr_omp");
            let root = crate::tree::root_of(&mut d);
            let active = |d: &mut Driver, root: &Entity<RootView>| {
                d.cx.update(|cx| root.read(cx).active_tab().map(str::to_owned))
            };
            assert_ne!(active(&mut d, &root).as_ref(), Some(&tab));
            say(&mut d, "t_herdr_omp", "tests passed");
            w.look(&mut d, |d| {
                d.click("notice:1");
            });
            assert_eq!(*w.clicked.lock().expect("the clicks"), [1]);
            assert_eq!(w.since(&mut d).0, 0, "it goes with the click");
            let window = d.window;
            d.cx.update_window(window, |_, window, cx| {
                root.update(cx, |root, cx| root.open_toast(1, window, cx))
            })
            .expect("the window");
            d.cx.run_until_parked();
            assert_eq!(active(&mut d, &root), Some(tab));

            say(&mut d, "t_update_ui_plan", "look here");
            assert_eq!(w.since(&mut d).0, 1);
            crate::stat::focus(&mut d);
            d.cx.update_window(window, |_, window, cx| {
                root.update(cx, |root, cx| root.open_toast(2, window, cx))
            })
            .expect("the window");
            d.frame();
            assert_eq!((w.since(&mut d).0, w.runs(&mut d)), (0, false));
        },
    );
}

#[test]
fn golden_s_notices() {
    case("golden_s_notices", Some("AC-NOTIF-27"), "s-notices", "golden", || {
        Scenario::new("s-notices").render().golden();
    });
}
