//! The version on the settings page: its row with `Check now` (AC-CONFIG-18) and the version below the categories (AC-CONFIG-19), over
//! checks the test answers (`crate::update`).

use std::sync::atomic::Ordering;

use zookeepr_proto::release::{Answer, CheckFailure};

use super::*;
use crate::update::{Script, card_open, offer, until, watch};

const CHECK: &str = "settings.control:app.check_updates:version";
const UPDATE: &str = "settings.update:app.check_updates:version";
const SWITCH: &str = "settings.control:app.check_updates";
const VERSION: &str = "settings.about";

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
            d.keys("down right");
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

/// The focus on the version, from the categories by `Tab`.
fn tab_to_version(d: &mut Driver) {
    let stops = super::shown::stops(d);
    let at = |id: &str| stops.iter().position(|stop| stop.starts_with(id)).expect("a stop");
    for _ in at("settings.category:")..at(VERSION) {
        d.keys("tab");
    }
    assert!(on(d, VERSION));
}

fn copied(d: &mut Driver) -> Option<String> {
    d.cx.update(|cx| cx.read_from_clipboard().and_then(|clip| clip.text()))
}

#[test]
fn ac_config_19_the_version_stands_below_the_categories() {
    case(
        "ac_config_19_the_version_stands_below_the_categories",
        Some("AC-CONFIG-19"),
        "s-settings",
        "interact, layout, text",
        || {
            for (size, scale) in [
                ((1280.0, 800.0), 1.0),
                ((1280.0, 800.0), 1.5),
                ((1280.0, 700.0), 2.0),
                ((1029.0, 432.0), 1.0),
            ] {
                let mut d = Scenario::new("s-settings")
                    .size(size.0, size.1)
                    .scale(scale)
                    .backend(Backend::NoGpu)
                    .open();
                let shot = d.capture();
                let what = format!("{size:?} at {scale}");
                let version = shot.bounds_of(VERSION);
                let (list, body) = (shot.bounds_of("settings.categories"), shot.bounds_of("settings.body"));
                assert!(
                    version.right() <= list.right() + 0.5 && list.right() <= body.x + 0.5,
                    "{what}: {version:?} {list:?}"
                );
                let tol = shot.layout_tolerance();
                // Below the list, after a gap and a hairline, whatever the window's height.
                assert!(
                    (version.y - list.bottom() - 25.0).abs() <= tol + 0.5,
                    "{what}: {version:?} {list:?}"
                );
                assert!((version.x - list.x).abs() <= tol, "{what}: {version:?} {list:?}");
                // Whole, in the narrow column too.
                let text = d.text_dump();
                for line in ["zookeepr 0.1.0-alpha.3", "583a4657 · Windows 11"] {
                    assert!(text.has(line), "{what}: {line:?} in {:?}", text.strings());
                }
                if scale != 1.0 {
                    continue;
                }
                // `Copied` stands in for the first line and moves nothing.
                tab_to_version(&mut d);
                let shot = d.capture();
                shot.assert_inside(VERSION, "settings.page");
                let version = shot.bounds_of(VERSION);
                d.keys("enter");
                let text = "zookeepr 0.1.0-alpha.3 · build 583a4657 · Windows 11 26100";
                assert_eq!(copied(&mut d).as_deref(), Some(text));
                let dump = d.text_dump();
                assert!(dump.has("Copied") && dump.has("583a4657 · Windows 11"));
                assert!(!dump.has("zookeepr 0.1.0-alpha.3"));
                assert_eq!(d.capture().bounds_of(VERSION), version, "{what}");
                d.advance(std::time::Duration::from_secs(3));
                assert!(!d.text_dump().has("Copied"));
                d.hover(VERSION);
                d.advance(std::time::Duration::from_millis(600));
                assert!(d.text_dump().has("Copy version info"), "the tooltip");
            }
        },
    );
}

/// The longest names of systems go on in a line of their own; nothing is cut and nothing overlaps.
#[test]
fn ac_config_19_the_name_of_a_system_is_whole() {
    case(
        "ac_config_19_the_name_of_a_system_is_whole",
        Some("AC-CONFIG-19"),
        "s-settings",
        "layout, text",
        || {
            for (name, lines) in [
                ("Fedora Linux 41", 2.0),
                ("Debian GNU/Linux 12", 3.0),
                ("Red Hat Enterprise Linux 9.5", 3.0),
            ] {
                let mut d = Scenario::new("s-settings")
                    .size(1029.0, 432.0)
                    .backend(Backend::NoGpu)
                    .open();
                let system = zookeepr_app::vm::about::System {
                    name: name.into(),
                    detail: None,
                };
                let own = zookeepr_app::vm::about::Own {
                    version: "0.1.0-alpha.3".into(),
                    build: Some("583a4657".into()),
                    system,
                };
                d.cx.update(|cx| zookeepr_app::ui::about::set_test_own(cx, own));
                d.click("settings.close");
                d.click(GEAR);
                let shot = d.capture();
                let (version, list) = (shot.bounds_of(VERSION), shot.bounds_of("settings.categories"));
                assert_eq!(version.h, 8.0 + lines * 16.0, "{name}: {version:?}");
                assert!(
                    version.y > list.bottom() && version.right() <= list.right() + 0.5,
                    "{name}"
                );
                assert!(d.text_dump().has(&format!("583a4657 · {name}")), "{name} is cut");
            }
        },
    );
}

