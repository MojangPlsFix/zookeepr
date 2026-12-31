//! The environment variables on the settings page (AC-CONFIG-27), over the scene's own `config.toml`; with a real core they
//! are in `variables.rs`.

use gpui::ClipboardItem;
use zookeepr_app::vm::settings::sheet::{Field, Kind, Sheet};

use super::{open, read, scene};
use crate::config::{edit, file};
use crate::harness::{Backend, Scenario, case, render::Driver};
use crate::narrow::resize_to;

/// The page at the variables of all terminals, over `config`.
fn over(config: &str) -> Driver {
    let mut d = scene("s-rail-settings");
    edit(&mut d, config);
    d.click("settings.category:Environment variables");
    d
}

fn sheet<R>(d: &mut Driver, f: impl FnOnce(&Sheet) -> R) -> R {
    read(d, |root, cx| {
        f(root.settings().expect("the page").read(cx).sheet(Kind::Variables))
    })
}

/// The name and value in the fields.
fn fields(d: &mut Driver) -> (String, String) {
    sheet(d, |sheet| {
        let fields = sheet.fields().expect("a chosen one");
        (fields.name.to_owned(), fields.value.to_owned())
    })
}

fn is(d: &mut Driver, name: &str, value: &str) {
    assert_eq!(fields(d), (name.to_owned(), value.to_owned()));
}

fn focus(d: &mut Driver) -> String {
    d.layout().focus().unwrap_or_default().to_owned()
}

fn copy(d: &mut Driver, text: &str) {
    let item = ClipboardItem::new_string(text.to_owned());
    d.cx.update(|cx| cx.write_to_clipboard(item));
}

fn told(d: &mut Driver) -> String {
    sheet(d, |sheet| sheet.told().map(|told| told.text)).unwrap_or_default()
}

/// The text of the file with the paths of Windows as those of Linux.
fn plain(text: &str) -> String {
    text.replace('\\', "/").replace("']", "\"]").replace(".'wsl", ".\"wsl")
}

fn choose_place(d: &mut Driver, at: usize) {
    d.click("settings.control:variables");
    d.click(&format!("settings.option:{at}"));
}

/// Added, changed, renamed and removed, with the mouse and the keys, each written once the field is left.
#[test]
fn ac_config_27_a_variable_is_added_changed_and_removed() {
    case(
        "ac_config_27_a_variable_is_added_changed_and_removed",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact, probe",
        || {
            let mut d = over("# mine\n");
            let config = file(&mut d);
            assert!(d.text_dump().has("No variables yet.") && d.text_dump().has("0 variables"));
            d.click("variables.add");
            assert_eq!(focus(&mut d), "variables.name");
            d.type_text("PORT").keys("enter");
            assert_eq!(
                (focus(&mut d).as_str(), config.text().as_str()),
                ("variables.value", "# mine\n")
            );
            d.type_text("3000").keys("enter");
            assert_eq!(config.text(), "# mine\n\n[variables]\nPORT = \"3000\"\n");
            assert_eq!(focus(&mut d), "variables.list");

            // Left with the pointer, and Escape takes back what was typed.
            d.click("variables.value").type_text("1").click("variables.find");
            assert!(config.text().contains("PORT = \"30001\""));
            d.click("variables.name").type_text("_2").keys("escape");
            is(&mut d, "PORT", "30001");
            assert!(open(&mut d) && focus(&mut d) == "variables.name");
            d.keys("escape");
            assert_eq!(focus(&mut d), "variables.list");
            d.click("variables.name").type_text("_2").keys("tab");
            assert_eq!(config.text(), "# mine\n\n[variables]\nPORT_2 = \"30001\"\n");
            assert_eq!(focus(&mut d), "variables.value");

            // A line break is one of the value.
            d.keys("shift-enter").type_text("b").keys("enter");
            is(&mut d, "PORT_2", "30001\nb");
            assert!(
                config.text().contains("30001\\nb") || config.text().contains("30001\nb"),
                "{}",
                config.text()
            );

            // What is wrong stands at its field; it is there again after another category and after the page.
            d.click("variables.name").keys("ctrl-a").type_text("PATH").keys("enter");
            assert!(
                d.text_dump()
                    .has("PATH is put together by your shell and zookeepr: add to it in your shell's own settings."),
                "{:?}",
                d.text_dump().strings()
            );
            assert_eq!(focus(&mut d), "variables.name");
            assert!(!config.text().contains("PATH"));
            d.click("settings.category:General")
                .click("settings.category:Environment variables");
            is(&mut d, "PATH", "30001\nb");
            d.click("rail.config").click("rail.config");
            is(&mut d, "PATH", "30001\nb");
            assert!(d.layout().has_id("variables.error"));

            // What is right is written as the page goes.
            d.click("variables.name")
                .keys("ctrl-a")
                .type_text("LAST")
                .click("rail.config");
            assert!(!open(&mut d) && config.text().contains("LAST = ") && !config.text().contains("PORT_2"));
            d.click("rail.config").click("variables.act");
            assert_eq!(config.text(), "# mine\n\n[variables]\n");
            assert_eq!(told(&mut d), "LAST removed.");
            d.click("variables.undo");
            is(&mut d, "LAST", "30001\nb");
            assert!(config.text().contains("LAST = "));
            // A new one that nothing was typed into was none.
            d.click("variables.add").click("variables.find");
            assert_eq!(sheet(&mut d, Sheet::count), "1 variable");
            assert_eq!(sheet(&mut d, Sheet::len), 1);
        },
    );
}

