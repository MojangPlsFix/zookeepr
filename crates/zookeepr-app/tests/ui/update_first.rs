//! `Update agents before they resume?` through the root (AC-MODAL-39): when it is asked, what it names, how it follows the
//! cores and what each way out sends. The scene's cores tell what the test delivers; the whole way over real cores is
//! E2E-37.

use gpui::{Context, Entity, Window};
use serde_json::{Value, json};
use zookeepr_app::conn::Item;
use zookeepr_app::ui::root::{Errand, RootView};
use zookeepr_app::vm::close::Action;
use zookeepr_app::vm::session_updates::BODY;
use zookeepr_proto::msg::{DaemonMsg, Event};

use crate::harness::render::Driver;
use crate::harness::{Scenario, case};

const SCENE: &str = "s-update-first";

/// The `core` event of the environment shown, with these rounds.
fn tell(d: &mut Driver, updates: Value) {
    let core =
        json!({"seq": 1_000_000, "ev": "core", "safe_mode": false, "persistence": "durable", "updates": updates});
    let event: Event = serde_json::from_value(core).expect("a core event");
    d.deliver(Item::Msg(DaemonMsg::Event(event)));
}

fn round(harness: &str, name: &str, phase: &str, sessions: u32) -> Value {
    json!({"harness": harness, "round": harness.len(), "name": name, "phase": phase, "from": "2.1.356", "to": "2.1.360", "sessions": sessions})
}

fn read<R>(d: &mut Driver, f: impl FnOnce(&RootView, &gpui::App) -> R) -> R {
    let read = |view: gpui::AnyView, _: &mut gpui::Window, cx: &mut gpui::App| {
        let root = view.downcast::<RootView>().unwrap_or_else(|_| panic!("the root"));
        f(root.read(cx), cx)
    };
    d.cx.update_window(d.window, read).expect("the window")
}

fn asked(d: &mut Driver) -> Option<String> {
    read(d, |root, cx| {
        let dialog = root.dialog(cx)?;
        matches!(dialog.action, Action::UpdateFirst { .. }).then(|| dialog.body.clone())
    })
}

fn two() -> Value {
    json!([
        round("claude", "Claude Code", "asking", 3),
        round("codex", "Codex", "asking", 1)
    ])
}

#[test]
fn ac_modal_39_the_question_names_what_waits_and_follows_the_cores() {
    case(
        "ac_modal_39_the_question_names_what_waits_and_follows_the_cores",
        Some("AC-MODAL-39"),
        SCENE,
        "interact, text",
        || {
            let mut d = Scenario::new(SCENE).open();
            assert_eq!(asked(&mut d), None);
            // Not over something else that is open.
            d.keys("ctrl-shift-p");
            tell(&mut d, two());
            assert_eq!(asked(&mut d), None);
            tell(&mut d, json!([]));
            d.keys("escape");
            // One of them is still read: a single question names both.
            let read_yet = round("codex", "Codex", "checking", 1);
            tell(&mut d, json!([round("claude", "Claude Code", "asking", 3), read_yet]));
            assert_eq!(asked(&mut d), None);
            tell(&mut d, two());
            let env = "Ubuntu";
            let lines = |claude: u32| {
                format!(
                    "{BODY}\nClaude Code in {env}: 2.1.356 → 2.1.360, {claude} sessions\n\
                     Codex in {env}: 2.1.356 → 2.1.360, 1 session"
                )
            };
            assert_eq!(asked(&mut d), Some(lines(3)));
            let dump = d.text_dump();
            for word in [
                "Update agents before they resume?",
                "Update and resume",
                "Resume without updating",
            ] {
                assert!(dump.has(word), "{word}");
            }
            let shot = d.capture();
            for button in ["dialog.btn:cancel", "dialog.btn:action"] {
                shot.assert_inside(button, "dialog");
            }
            assert!(!shot.has_id("dialog.btn:alternate"));
            // A tab was closed: the open question says so and stays.
            tell(
                &mut d,
                json!([
                    round("claude", "Claude Code", "asking", 2),
                    round("codex", "Codex", "asking", 1)
                ]),
            );
            assert_eq!(asked(&mut d), Some(lines(2)));
            // Nothing waits any more: it goes without an answer, and the terminal has the keys again.
            tell(&mut d, json!([round("claude", "Claude Code", "updating", 2)]));
            assert_eq!(asked(&mut d), None);
            assert!(read(&mut d, |root, cx| root.dialog(cx).is_none()));
        },
    );
}

#[test]
fn ac_modal_39_every_way_out_is_an_answer() {
    case(
        "ac_modal_39_every_way_out_is_an_answer",
        Some("AC-MODAL-39"),
        SCENE,
        "interact",
        || {
            for way in ["escape", "enter"] {
                let mut d = Scenario::new(SCENE).open();
                tell(&mut d, two());
                assert!(asked(&mut d).is_some());
                d.keys(way);
                assert_eq!(asked(&mut d), None, "{way}");
            }
        },
    );
}

