//! The update notice on the app root (D55; AC-RAIL-24, AC-STATE-27): the rail's button and the card, over jobs the test
//! answers (the real ones are `E2E-36`'s).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zookeepr_app::ui::root::UpdateJobs;
use zookeepr_app::vm::rail::Stop;
use zookeepr_app::vm::update::COMMAND;
use zookeepr_proto::release::{Answer, Release, Version};

use crate::config::edit;
use crate::harness::{Scenario, Spec, case, render::Driver};
use crate::stat::{status, token};
use crate::state::copy;
use crate::tree::root_of;

const RUNNING: &str = "0.1.0-alpha.3";
const NEWER: &str = "0.1.0-alpha.4";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// What the jobs answer, and how often the check ran.
#[derive(Clone)]
pub(crate) struct Script {
    answer: Arc<Mutex<Result<Answer, String>>>,
    fetch: Arc<Mutex<Result<(), String>>>,
    checks: Arc<AtomicUsize>,
}

fn release(version: &str) -> Release {
    Release {
        version: Version::parse(version).expect("a version"),
        in_short: vec!["Tabs keep their order.".into(), "It starts faster.".into()],
    }
}

/// The root of `s-update` with [`watch`].
fn notice(answer: Answer, seen: Option<&str>, replaceable: bool) -> (Driver, Script) {
    let mut d = Scenario::new("s-update").open();
    let script = watch(&mut d, answer, seen, replaceable);
    (d, script)
}

/// Makes `d`'s root a version-[`RUNNING`] app whose check answers `answer`, and waits until it did.
pub(crate) fn watch(d: &mut Driver, answer: Answer, seen: Option<&str>, replaceable: bool) -> Script {
    let script = Script {
        answer: Arc::new(Mutex::new(Ok(answer))),
        fetch: Arc::new(Mutex::new(Err("no space left".into()))),
        checks: Arc::default(),
    };
    let (check, fetch) = (script.clone(), script.clone());
    let jobs = UpdateJobs {
        check: Arc::new(move |()| {
            let answer = check.answer.lock().expect("answer").clone();
            check.checks.fetch_add(1, Ordering::SeqCst);
            answer
        }),
        fetch: Arc::new(move |_| fetch.fetch.lock().expect("fetch").clone()),
        install: Arc::new(|()| Err("not in this test".into())),
    };
    let root = root_of(d);
    d.cx.update(|cx| {
        root.update(cx, |root, cx| {
            if let Some(seen) = seen {
                root.remember_seen_version(seen);
            }
            root.start_updates(Version::parse(RUNNING).expect("a version"), replaceable, None, jobs, cx);
        })
    });
    until(d, "the first check", |_| script.checks.load(Ordering::SeqCst) == 1);
    script
}

pub(crate) fn offer() -> Answer {
    Answer {
        newer: Some(release(NEWER)),
        running: None,
    }
}

/// Draws frames until `done`: the jobs answer from their own threads.
fn until(d: &mut Driver, what: &str, mut done: impl FnMut(&mut Driver) -> bool) {
    let start = Instant::now();
    loop {
        d.frame();
        if done(d) {
            return;
        }
        assert!(
            start.elapsed() < zookeepr_testkit::PATIENCE,
            "timed out waiting for {what}"
        );
        std::thread::sleep(zookeepr_testkit::POLL);
    }
}

fn card_open(d: &mut Driver) -> bool {
    let root = root_of(d);
    d.cx.update(|cx| root.read(cx).update_card().is_some())
}

fn note(d: &mut Driver) -> Option<String> {
    let root = root_of(d);
    d.cx.update(|cx| root.read(cx).update_card()?.read(cx).card().note.clone())
}

fn rail_focus(d: &mut Driver) -> Option<Stop> {
    let root = root_of(d);
    d.cx.update_window(d.window, |_, window, cx| root.read(cx).rail_focus(window, cx))
        .expect("window open")
}

fn card_focused(d: &mut Driver) -> bool {
    let root = root_of(d);
    d.cx.update_window(d.window, |_, window, cx| {
        root.read(cx)
            .update_card()
            .is_some_and(|card| card.read(cx).focused(window))
    })
    .expect("window open")
}

fn metric(table: &str, key: &str) -> f32 {
    let value = &Spec::get().raw["metrics"][table][key];
    value
        .as_integer()
        .map(|v| v as f32)
        .unwrap_or_else(|| panic!("{table}.{key}"))
}

fn action(at: usize) -> String {
    Spec::get().raw["copy"]["update_actions"][at]
        .as_str()
        .expect("an action")
        .to_owned()
}