/// The project's own and the ones it gets from all terminals; what is typed for one place is there after another.
#[test]
fn ac_config_27_a_place_shows_the_wider_ones_and_whose_they_are() {
    case(
        "ac_config_27_a_place_shows_the_wider_ones_and_whose_they_are",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact, probe, text",
        || {
            let mut d = over("[variables]\nEDITOR = \"nvim\"\nMY_TOKEN = \"hunter2\"\nPORT = \"1\"\n");
            let config = file(&mut d);
            d.click("variables.row:PORT").click("variables.value").type_text("2");
            choose_place(&mut d, 1);
            assert!(config.text().contains("PORT = \"12\""), "left for another place");
            let dump = d.text_dump();
            assert!(
                dump.has("Project zookeepr") && dump.has("Set for all terminals."),
                "{:?}",
                dump.strings()
            );
            // It is read, and changed here only when he says so.
            d.click("variables.row:PORT").click("variables.value").type_text("9");
            is(&mut d, "PORT", "12");
            d.click("variables.act");
            let text = config.text();
            // The place is a path of this platform, so only its ends are the same everywhere.
            let (before, added) = text
                .rsplit_once("\n[project_variables.")
                .expect("a section of the project");
            assert!(
                added.contains("wsl:Ubuntu:") && added.contains("zookeepr") && added.ends_with("]\nPORT = \"12\"\n"),
                "{before}\n{added}"
            );
            assert_eq!(focus(&mut d), "variables.value");
            d.type_text("3").click("variables.find");
            assert!(config.text().ends_with("PORT = \"123\"\n") && config.text().contains("PORT = \"12\"\n"));
            assert_eq!(sheet(&mut d, Sheet::len), 3);
            d.click("variables.act");
            is(&mut d, "PORT", "12");

            // Refused here, and still here after the other place.
            d.click("variables.add").type_text("TERM").click("variables.find");
            choose_place(&mut d, 0);
            assert_eq!(sheet(&mut d, Sheet::len), 3);
            choose_place(&mut d, 1);
            d.click("variables.add");
            is(&mut d, "TERM", "");
            assert!(d.text_dump().has("TERM is set by zookeepr itself."));

            // A file that cannot be read leaves them to see.
            edit(&mut d, "[variables\n");
            assert!(!d.layout().has_id("variables.add") && !d.layout().has_id("variables.act"));
            edit(&mut d, "[variables]\nPORT = \"5\"\n");
            assert!(d.layout().has_id("variables.add"));
            d.click("variables.row:PORT");
            is(&mut d, "PORT", "5");
        },
    );
}

