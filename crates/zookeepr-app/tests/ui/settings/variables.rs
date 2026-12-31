//! The environment variables on the settings page (AC-CONFIG-27), over the scene's own `config.toml`; with a real core they
//! are in `variables.rs`.

use gpui::ClipboardItem;
use zookeepr_app::vm::settings::sheet::{Kind, Sheet};

use super::{read, scene};
use crate::config::{edit, file};
use crate::harness::{Backend, Scenario, case, render::Driver};
use crate::narrow::resize_to;

pub(super) const ADD: &str = "modal.btn:primary";
pub(super) const CANCEL: &str = "modal.btn:cancel";

/// The page at `kind`, over `config`; the variables are those of all terminals.
pub(super) fn over(kind: Kind, config: &str) -> Driver {
    let mut d = scene("s-rail-settings");
    edit(&mut d, config);
    d.click(&format!("settings.category:{}", kind.words().title));
    d
}

pub(super) fn sheet<R>(d: &mut Driver, kind: Kind, f: impl FnOnce(&Sheet) -> R) -> R {
    read(d, |root, cx| f(root.settings().expect("the page").read(cx).sheet(kind)))
}

/// The title of the Edit window with its name and second text; `None` while none is open.
pub(super) fn window(d: &mut Driver) -> Option<[String; 3]> {
    d.frame();
    read(d, |root, cx| {
        let edit = root.edit_modal()?.read(cx).edit();
        let second = edit.second().expect("a second text").now.reveal();
        Some([edit.title().to_owned(), edit.name().to_owned(), second.to_owned()])
    })
}

/// What is wrong in it, at the name and at the second text.
pub(super) fn wrong(d: &mut Driver) -> [Option<String>; 2] {
    read(d, |root, cx| {
        let edit = root.edit_modal().expect("the window").read(cx).edit();
        let second = edit.second().and_then(|second| second.error.clone());
        [edit.error().map(str::to_owned), second]
    })
}

pub(super) fn focus(d: &mut Driver) -> String {
    d.layout().focus().unwrap_or_default().to_owned()
}

/// The chosen row.
pub(super) fn chosen(d: &mut Driver, kind: Kind) -> String {
    sheet(d, kind, |sheet| sheet.line().map(|line| line.name.clone())).unwrap_or_default()
}

pub(super) fn told(d: &mut Driver, kind: Kind) -> String {
    sheet(d, kind, |sheet| sheet.told().map(|told| told.text)).unwrap_or_default()
}

fn copy(d: &mut Driver, text: &str) {
    let item = ClipboardItem::new_string(text.to_owned());
    d.cx.update(|cx| cx.write_to_clipboard(item));
}

pub(super) fn choose_place(d: &mut Driver, at: usize) {
    d.click("settings.control:variables");
    d.click(&format!("settings.option:{at}"));
}

const V: Kind = Kind::Variables;

