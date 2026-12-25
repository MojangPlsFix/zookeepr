//! The version on the settings page: its row with `Check now` (AC-CONFIG-18) and the last line (AC-CONFIG-19), over
//! checks the test answers (`crate::update`).

use std::sync::atomic::Ordering;

use zookeepr_proto::release::{Answer, CheckFailure};

use super::*;
use crate::update::{Script, card_open, offer, until, watch};

const CHECK: &str = "settings.control:app.check_updates:version";
const UPDATE: &str = "settings.update:app.check_updates:version";
const SWITCH: &str = "settings.control:app.check_updates";

/// What the row says.
fn about(d: &mut Driver) -> String {
    read(d, |root, cx| {
        let page = root.settings().expect("the page").read(cx).page();
        let row = page.rows().find(|row| row.id == "app.check_updates:version");
        row.and_then(|row| row.about.clone()).expect("the version's row")
    })
}

fn notice(d: &mut Driver) -> Option<String> {
    read(d, |root, _| root.notice().map(|notice| notice.text.clone()))
}

fn checks(script: &Script) -> usize {
    script.checks.load(Ordering::SeqCst)
}

fn answer(script: &Script, with: Result<Answer, CheckFailure>) {
    *script.answer.lock().expect("answer") = with;
}

/// `Check for updates` of the palette.
fn by_palette(d: &mut Driver) {
    d.keys("ctrl-shift-p");
    d.type_text("check for updates");
    d.keys("enter");
}

#[test]
fn ac_config_18_check_now_says_what_came_out() {
    case(
        "ac_config_18_check_now_says_what_came_out",
        Some("AC-CONFIG-18"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over_template();
            let script = watch(&mut d, Answer::default(), None, true);
            until(&mut d, "the first answer", |d| {
                about(d).starts_with("zookeepr is up to date.")
            });
            // With the switch off, at once whatever the timer says, by the keyboard; twice while it asks is once.
            d.click(SWITCH);
            assert_eq!(label(&mut d, SWITCH), "Off");
            let hold = script.answer.clone();
            let held = hold.lock().expect("answer");
            d.keys("down");
            assert!(on(&mut d, CHECK));
            d.keys("enter enter");
            d.click(CHECK);
            assert_eq!(about(&mut d), "Checking…");
            until(&mut d, "the check", |_| checks(&script) == 2);
            drop(held);
            until(&mut d, "its answer", |d| {
                about(d).starts_with("zookeepr is up to date.")
            });
            assert_eq!(checks(&script), 2);
            assert!(on(&mut d, CHECK), "the focus stays");
            assert_eq!(notice(&mut d), None, "the row says it");

            answer(&script, Err(CheckFailure::Refused { wait_s: 3600 }));
            d.keys("enter");
            until(&mut d, "the refusal", |d| {
                about(d).starts_with("GitHub takes no more requests from this network until ")
            });

            // A release: offered in the row and on the rail with the switch off too.
            answer(&script, Ok(offer()));
            d.keys("enter");
            until(&mut d, "the release", |d| {
                about(d).starts_with("0.1.0-alpha.4 is available.")
            });
            let shot = d.capture();
            assert!(shot.has_id("rail.update"));
            assert!(
                shot.bounds_of(UPDATE).right() <= shot.bounds_of(CHECK).x,
                "beside each other"
            );
            assert!(!card_open(&mut d), "the row says it");
            d.keys("left enter");
            until(&mut d, "the failed download", |d| about(d).contains("no space left"));
            assert!(d.capture().has_id(UPDATE), "it can be tried again");
        },
    );
}