/// A secret reads `hidden` in the list and in its field until the caret is in it. What a screen reader hears is
/// in `settings.rs`.
#[test]
fn ac_config_27_a_secret_is_covered_until_its_field_is_entered() {
    case(
        "ac_config_27_a_secret_is_covered_until_its_field_is_entered",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "text, interact",
        || {
            let mut d = over("[variables]\nMY_TOKEN = \"hunter2\"\nPORT = \"hunter3\"\n");
            assert!(!d.text_dump().has("hunter2") && d.text_dump().has("hunter3"));
            d.click("variables.find").type_text("hunter");
            assert_eq!(
                sheet(&mut d, Sheet::count),
                "1 of 2 variables",
                "a search does not tell it either"
            );
            d.keys("escape").click("variables.value");
            assert!(d.text_dump().has("hunter2"));
            // The caret is behind the text, wherever the word was pressed.
            d.type_text("x");
            is(&mut d, "MY_TOKEN", "hunter2x");
            d.keys("tab");
            assert!(!d.text_dump().has("hunter2x"));
            // Named as a secret while it is typed.
            d.click("variables.row:PORT").click("variables.name").type_text("_KEY");
            assert!(d.text_dump().has("hunter3"), "the list has what the file does");
            d.click("variables.find");
            assert!(!d.text_dump().has("hunter3"));
        },
    );
}

/// `Paste .env`, and Ctrl+V on the list, bring many in one write, which Undo takes back.
#[test]
fn ac_config_27_a_paste_brings_many_and_says_what_it_left_out() {
    case(
        "ac_config_27_a_paste_brings_many_and_says_what_it_left_out",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact, probe",
        || {
            let mut d = over("[variables]\nPORT = \"1\"\n");
            let config = file(&mut d);
            let before = config.text();
            copy(
                &mut d,
                "# web\r\nexport PORT=2\r\nURL=\"http://a\" # said\r\n\r\nsecret words\r\nNAME='a b'\r\n",
            );
            d.click("variables.paste");
            let after = "[variables]\nPORT = \"2\"\nURL = \"http://a\"\nNAME = \"a b\"\n";
            assert_eq!(config.text(), after);
            assert_eq!(told(&mut d), "2 added, 1 replaced. Left out: line 5.");
            assert!(!d.text_dump().has("secret words"));
            d.click("variables.undo");
            assert_eq!((config.text(), told(&mut d)), (before, "Taken back.".to_owned()));
            d.click("variables.row:PORT").keys("ctrl-v");
            assert_eq!(config.text(), after);
            // In a field it is its text.
            copy(&mut d, "7");
            d.click("variables.value").keys("ctrl-a ctrl-v enter");
            assert!(config.text().contains("PORT = \"7\""));
            copy(&mut d, " ");
            d.click("variables.paste");
            assert!(told(&mut d).starts_with("There is no text to paste. Before that: "));
        },
    );
}

/// The keys: from the place down to the find field, the list and the fields, by letter too, and Escape back out.
#[test]
fn ac_config_27_the_keys_reach_everything() {
    case(
        "ac_config_27_the_keys_reach_everything",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over("[variables]\nALPHA = \"1\"\nBETA = \"2\"\nBOTH = \"3\"\nGAMMA = \"4\"\n");
            d.keys("tab");
            assert_eq!(focus(&mut d), "settings.control:variables");
            d.keys("down").type_text("a");
            assert_eq!(focus(&mut d), "variables.find");
            d.keys("escape down");
            assert_eq!(focus(&mut d), "variables.list");
            is(&mut d, "ALPHA", "1");
            for (key, name) in [
                ("b", "BETA"),
                ("b", "BOTH"),
                ("end", "GAMMA"),
                ("up", "BOTH"),
                ("home", "ALPHA"),
                ("pagedown", "GAMMA"),
                ("down", "GAMMA"),
            ] {
                d.keys(key);
                assert_eq!(fields(&mut d).0, name, "{key}");
            }
            d.keys("enter");
            assert_eq!(focus(&mut d), "variables.value");
            d.keys("escape tab tab tab enter");
            assert_eq!(told(&mut d), "GAMMA removed.");
            assert_eq!(focus(&mut d), "variables.list");
            is(&mut d, "BOTH", "3");
            d.keys("tab enter");
            is(&mut d, "GAMMA", "4");
            d.keys("escape");
            assert!(!open(&mut d));
        },
    );
}