/// Added, changed and removed: the file has it with the button of the window, and with nothing before it.
#[test]
fn ac_config_27_a_variable_is_added_changed_and_removed() {
    case(
        "ac_config_27_a_variable_is_added_changed_and_removed",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact, probe",
        || {
            let mut d = over(V, "# mine\n");
            let config = file(&mut d);
            assert!(d.text_dump().has("No variables yet.") && d.text_dump().has("0 variables"));
            // Closed by any way but its button, nothing was ever there.
            for close in [CANCEL, "escape", "scrim"] {
                d.click("variables.add");
                assert_eq!(focus(&mut d), "modal.name");
                d.type_text("PORT").keys("tab").type_text("3000");
                assert_eq!(config.text(), "# mine\n");
                match close {
                    "escape" => drop(d.keys("escape")),
                    "scrim" => {
                        let at = d.bounds_now("modal.scrim");
                        d.click_at((at.x + 4.0, at.y + 4.0));
                    }
                    button => drop(d.click(button)),
                }
                assert_eq!((window(&mut d), config.text().as_str()), (None, "# mine\n"));
                assert_eq!(sheet(&mut d, V, Sheet::len), 0);
            }
            d.click("variables.add").type_text("PORT").keys("enter");
            assert_eq!(focus(&mut d), "modal.second");
            d.type_text("3000").keys("shift-enter").type_text("b").keys("enter");
            assert_eq!(window(&mut d), None);
            let text = config.text();
            assert!(
                text.contains("PORT = \"3000\\nb\"") || text.contains("3000\nb"),
                "{text}"
            );
            assert_eq!(
                (focus(&mut d).as_str(), chosen(&mut d, V).as_str()),
                ("variables.add", "PORT")
            );

            // The one of the row, by a double click, Enter and the menu; Ctrl+Enter is the button from anywhere.
            for way in 0..3 {
                match way {
                    0 => drop(d.double_click("variables.row:PORT")),
                    1 => drop(d.click("variables.row:PORT").keys("enter")),
                    _ => {
                        d.right_click("variables.row:PORT");
                        assert_eq!(crate::menus::titles(&mut d), ["Edit…", "Remove"]);
                        crate::menus::choose(&mut d, "entry.edit");
                    }
                }
                let [title, name, _] = window(&mut d).expect("the window");
                assert_eq!((title.as_str(), name.as_str()), ("Edit variable", "PORT"), "{way}");
                d.keys("escape");
                assert_eq!(focus(&mut d), "variables.list");
            }
            d.keys("enter tab ctrl-a").type_text("5").keys("ctrl-enter");
            assert_eq!(config.text(), "# mine\n\n[variables]\nPORT = \"5\"\n");

            // What is wrong stands at its field, once he presses the button.
            d.click("variables.add").type_text("PATH").keys("enter");
            assert_eq!(wrong(&mut d), [None, None]);
            d.keys("enter");
            let why = "PATH is put together by your shell and zookeepr: add to it in your shell's own settings.";
            assert_eq!(wrong(&mut d), [Some(why.to_owned()), None]);
            assert_eq!(focus(&mut d), "modal.name");
            d.type_text("_2").click(ADD);
            assert!(config.text().ends_with("PATH_2 = \"\"\n"));

            // Removed by the menu of its ⋯ and by Delete, and back again.
            d.hover("variables.row:PORT").click("variables.more:PORT");
            crate::menus::choose(&mut d, "entry.remove");
            assert_eq!(told(&mut d, V), "PORT removed.");
            assert!(!config.text().contains("PORT"));
            d.click("variables.undo");
            assert_eq!(
                (chosen(&mut d, V).as_str(), told(&mut d, V).as_str()),
                ("PORT", "Taken back.")
            );
            d.click("variables.row:PATH_2").keys("delete");
            assert_eq!(config.text(), "# mine\n\n[variables]\nPORT = \"5\"\n");
        },
    );
}