#[test]
fn ac_rail_24_the_update_button_shows_while_there_is_a_newer_release() {
    case(
        "ac_rail_24_the_update_button_shows_while_there_is_a_newer_release",
        Some("AC-RAIL-24"),
        "s-update",
        "layout, probe, interact",
        || {
            let (mut d, script) = notice(Answer::default(), None, true);
            let shot = d.capture();
            assert!(!shot.has_id("rail.update"), "no release, no button");
            let before = shot.bounds_of("rail.usage:claude");
            // The next day finds one; nothing asks in between.
            *script.answer.lock().expect("answer") = Ok(offer());
            d.advance(DAY - Duration::from_secs(1));
            assert_eq!(script.checks.load(Ordering::SeqCst), 1, "asked before the day was over");
            d.advance(Duration::from_secs(1));
            until(&mut d, "the button", |d| d.capture().has_id("rail.update"));
            assert_eq!(script.checks.load(Ordering::SeqCst), 2);
            assert!(!card_open(&mut d), "nothing opens on its own");
            let shot = d.capture();
            let (button, config) = (shot.bounds_of("rail.update"), shot.bounds_of("rail.config"));
            let size = metric("rail", "button");
            let tol = shot.layout_tolerance();
            for (what, got, want) in [
                ("width", button.w, size),
                ("height", button.h, size),
                ("left", button.x, config.x),
                ("gap to the settings", config.y - button.bottom(), metric("rail", "gap")),
                (
                    "usage moves up",
                    before.y - shot.bounds_of("rail.usage:claude").y,
                    size + metric("rail", "gap"),
                ),
            ] {
                assert!((got - want).abs() <= tol, "{what}: {got} != {want}");
            }
            // A check that fails later keeps it.
            *script.answer.lock().expect("answer") = Err("offline".into());
            d.advance(DAY);
            until(&mut d, "the third check", |_| script.checks.load(Ordering::SeqCst) == 3);
            assert!(d.capture().has_id("rail.update"));
            d.hover("rail.update");
            d.advance(Duration::from_millis(600));
            let title = copy("update_title").replace("{version}", NEWER);
            assert!(d.text_dump().has(&title), "the tooltip");
        },
    );
}

/// AC-PKG-30: the check turned off and on again while one runs starts another; the answer of the first, which comes last,
/// takes nothing back.
#[test]
fn ac_rail_24_only_the_latest_checks_answer_counts() {
    case(
        "ac_rail_24_only_the_latest_checks_answer_counts",
        Some("AC-RAIL-24"),
        "s-update",
        "interact",
        || {
            let mut d = Scenario::new("s-update").open();
            // The nth check waits for the nth answer.
            let (answers, waiting): (Vec<_>, Vec<_>) = (0..2).map(|_| std::sync::mpsc::channel::<Answer>()).unzip();
            let waiting = Mutex::new(waiting.into_iter());
            let started = Arc::new(AtomicUsize::new(0));
            let count = started.clone();
            let check: Arc<dyn Fn(()) -> Result<Answer, String> + Send + Sync> = Arc::new(move |()| {
                let answer = waiting.lock().expect("checks").next().ok_or("a third check")?;
                count.fetch_add(1, Ordering::SeqCst);
                answer.recv().map_err(|e| e.to_string())
            });
            let jobs = UpdateJobs {
                check: check.clone(),
                fetch: Arc::new(|_| Err("not in this test".into())),
                install: Arc::new(|()| Err("not in this test".into())),
            };
            let root = root_of(&mut d);
            d.cx.update(|cx| {
                root.update(cx, |root, cx| {
                    root.start_updates(Version::parse(RUNNING).expect("a version"), true, None, jobs, cx)
                })
            });
            for (text, checks) in [
                ("[app]\ncheck_updates = false\n", 1),
                ("[app]\ncheck_updates = true\n", 2),
            ] {
                edit(&mut d, text);
                until(&mut d, text, |_| started.load(Ordering::SeqCst) == checks);
            }
            answers[1].send(offer()).expect("a check waits");
            until(&mut d, "the button", |d| d.capture().has_id("rail.update"));
            answers[0].send(Answer::default()).expect("a check waits");
            // A thread holds the job until it told the root, beside this test and the root itself.
            until(&mut d, "the first check's end", |_| Arc::strong_count(&check) == 2);
            d.cx.run_until_parked();
            assert!(d.capture().has_id("rail.update"), "an old answer took the release back");
        },
    );
}