#[test]
fn ac_config_18_the_palette_checks_too() {
    case(
        "ac_config_18_the_palette_checks_too",
        Some("AC-CONFIG-18"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over_template();
            let script = watch(&mut d, offer(), None, true);
            until(&mut d, "the first answer", |d| about(d).contains("is available"));
            // The row comes into view from another category.
            show(&mut d, "Log");
            by_palette(&mut d);
            until(&mut d, "the row", |d| d.capture().has_id(CHECK));
            until(&mut d, "the answer", |d| about(d).contains("is available"));
            assert_eq!((checks(&script), notice(&mut d)), (2, None));

            // With the page closed: the card of the release, though it was told before; else a notice.
            d.click("settings.close");
            assert!(!card_open(&mut d), "the clock's answer opened nothing");
            by_palette(&mut d);
            until(&mut d, "the card", card_open);
            assert_eq!(notice(&mut d), None);
            d.keys("escape");
            d.click("term");
            answer(&script, Err(CheckFailure::Unreachable));
            by_palette(&mut d);
            let failed = "Could not check for updates. GitHub could not be reached. Is this computer online?";
            until(&mut d, "the failure", |d| notice(d).as_deref() == Some(failed));
            answer(&script, Ok(Answer::default()));
            by_palette(&mut d);
            until(&mut d, "the notice", |d| {
                notice(d).as_deref() == Some("zookeepr is up to date.")
            });
            assert!(!card_open(&mut d));
        },
    );
}

/// An app that never looks for updates says so, and has nothing to press.
#[test]
fn ac_config_18_a_development_build_says_so() {
    case(
        "ac_config_18_a_development_build_says_so",
        Some("AC-CONFIG-18"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over_template();
            assert_eq!(about(&mut d), "A development build is not offered updates.");
            assert!(!d.capture().has_id(CHECK));
            let offered = read(&mut d, |root, cx| root.handles("update.check", cx));
            assert!(!offered, "the palette does not list it");
        },
    );
}

#[test]
fn ac_config_19_the_last_line_copies_the_version() {
    case(
        "ac_config_19_the_last_line_copies_the_version",
        Some("AC-CONFIG-19"),
        "s-settings-small",
        "interact, layout",
        || {
            let mut d = scene("s-settings-small");
            d.keys("escape");
            // Below the rows of every category, whole in the narrowest window.
            for title in ["Log", "General"] {
                show(&mut d, title);
                let stops = super::shown::stops(&mut d);
                let list = stops.iter().position(|id| id.starts_with("settings.category:"));
                let line = stops.iter().position(|id| id == "settings.about");
                for _ in list.expect("the list")..line.expect("the last line") {
                    d.keys("tab");
                }
                assert!(on(&mut d, "settings.about"), "{title}");
                let shot = d.capture();
                shot.assert_inside("settings.about", "settings.body");
                let line = shot.bounds_of("settings.about");
                assert!(line.h > 2.0 * 16.0, "it wraps: {line:?}");
                assert!(shot.bounds_of("settings.footer").y >= last_row(&shot), "{title}");
            }
            assert!(!d.capture().has_id("settings.copied"));
            d.keys("enter");
            let copied = d.cx.update(|cx| cx.read_from_clipboard().and_then(|clip| clip.text()));
            assert_eq!(
                copied.as_deref(),
                Some("zookeepr 0.1.0-alpha.3 · build 583a4657 · Ubuntu 24.04 in WSL")
            );
            assert!(d.capture().has_id("settings.copied"));
            d.advance(std::time::Duration::from_secs(3));
            assert!(!d.capture().has_id("settings.copied"));
        },
    );
}

/// The lower edge of the last row drawn.
fn last_row(shot: &crate::harness::render::Shot) -> f32 {
    let rows = shot.ids_matching("settings.row:");
    let ends = rows.iter().map(|row| row.bounds.bottom());
    ends.fold(0.0, f32::max)
}

#[test]
fn ac_config_14_golden_s_settings_update() {
    case(
        "ac_config_14_golden_s_settings_update",
        Some("AC-CONFIG-14"),
        "s-settings-update",
        "golden",
        || {
            let mut d = Scenario::new("s-settings-update").open();
            watch(&mut d, offer(), None, true);
            until(&mut d, "the release", |d| about(d).contains("is available"));
            d.capture().golden();
        },
    );
}