/// The project's own and the ones it gets from all terminals, which are read until he says that he wants one here.
#[test]
fn ac_config_27_a_place_shows_the_wider_ones_and_whose_they_are() {
    case(
        "ac_config_27_a_place_shows_the_wider_ones_and_whose_they_are",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact, probe, text",
        || {
            let start = "[variables]\nEDITOR = \"nvim\"\nMY_TOKEN = \"hunter2\"\nPORT = \"12\"\n";
            let mut d = over(V, start);
            let config = file(&mut d);
            choose_place(&mut d, 1);
            assert!(d.text_dump().has("Project zookeepr") && d.text_dump().has("all terminals"));
            d.click("variables.row:PORT").keys("delete");
            assert_eq!(config.text(), start, "it is not this place's");
            d.right_click("variables.row:PORT");
            assert_eq!(crate::menus::ids(&mut d), ["entry.edit"]);
            d.keys("enter");
            assert!(d.text_dump().has("Set for all terminals.") && d.text_dump().has("For project zookeepr"));
            for part in ["modal.name", "modal.second"] {
                d.click(part).type_text("9");
                assert_eq!(focus(&mut d), ADD, "{part} is only read");
            }
            assert_eq!(window(&mut d).expect("the window")[1..], ["PORT", "12"]);
            d.click(ADD);
            assert_eq!(config.text(), start);
            assert_eq!(
                (window(&mut d).expect("the window")[0].as_str(), focus(&mut d).as_str()),
                ("Add variable", "modal.second")
            );
            d.type_text("3").keys("enter");
            let text = config.text();
            // The place is a path of this platform, so only its ends are the same everywhere.
            let added = text.strip_prefix(start).expect("the others as they were");
            assert!(
                added.contains("[project_variables.")
                    && added.contains("zookeepr")
                    && added.ends_with("]\nPORT = \"123\"\n"),
                "{added}"
            );
            assert_eq!(sheet(&mut d, V, Sheet::len), 3);

            // A file that cannot be read leaves them to see, and nothing opens.
            edit(&mut d, "[variables\n");
            assert!(!d.layout().has_id("variables.add"));
            d.double_click("variables.row:PORT");
            assert_eq!(window(&mut d), None);
            edit(&mut d, "[variables]\nPORT = \"5\"\n");
            assert!(d.layout().has_id("variables.add"));
        },
    );
}

/// A secret reads `hidden` in the list and in the window until the caret is in its field. What a screen reader hears is
/// in `settings.rs`.
#[test]
fn ac_config_27_a_secret_is_covered_until_its_field_is_entered() {
    case(
        "ac_config_27_a_secret_is_covered_until_its_field_is_entered",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "text, interact",
        || {
            let mut d = over(V, "[variables]\nMY_TOKEN = \"hunter2\"\nPORT = \"hunter3\"\n");
            assert!(!d.text_dump().has("hunter2") && d.text_dump().has("hunter3"));
            d.click("variables.find").type_text("hunter");
            assert_eq!(
                sheet(&mut d, V, Sheet::count),
                "1 of 2 variables",
                "a search does not tell it either"
            );
            d.keys("escape").double_click("variables.row:MY_TOKEN");
            assert!(d.text_dump().has("hidden"));
            // Another name does not tell it: it is still that one.
            d.keys("ctrl-a").type_text("URL");
            assert!(!d.was_drawn("hunter2"));
            d.click("modal.second");
            assert!(d.text_dump().has("hunter2"));
            // The caret is behind the text, wherever the word was pressed.
            d.type_text("x");
            assert_eq!(window(&mut d).expect("the window")[2], "hunter2x");
            d.keys("tab");
            assert!(!d.text_dump().has("hunter2x"));
            d.keys("escape").double_click("variables.row:PORT");
            // Named as a secret while it is typed.
            assert!(d.text_dump().has("hunter3"));
            d.keys("end").type_text("_KEY").keys("tab tab");
            let field = d.bounds_now("modal.second");
            let seen = d.text_dump();
            assert!(field.h > 0.0 && seen.has("hidden"), "{:?}", seen.strings());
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
            let mut d = over(V, "[variables]\nPORT = \"1\"\n");
            let config = file(&mut d);
            let before = config.text();
            copy(
                &mut d,
                "# web\r\nexport PORT=2\r\nURL=\"http://a\" # said\r\n\r\nsecret words\r\nNAME='a b'\r\n",
            );
            d.click("variables.paste");
            let after = "[variables]\nPORT = \"2\"\nURL = \"http://a\"\nNAME = \"a b\"\n";
            assert_eq!(config.text(), after);
            assert_eq!(told(&mut d, V), "2 added, 1 replaced. Left out: line 5.");
            assert!(!d.text_dump().has("secret words"));
            d.click("variables.undo");
            assert_eq!((config.text(), told(&mut d, V)), (before, "Taken back.".to_owned()));
            d.click("variables.row:PORT").keys("ctrl-v");
            assert_eq!(config.text(), after);
            // The step before is still there to take back.
            copy(&mut d, " ");
            d.click("variables.paste");
            assert!(told(&mut d, V).starts_with("There is no text to paste. 2 added"));
            assert!(d.layout().has_id("variables.undo"));
            // In a field it is its text.
            copy(&mut d, "7");
            d.keys("escape");
            d.click("rail.config").click("settings.category:Environment variables");
            d.double_click("variables.row:PORT").keys("tab ctrl-a ctrl-v enter");
            assert!(config.text().contains("PORT = \"7\""), "{}", config.text());
        },
    );
}