/// It waits for whatever is open, and comes by itself when that closes: no core has to tell anything first.
#[test]
fn ac_modal_39_it_comes_once_what_covered_it_closes() {
    case(
        "ac_modal_39_it_comes_once_what_covered_it_closes",
        Some("AC-MODAL-39"),
        SCENE,
        "interact",
        || {
            type Step = fn(&mut Driver);
            fn click(d: &mut Driver, id: &str) {
                d.click(id);
            }
            fn run(d: &mut Driver, action: &str) {
                let root = crate::tree::root_of(d);
                d.cx.update_window(d.window, |_, window, cx| {
                    root.update(cx, |root, cx| root.hand(cx).run_action(action, window, cx))
                })
                .expect("the window");
                d.cx.run_until_parked();
            }
            let escape: Step = |d| {
                d.keys("escape");
            };
            let usage: Step = |d| click(d, "rail.usage:claude");
            let ways: [(&str, Step, Step); 9] = [
                ("usage, Escape", usage, escape),
                ("usage, its button", usage, usage),
                ("usage, a click beside it", usage, |d| {
                    d.click_at((900.0, 300.0));
                }),
                ("usage, another tab", usage, |d| run(d, "tab.next")),
                ("Edit modal, Escape", |d| run(d, "worktree.rename"), escape),
                (
                    "Edit modal, Cancel",
                    |d| run(d, "worktree.rename"),
                    |d| click(d, "modal.btn:cancel"),
                ),
                ("palette", |d| run(d, "palette.open"), escape),
                ("settings", |d| run(d, "settings.open"), escape),
                ("the Agents page", |d| run(d, "skills.open"), escape),
            ];
            let mut d = Scenario::new(SCENE).open();
            for (way, open, close) in ways {
                open(&mut d);
                tell(&mut d, two());
                assert_eq!(asked(&mut d), None, "{way}: over it");
                close(&mut d);
                assert!(asked(&mut d).is_some(), "{way}: closed");
                tell(&mut d, json!([]));
                assert_eq!(asked(&mut d), None, "{way}: nothing waits any more");
            }
        },
    );
}

/// AC-STATE-28: a failed one is told in the notice bar with its reason, once.
#[test]
fn ac_state_28_a_failed_update_is_told_once() {
    case(
        "ac_state_28_a_failed_update_is_told_once",
        Some("AC-STATE-28"),
        SCENE,
        "interact, text",
        || {
            let mut d = Scenario::new(SCENE).open();
            let mut failed = round("claude", "Claude Code", "failed", 0);
            failed["error"] =
                json!({"code": "timeout", "message": "the updater of Claude Code did not end within 10 min"});
            tell(&mut d, json!([failed]));
            let env = "Ubuntu";
            let says =
                format!("Claude Code in {env} was not updated: The updater of Claude Code did not end within 10 min.");
            let notice = |d: &mut Driver| read(d, |root, _| root.notice().map(|notice| notice.text.clone()));
            assert_eq!(notice(&mut d), Some(says));
            d.click("term.notice.action:Dismiss");
            tell(&mut d, json!([failed, round("codex", "Codex", "waiting", 0)]));
            assert_eq!(notice(&mut d), None);
        },
    );
}

/// In the lowest window the text gives way and scrolls; the buttons are always there.
#[test]
fn ac_modal_39_the_buttons_stay_in_a_low_window() {
    case(
        "ac_modal_39_the_buttons_stay_in_a_low_window",
        Some("AC-MODAL-39"),
        SCENE,
        "layout, interact",
        || {
            let mut d = Scenario::new(SCENE).size(640.0, 360.0).open();
            for many in [2, 12] {
                let rounds = (0..many).map(|n| round(&"x".repeat(n + 1), &format!("Harness {n}"), "asking", 1));
                tell(&mut d, rounds.collect());
                assert!(asked(&mut d).is_some());
                let shot = d.capture();
                for id in ["dialog.title", "dialog.btn:cancel", "dialog.btn:action"] {
                    shot.assert_inside(id, "dialog");
                }
                shot.assert_inside("dialog", "window.root");
            }
            d.click("dialog.btn:action");
            assert_eq!(asked(&mut d), None);
        },
    );
}

#[test]
fn ac_modal_39_golden_s_update_first() {
    case(
        "ac_modal_39_golden_s_update_first",
        Some("AC-MODAL-39"),
        SCENE,
        "golden",
        || {
            let mut d = Scenario::new(SCENE).open();
            tell(&mut d, two());
            assert!(asked(&mut d).is_some());
            d.capture().golden();
        },
    );
}