/// Two thousand variables: only the rows one sees are drawn, wherever the list is scrolled to, and End goes to the last.
#[test]
fn ac_config_27_two_thousand_variables_scroll() {
    case(
        "ac_config_27_two_thousand_variables_scroll",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "layout, interact",
        || {
            let lines: String = (0..2000).map(|i| format!("N_{i:04} = \"value {i}\"\n")).collect();
            let mut d = over(&format!("[variables]\n{lines}"));
            assert!(d.text_dump().has("2000 variables"));
            let rows = |d: &mut Driver| {
                let shot = d.layout();
                let rows: Vec<String> = shot
                    .ids_matching("variables.row:")
                    .iter()
                    .map(|r| r.id.clone())
                    .collect();
                rows
            };
            assert!(rows(&mut d).len() <= 14, "{:?}", rows(&mut d));
            let page = d.layout().bounds_of("variables.list").y;
            d.wheel("variables.list", -24.0 * 1000.0);
            let seen = rows(&mut d);
            assert!(
                seen.len() <= 14 && seen.contains(&"variables.row:N_1005".to_owned()),
                "{seen:?}"
            );
            assert_eq!(d.layout().bounds_of("variables.list").y, page, "the page stays");
            d.click("variables.row:N_1005").keys("end");
            is(&mut d, "N_1999", "value 1999");
            assert!(rows(&mut d).contains(&"variables.row:N_1999".to_owned()));
            d.click("variables.find").type_text("1234");
            assert_eq!(rows(&mut d), ["variables.row:N_1234"]);
            d.keys("enter enter").type_text("!").keys("enter");
            assert!(file(&mut d).text().contains("N_1234 = \"value 1234!\""));
        },
    );
}

/// A value of 4,000 characters wraps in its field, scrolls there, and the caret stays in view.
#[test]
fn ac_config_27_a_long_value_scrolls_in_its_field() {
    case(
        "ac_config_27_a_long_value_scrolls_in_its_field",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "layout, interact",
        || {
            let long: String = (0..4000)
                .map(|i| char::from(b'a' + u8::try_from(i % 26).unwrap_or(0)))
                .collect();
            let mut d = over(&format!("[variables]\nLONG = \"{long}\"\n"));
            let field = |d: &mut Driver| d.layout().bounds_of("variables.value");
            let top = field(&mut d);
            assert!(top.h > 500.0, "all its lines are there: {top:?}");
            d.click("variables.name").keys("tab end ctrl-end");
            d.keys("end").type_text("Z");
            let end = field(&mut d);
            assert!((end.h - top.h).abs() < 21.0 && end.y < top.y - 400.0, "{top:?} {end:?}");
            d.keys("ctrl-a").type_text("s").keys("enter");
            is(&mut d, "LONG", "s");
            assert!(field(&mut d).h <= 61.0 && field(&mut d).y >= top.y - 1.0);
        },
    );
}

/// In a narrow window, the smallest one and with large text everything is inside the page.
#[test]
fn ac_config_27_it_fits_narrow_windows() {
    case(
        "ac_config_27_it_fits_narrow_windows",
        Some("AC-CONFIG-27"),
        "s-settings-variables",
        "layout",
        || {
            let mut d = Scenario::new("s-settings-variables").backend(Backend::NoGpu).open();
            // Three lines fit the field, so nothing is there to scroll.
            assert!(!d.layout().has_id("variables.value.scrollbar.thumb"));
            for size in [(1568.0, 853.0), (1029.0, 700.0), (700.0, 600.0), (420.0, 420.0)] {
                resize_to(&mut d, size);
                let shot = d.layout();
                let page = shot.bounds_of("settings.page");
                for id in [
                    "variables.find",
                    "variables.count",
                    "variables.paste",
                    "variables.add",
                    "variables.list",
                ] {
                    // It may be below the edge, where the page scrolls to.
                    let at = shot.id(id).expect(id).bounds;
                    assert!(
                        at.x >= page.x && at.right() <= page.right() + 0.5,
                        "{size:?} {id}: {at:?} {page:?}"
                    );
                }
                for id in ["variables.name", "variables.value", "variables.act"] {
                    // It may be below the edge, where the page scrolls to.
                    let at = shot.id(id).expect(id).bounds;
                    assert!(
                        at.x >= page.x && at.right() <= page.right() + 0.5,
                        "{size:?} {id}: {at:?} {page:?}"
                    );
                    assert!(at.w >= 40.0, "{size:?} {id}: {at:?}");
                }
            }
        },
    );
}

#[test]
fn ac_config_14_golden_s_settings_variables() {
    super::golden("ac_config_14_golden_s_settings_variables", "s-settings-variables");
}