/// The keys: from the place down to the find field and the list, by letter too, and Escape back out.
#[test]
fn ac_config_27_the_keys_reach_everything() {
    case(
        "ac_config_27_the_keys_reach_everything",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over(
                V,
                "[variables]\nALPHA = \"1\"\nBETA = \"2\"\nBOTH = \"3\"\nGAMMA = \"4\"\n",
            );
            d.keys("tab");
            assert_eq!(focus(&mut d), "settings.control:variables");
            d.keys("down").type_text("a");
            assert_eq!(focus(&mut d), "variables.find");
            d.keys("escape down");
            assert_eq!(
                (focus(&mut d).as_str(), chosen(&mut d, V).as_str()),
                ("variables.list", "ALPHA")
            );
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
                assert_eq!(chosen(&mut d, V), name, "{key}");
            }
            d.keys("shift-f10");
            assert_eq!(crate::menus::ids(&mut d), ["entry.edit", "entry.remove"]);
            d.keys("down enter");
            assert_eq!(
                (told(&mut d, V).as_str(), focus(&mut d).as_str()),
                ("GAMMA removed.", "variables.list")
            );
            d.keys("tab");
            assert_eq!(focus(&mut d), "variables.undo");
            d.keys("enter");
            assert_eq!(
                (chosen(&mut d, V).as_str(), focus(&mut d).as_str()),
                ("GAMMA", "variables.list")
            );
            d.keys("shift-tab enter");
            assert_eq!(window(&mut d).expect("the window")[0], "Add variable");
            d.keys("escape");
            assert_eq!(focus(&mut d), "variables.add");
            d.keys("escape");
            assert!(!super::open(&mut d));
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
            let mut d = over(V, &format!("[variables]\n{lines}"));
            assert!(d.text_dump().has("2000 variables"));
            let rows = |d: &mut Driver| {
                let shot = d.layout();
                let rows = shot.ids_matching("variables.row:");
                rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>()
            };
            let list = d.layout().bounds_of("variables.list");
            // As many as there is room for, down to the end of the window.
            assert!(list.h > 480.0, "{list:?}");
            let most = (list.h / 24.0) as usize + 2;
            assert!(rows(&mut d).len() <= most, "{:?}", rows(&mut d));
            d.wheel("variables.list", -24.0 * 1000.0);
            let seen = rows(&mut d);
            assert!(
                seen.len() <= most && seen.contains(&"variables.row:N_1005".to_owned()),
                "{seen:?}"
            );
            assert_eq!(d.layout().bounds_of("variables.list").y, list.y, "the page stays");
            // A row half out of the list is the one a double click opens.
            let half = d.layout().bounds_of("variables.row:N_1010");
            d.wheel("variables.list", -12.0);
            let first = rows(&mut d)[0].clone();
            let at = d.bounds_now(&first);
            d.double_click_at((half.x + 40.0, at.bottom().max(list.y + 4.0) - 3.0));
            assert!(first.ends_with(&window(&mut d).expect("the window")[1]), "{first}");
            d.keys("escape end");
            assert_eq!(chosen(&mut d, V), "N_1999");
            assert!(rows(&mut d).contains(&"variables.row:N_1999".to_owned()));
            d.click("variables.find").type_text("1234");
            assert_eq!(rows(&mut d), ["variables.row:N_1234"]);
            d.keys("enter enter tab end").type_text("!").keys("enter");
            assert!(file(&mut d).text().contains("N_1234 = \"value 1234!\""));
        },
    );
}