/// `DEV` is not cut; in a window too low for the column, over a broken file, the focus brings the version into view.
#[test]
fn ac_config_19_the_version_of_a_dev_build_is_whole() {
    case(
        "ac_config_19_the_version_of_a_dev_build_is_whole",
        Some("AC-CONFIG-19"),
        "s-settings-broken",
        "interact, layout, text",
        || {
            let mut d = Scenario::new("s-settings-broken")
                .size(1029.0, 360.0)
                .backend(Backend::NoGpu)
                .open();
            d.cx.update(|cx| cx.set_global(zookeepr_app::vm::dev_mark::DevMark(true)));
            d.click("settings.close");
            d.click(GEAR);
            show(&mut d, "Terminal");
            let below = |shot: &crate::harness::render::Shot| {
                shot.id(VERSION).expect("the version").bounds.bottom() > shot.bounds_of("settings.page").bottom()
            };
            assert!(below(&d.capture()), "the window is not too low");
            tab_to_version(&mut d);
            let shot = d.capture();
            assert!(!below(&shot));
            assert!(d.text_dump().has("zookeepr 0.1.0-alpha.3 DEV"));
        },
    );
}

/// In a narrow page it ends the rows, so it takes no room from them, and never wraps.
#[test]
fn ac_config_19_the_version_ends_the_rows_of_a_narrow_page() {
    case(
        "ac_config_19_the_version_ends_the_rows_of_a_narrow_page",
        Some("AC-CONFIG-19"),
        "s-settings-small",
        "interact, layout",
        || {
            let mut d = scene("s-settings-small");
            d.keys("escape");
            for title in ["Log", "General"] {
                show(&mut d, title);
                tab_to_version(&mut d);
                let shot = d.capture();
                shot.assert_inside(VERSION, "settings.body");
                let (version, body) = (shot.bounds_of(VERSION), shot.bounds_of("settings.body"));
                assert_eq!(version.h, 24.0, "{title}: one line");
                assert!(
                    (version.center().0 - body.center().0).abs() <= 1.0,
                    "{title}: {version:?} {body:?}"
                );
                assert!(version.y >= last_row(&shot), "{title}");
                assert!(d.text_dump().has("zookeepr 0.1.0-alpha.3 · 583a4657"), "{title}");
            }
            d.click(VERSION);
            assert!(copied(&mut d).is_some_and(|text| text.ends_with("Windows 11 26100")));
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

/// A bar above the page takes its height from it, on any system: in the lowest window the column then scrolls, says so, and
/// follows the wheel and the keys, so that all of it can be reached.
#[test]
fn ac_config_13_a_bar_above_the_page_puts_nothing_out_of_reach() {
    case(
        "ac_config_13_a_bar_above_the_page_puts_nothing_out_of_reach",
        Some("AC-CONFIG-13"),
        "s-rail-settings",
        "interact, layout",
        || {
            const THUMB: &str = "settings.side.scrollbar.thumb";
            const LAST: &str = "settings.category:Keyboard shortcuts";
            let mut d = Scenario::new("s-rail-settings")
                .size(1029.0, 360.0)
                .backend(Backend::NoGpu)
                .open();
            edit(&mut d, "[terminal]\nfont_size = \"big\"\n");
            let shot = d.capture();
            assert!(shot.has_id("term.banner:config"));
            let bottom = shot.bounds_of("settings.page").bottom();
            let below = shot.id(VERSION).expect("the version").bounds.bottom();
            assert!(below > bottom && shot.has_id(THUMB), "{below} {bottom}");
            d.wheel("settings.categories", -200.0);
            d.capture().assert_inside(VERSION, "settings.page");
            d.wheel("settings.categories", 200.0);
            show(&mut d, "Agents");
            tab_to_version(&mut d);
            d.capture().assert_inside(VERSION, "settings.page");
            d.click(LAST);
            for (keys, id) in [
                ("home", "settings.category:General"),
                ("shift-tab", "settings.search"),
                ("tab end", LAST),
            ] {
                d.keys(keys);
                assert!(on(&mut d, id), "{keys}");
                d.capture().assert_inside(id, "settings.page");
            }
        },
    );
}