#[test]
fn ac_state_27_the_card_offers_the_release_and_says_why_an_update_failed() {
    case(
        "ac_state_27_the_card_offers_the_release_and_says_why_an_update_failed",
        Some("AC-STATE-27"),
        "s-update",
        "layout, probe, interact",
        || {
            let (mut d, script) = notice(offer(), None, true);
            until(&mut d, "the button", |d| d.capture().has_id("rail.update"));
            d.click("rail.update");
            let shot = d.capture();
            let (card, button) = (shot.bounds_of("update.card"), shot.bounds_of("rail.update"));
            let tol = shot.layout_tolerance();
            let left = metric("rail", "width") + 1.0 + metric("rail", "popover_gap");
            for (what, got, want) in [
                ("width", card.w, metric("popover", "usage_width")),
                ("left", card.x, left),
                ("bottom", card.bottom(), button.bottom()),
            ] {
                assert!((got - want).abs() <= tol, "{what}: {got} != {want}");
            }
            shot.probe_px((button.x + 5.0, button.y + 5.0), token("fill_selected"));
            let text = d.text_dump();
            for line in [
                copy("update_title").replace("{version}", NEWER),
                "Tabs keep their order.".to_owned(),
                "It starts faster.".to_owned(),
                copy("update_keeps_running"),
                action(0),
            ] {
                assert!(text.has(&line), "{line:?} is not painted: {:?}", text.strings());
            }
            // Keyboard: the button has the focus, Escape gives it back to the rail, Enter opens and runs it.
            assert!(card_focused(&mut d));
            d.keys("escape");
            assert!(!card_open(&mut d));
            assert_eq!(rail_focus(&mut d), Some(Stop::Update));
            d.keys("enter");
            assert!(card_open(&mut d) && card_focused(&mut d));
            d.keys("enter");
            let failed = copy("update_failed").replace("{why}", "no space left");
            until(&mut d, "the failure", |d| note(d).as_deref() == Some(failed.as_str()));
            let shot = d.capture();
            let ink = crate::stat::peak(&shot, shot.bounds_of("update.note"), token("bg"));
            let tol = Spec::get().limits.text_fit_residual;
            assert!(ink.max_channel_delta(status("error")) <= tol, "the note's ink: {ink}");
            assert!(shot.has_id("update.action"), "it can be tried again");
            // Closed by a press outside; a failure while it is closed opens it, without taking the focus.
            d.click("term");
            assert!(!card_open(&mut d));
            *script.fetch.lock().expect("fetch") = Err("still no space".into());
            d.click("rail.update");
            d.click("update.action");
            until(&mut d, "the second failure", |d| {
                note(d).is_some_and(|note| note.contains("still no space"))
            });
            // The button closes what it opened.
            d.click("rail.update");
            assert!(!card_open(&mut d));
        },
    );
}

#[test]
fn ac_state_27_an_installation_of_someone_else_gets_the_command() {
    case(
        "ac_state_27_an_installation_of_someone_else_gets_the_command",
        Some("AC-STATE-27"),
        "s-update",
        "interact",
        || {
            let (mut d, _) = notice(offer(), None, false);
            until(&mut d, "the button", |d| d.capture().has_id("rail.update"));
            d.click("rail.update");
            assert_eq!(note(&mut d), Some(copy("update_by_hand")));
            let text = d.text_dump();
            assert!(text.has(&action(1)) && !text.has(&action(0)), "{:?}", text.strings());
            d.click("update.action");
            d.frame();
            let copied = d.cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
            assert_eq!(copied.as_deref(), Some(COMMAND));
        },
    );
}

#[test]
fn ac_state_27_news_open_once_without_taking_the_focus() {
    case(
        "ac_state_27_news_open_once_without_taking_the_focus",
        Some("AC-STATE-27"),
        "s-update",
        "interact",
        || {
            let running = Answer {
                newer: Some(release(NEWER)),
                running: Some(release(RUNNING)),
            };
            let (mut d, _) = notice(running, Some("0.1.0-alpha.2"), true);
            until(&mut d, "the card", card_open);
            assert!(!card_focused(&mut d), "the terminal keeps the focus");
            let text = d.text_dump();
            assert!(text.has(&copy("update_news_title").replace("{version}", RUNNING)));
            assert!(text.has(&action(2)));
            d.click("update.action");
            assert!(!card_open(&mut d));
            // What is left is the newer release.
            d.click("rail.update");
            assert!(d.text_dump().has(&copy("update_title").replace("{version}", NEWER)));
        },
    );
}

/// AC-TRAY-30: the tray menu has the newer version, and its row opens the card, at once or in the window it opens; it asks
/// before it updates, as the notification does.
#[test]
fn ac_tray_30_the_update_row_opens_the_card() {
    case(
        "ac_tray_30_the_update_row_opens_the_card",
        Some("AC-TRAY-30"),
        "s-update",
        "interact",
        || {
            let (mut d, _script) = notice(offer(), None, true);
            let (root, window) = (root_of(&mut d), d.window);
            let label = copy("tray_update").replace("{version}", NEWER);
            let row = |d: &mut Driver| {
                d.cx.update(|cx| {
                    let rows = &root.read(cx).tray_view().rows;
                    rows.iter().find(|row| row.text == label).map(|row| row.id)
                })
            };
            until(&mut d, "the row", |d| row(d).is_some());
            let id = row(&mut d).expect("the row");
            let errand = |d: &mut Driver| {
                d.cx.update(|cx| {
                    let root = root.read(cx);
                    root.tray_errand(root.tray_action(id).expect("an action"), cx)
                        .expect("an errand")
                })
            };
            assert!(!card_open(&mut d));
            let now = errand(&mut d);
            d.cx.update_window(window, |_, window, cx| {
                root.update(cx, |r, cx| r.run_errand(now, window, cx))
            })
            .expect("window");
            assert!(card_open(&mut d));

            d.cx.update(|cx| root.update(cx, |r, cx| r.detach_window(cx)));
            assert!(!card_open(&mut d));
            let later = errand(&mut d);
            d.cx.update(|cx| root.update(cx, |r, _| r.queue_errand(Some(later))));
            d.cx.update_window(window, |_, window, cx| {
                root.update(cx, |r, cx| r.attach_window(window, cx))
            })
            .expect("window");
            assert!(card_open(&mut d));
        },
    );
}