/// A value of 4,000 characters wraps in its field, scrolls there with the caret, and the window stays in the app's.
#[test]
fn ac_config_27_a_long_value_scrolls_in_its_field() {
    case(
        "ac_config_27_a_long_value_scrolls_in_its_field",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "layout, interact",
        || {
            let long = "abcdefghij".repeat(400);
            let mut d = over(V, &format!("[variables]\nLONG = \"{long}\"\n"));
            d.double_click("variables.row:LONG");
            let text = |d: &mut Driver| d.layout().bounds_of("modal.second.input");
            let (top, field) = (text(&mut d), d.layout().bounds_of("modal.second"));
            assert!(top.h > 500.0 && field.h < 120.0, "{top:?} {field:?}");
            d.keys("tab");
            let end = text(&mut d);
            assert!(
                end.y < top.y - 400.0 && (end.bottom() - field.bottom()).abs() < 12.0,
                "{end:?} {field:?}"
            );
            for size in [(700.0, 500.0), (420.0, 420.0)] {
                resize_to(&mut d, size);
                let shot = d.layout();
                let buttons = shot.bounds_of(ADD);
                assert!(
                    buttons.bottom() <= size.1 && buttons.right() <= size.0,
                    "{size:?} {buttons:?}"
                );
            }
            d.keys("ctrl-a").type_text("s").keys("enter");
            assert!(file(&mut d).text().contains("LONG = \"s\""));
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
            }
        },
    );
}

#[test]
fn ac_config_14_golden_s_settings_variables() {
    super::golden("ac_config_14_golden_s_settings_variables", "s-settings-variables");
}

#[test]
fn ac_config_14_golden_s_settings_variable() {
    super::golden("ac_config_14_golden_s_settings_variable", "s-settings-variable");
}

/// While the window is open the file changes, the environment does, or the file cannot be written.
#[test]
fn ac_config_27_the_window_writes_to_the_one_it_was_opened_for() {
    case(
        "ac_config_27_the_window_writes_to_the_one_it_was_opened_for",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact, probe",
        || {
            let mut d = over(V, "[variables]\nA = \"1\"\nB = \"2\"\nTAB = \"a\\tb\"\n");
            let config = file(&mut d);
            // Another one is chosen by now, and its value is another: neither matters.
            d.double_click("variables.row:A").keys("ctrl-a").type_text("AA");
            edit(&mut d, "[variables]\nA = \"one\"\nB = \"2\"\nTAB = \"a\\tb\"\n");
            d.click(ADD);
            assert!(config.text().contains("AA = \"one\""), "{}", config.text());
            d.double_click("variables.row:B").keys("tab end").type_text("0");
            edit(&mut d, "[variables]\nAA = \"one\"\nTAB = \"a\\tb\"\n");
            let before = config.text();
            d.click(ADD);
            assert_eq!(wrong(&mut d)[0].as_deref(), Some("B is no longer in config.toml."));
            assert_eq!(
                (window(&mut d).expect("the window")[2].as_str(), config.text()),
                ("20", before)
            );
            d.keys("escape").double_click("variables.row:AA").keys("tab end");
            config.set_read_only(true);
            d.type_text("0").keys("enter");
            assert!(
                wrong(&mut d)[0]
                    .as_deref()
                    .is_some_and(|why| why.starts_with("Not saved: "))
            );
            config.set_read_only(false);
            d.keys("ctrl-enter");
            assert!(window(&mut d).is_none() && config.text().contains("AA = \"one0\""));
            // One with a tab is there to read, and says why.
            d.double_click("variables.row:TAB");
            let dump = d.text_dump();
            assert!(dump.has("a\\tb"), "{:?}", dump.strings());
            assert!(dump.has("It has a tab, which cannot be typed here. Change it in config.toml."));
        },
    );
}