/// AC-TRAY-30: Settings from the tray closes the question unanswered, so that the page has the keys; it is asked again once
/// the page closes.
#[test]
fn ac_tray_30_settings_from_the_tray_come_before_the_question() {
    case(
        "ac_tray_30_settings_from_the_tray_come_before_the_question",
        Some("AC-TRAY-30"),
        SCENE,
        "interact",
        || {
            let mut d = Scenario::new(SCENE).open();
            tell(&mut d, two());
            assert!(asked(&mut d).is_some());
            let root = crate::tree::root_of(&mut d);
            d.cx.update_window(d.window, |_, window, cx| {
                root.update(cx, |root, cx| root.run_errand(Errand::Settings, window, cx))
            })
            .expect("the window");
            d.cx.run_until_parked();
            assert_eq!(asked(&mut d), None);
            assert!(read(&mut d, |root, _| root.settings().is_some()));
            // What the cores tell meanwhile does not bring it back over the page.
            tell(&mut d, json!([round("claude", "Claude Code", "asking", 2)]));
            assert_eq!(asked(&mut d), None);
            // The page's own key, which the question would have taken as its answer.
            d.keys("escape");
            assert!(read(&mut d, |root, _| root.settings().is_none()));
            assert!(asked(&mut d).is_some_and(|body| body.contains("2 sessions")));
        },
    );
}

/// AC-TRAY-32: the tray says how many agents wait for the answer, with the window open and closed, until it is given; a
/// click brings the question up over whatever the window shows.
#[test]
fn ac_tray_32_the_tray_leads_to_the_question() {
    case(
        "ac_tray_32_the_tray_leads_to_the_question",
        Some("AC-TRAY-32"),
        SCENE,
        "interact",
        || {
            let mut d = Scenario::new(SCENE).open();
            let root = crate::tree::root_of(&mut d);
            let row = |d: &mut Driver| {
                read_root(d, &root, |root, _| {
                    let view = root.tray_view();
                    let row = view.rows.iter().find(|row| row.text.contains("after your answer"));
                    assert_eq!(view.tooltip("").contains("after your answer"), row.is_some());
                    row.map(|row| (row.id, row.text.clone(), view.attention))
                })
            };
            let says = |text: &str| Some((11, text.to_owned(), true));
            let errand = |d: &mut Driver| {
                let action = read_root(d, &root, |root, _| root.tray_action(11));
                let errand = read_root(d, &root, |root, cx| root.tray_errand(action.expect("an action"), cx));
                errand.expect("an errand")
            };
            let in_window = |d: &mut Driver, f: &dyn Fn(&mut RootView, &mut Window, &mut Context<RootView>)| {
                d.cx.update_window(d.window, |_, window, cx| {
                    root.update(cx, |root, cx| f(root, window, cx))
                })
                .expect("the window");
                d.cx.run_until_parked();
            };
            let click = |d: &mut Driver| {
                let errand = std::cell::Cell::new(Some(errand(d)));
                in_window(d, &|root, window, cx| {
                    root.run_errand(errand.take().expect("once"), window, cx)
                });
            };
            assert_eq!(row(&mut d), None);

            // With the window open: over the settings page, and over a palette.
            in_window(&mut d, &|root, window, cx| {
                root.run_errand(Errand::Settings, window, cx)
            });
            tell(&mut d, two());
            assert_eq!(row(&mut d), says("4 agents come back after your answer"));
            assert_eq!(asked(&mut d), None);
            click(&mut d);
            assert!(asked(&mut d).is_some());
            assert!(read(&mut d, |root, _| root.settings().is_none()));
            click(&mut d);
            assert!(asked(&mut d).is_some(), "it is there already");
            tell(&mut d, json!([]));
            assert_eq!((row(&mut d), asked(&mut d)), (None, None));
            d.keys("ctrl-shift-p");
            tell(&mut d, two());
            assert_eq!(asked(&mut d), None);
            click(&mut d);
            assert!(asked(&mut d).is_some());

            // Closed to the tray: the core's word is all there is.
            d.cx.update(|cx| root.update(cx, |root, cx| root.detach_window(cx)));
            tell(&mut d, json!([round("claude", "Claude Code", "asking", 1)]));
            assert_eq!(row(&mut d), says("1 agent comes back after your answer"));
            let later = errand(&mut d);
            d.cx.update(|cx| root.update(cx, |root, _| root.queue_errand(Some(later))));
            in_window(&mut d, &|root, window, cx| root.attach_window(window, cx));
            assert!(asked(&mut d).is_some());
            d.keys("enter");
            assert_eq!(asked(&mut d), None);
            assert_eq!(row(&mut d), None, "answered, though the core has not said so yet");

            // A click in a menu that was still open closes nothing.
            in_window(&mut d, &|root, window, cx| {
                root.run_errand(Errand::Settings, window, cx)
            });
            in_window(&mut d, &|root, window, cx| {
                root.run_errand(Errand::Question, window, cx)
            });
            assert!(read(&mut d, |root, _| root.settings().is_some()));
        },
    );
}

/// The root as it is, with a window or without one.
fn read_root<R>(d: &mut Driver, root: &Entity<RootView>, f: impl FnOnce(&RootView, &gpui::App) -> R) -> R {
    d.cx.update(|cx| f(root.read(cx), cx))
}