/// The field that is wrong is the one that says so.
#[test]
fn ac_config_27_a_refused_value_is_said_at_its_field() {
    case(
        "ac_config_27_a_refused_value_is_said_at_its_field",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "probe",
        || {
            let mut d = over("[variables]\nA = \"1\"\nB = \"2\"\n");
            file(&mut d).set_read_only(true);
            d.click("variables.value").type_text("0").keys("enter");
            let wrong = |d: &mut Driver| {
                sheet(d, |s| {
                    s.fields()
                        .and_then(|f| f.wrong)
                        .map(|(field, why)| (field, why.to_owned()))
                })
            };
            let (field, why) = wrong(&mut d).expect("not saved");
            assert!(field == Field::Value && why.starts_with("Not saved: "), "{why}");
            file(&mut d).set_read_only(false);
            d.keys("enter enter");
            assert_eq!(wrong(&mut d), None);
            assert!(file(&mut d).text().contains("A = \"10\""));
            d.click("variables.name").keys("ctrl-a").type_text("B").keys("enter");
            assert_eq!(wrong(&mut d), Some((Field::Name, "B is here already.".to_owned())));
        },
    );
}

/// Round 6: what a key or a press leads to is not changed by what the same one goes on to, and the caret is never in
/// the field of another variable than the one it was put into.
#[test]
fn ac_config_27_the_caret_leaves_with_its_variable() {
    case(
        "ac_config_27_the_caret_leaves_with_its_variable",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact, probe",
        || {
            let mut d = over("[variables]\nA = \"1\"\nB = \"2\"\nC = \"3\"\n");
            let config = file(&mut d);
            let before = config.text();
            // Escape on a new one goes back to the list.
            d.click("variables.add").type_text("FOO").keys("escape");
            assert_eq!(focus(&mut d), "variables.list");
            d.type_text("BAR").keys("enter escape");
            assert_eq!(config.text(), before);
            // `Remove` pressed on an empty new one takes away that one alone.
            d.click("variables.add").click("variables.act");
            assert_eq!(config.text(), before);
            // One that somebody takes out while he types goes with what he typed so far.
            d.click("variables.row:A").click("variables.value");
            edit(&mut d, "[variables]\nB = \"2\"\nC = \"3\"\n");
            d.type_text("rest");
            d.keys("tab");
            assert_eq!(config.text(), "[variables]\nB = \"2\"\nC = \"3\"\n");
            // A held Delete is one press, and one `Undo` brings that one back.
            d.click("variables.row:B").keys("delete");
            for _ in 0..3 {
                super::walk::held_key(&mut d, "delete");
            }
            assert_eq!(config.text(), "[variables]\nC = \"3\"\n");
            d.click("variables.undo");
            assert!(config.text().contains("B = \"2\""));
        },
    );
}

/// Round 6: another environment, with the page of a place that is not there, and with something typed.
#[test]
fn ac_config_27_another_environment_changes_nothing_by_itself() {
    case(
        "ac_config_27_another_environment_changes_nothing_by_itself",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact, probe",
        || {
            let mut d = over("[variables]\nPORT = \"1\"\nTAB = \"a\\tb\"\n");
            let config = file(&mut d);
            choose_place(&mut d, 1);
            d.click("variables.add").type_text("MINE").keys("enter").type_text("7");
            // Written at its own place as the page goes.
            d.click("rail.env:native");
            let text = config.text();
            assert!(
                !open(&mut d) && plain(&text).ends_with("src/zookeepr\"]\nMINE = \"7\"\n"),
                "{text}"
            );
            d.click("rail.config").click("settings.category:Environment variables");
            assert!(d.text_dump().has("All terminals") && d.text_dump().has("2 variables"));
            copy(&mut d, "PORT=2\nNEW=1");
            d.click("variables.paste");
            assert_eq!(told(&mut d), "1 added, 1 replaced.");
            d.click("variables.undo");
            assert_eq!(config.text(), text);
            // One with a tab is there to read, and says why.
            d.click("variables.row:TAB").click("variables.value").type_text("x");
            let dump = d.text_dump();
            assert!(dump.has("a\\tb"), "{:?}", dump.strings());
            assert!(dump.has("It has a tab, which cannot be typed here. Change it in config.toml."));
            assert_eq!(config.text(), text);
        },
    );
}
