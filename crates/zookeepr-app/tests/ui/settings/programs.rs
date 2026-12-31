//! The user's own programs on the settings page (AC-CONFIG-28), over the scene's own `config.toml`.

use zookeepr_app::vm::settings::sheet::{Kind, Sheet};

use super::{open, read, scene};
use crate::config::{edit, file};
use crate::harness::{case, render::Driver};

const TWO: &str = "# mine\n[[programs]]\nname = \"lazygit\"\ncommand = \"lazygit\" # git\n\n[[programs]]\nname = \"Dev server\"\ncommand = [\"npm\", \"run\", \"dev\"]\n\n[keys]\n\"program.lazygit\" = \"Ctrl+Shift+6\"\n";

fn over(config: &str) -> Driver {
    let mut d = scene("s-rail-settings");
    edit(&mut d, config);
    d.click("settings.category:Programs");
    d
}

fn sheet<R>(d: &mut Driver, f: impl FnOnce(&Sheet) -> R) -> R {
    read(d, |root, cx| {
        f(root.settings().expect("the page").read(cx).sheet(Kind::Programs))
    })
}

fn fields(d: &mut Driver) -> (String, String) {
    sheet(d, |sheet| {
        let fields = sheet.fields().expect("a chosen one");
        (fields.name.to_owned(), fields.value.to_owned())
    })
}

fn wrong(d: &mut Driver) -> Option<String> {
    sheet(d, |sheet| sheet.fields()?.wrong.map(|(_, why)| why.to_owned()))
}

/// Each is one entry of the file, whose other text stays; its shortcut goes with its name and comes back with `Undo`.
#[test]
fn ac_config_28_a_program_is_added_changed_and_removed() {
    case(
        "ac_config_28_a_program_is_added_changed_and_removed",
        Some("AC-CONFIG-28"),
        "s-rail-settings",
        "interact, probe",
        || {
            let mut d = over(TWO);
            let config = file(&mut d);
            let shown = d.text_dump();
            assert!(
                shown.has("2 programs") && shown.has("npm run dev"),
                "in the file's order"
            );
            assert_eq!(fields(&mut d).0, "lazygit");
            assert!(!d.layout().has_id("programs.paste"));

            d.click("programs.name").keys("ctrl-a").type_text("Git").keys("tab");
            assert!(
                config.text().contains("name = \"Git\"")
                    && config.text().contains("\"program.Git\" = \"Ctrl+Shift+6\"")
            );
            assert!(config.text().starts_with("# mine\n") && config.text().contains("# git"));
            d.type_text(" 'my repo'").keys("enter");
            assert_eq!(fields(&mut d), ("Git".to_owned(), "lazygit \"my repo\"".to_owned()));

            d.click("programs.act");
            let told = sheet(&mut d, |s| s.told().map(|t| t.text.clone()));
            assert_eq!(told.as_deref(), Some("Git removed."));
            assert!(
                !config.text().contains("Git") && !config.text().contains("Ctrl+Shift+6"),
                "{}",
                config.text()
            );
            d.click("programs.undo");
            assert!(
                config.text().contains("\"program.Git\" = \"Ctrl+Shift+6\""),
                "{}",
                config.text()
            );
            assert_eq!(fields(&mut d).0, "Git");

            // What is wrong is said and not written.
            let before = config.text();
            d.click("programs.add").type_text("Dev server").keys("enter");
            assert_eq!(wrong(&mut d).as_deref(), Some("Dev server is here already."));
            d.keys("ctrl-a")
                .type_text("htop")
                .keys("enter")
                .type_text("htop \"")
                .keys("enter");
            assert_eq!(
                wrong(&mut d).as_deref(),
                Some("The command has a quote that is not closed.")
            );
            assert_eq!(config.text(), before);
            d.keys("backspace enter");
            assert!(
                config.text().contains("name = \"htop\"\ncommand = \"htop\""),
                "{}",
                config.text()
            );
            d.keys("escape");
            assert!(!open(&mut d));

            // The menu of a new tab has it at once.
            d.keys("ctrl-shift-t");
            assert!(d.text_dump().has("htop") && d.text_dump().has("Dev server"));
        },
    );
}

/// The search of the settings finds the page by its name, and the list has its own.
#[test]
fn ac_config_28_the_page_is_found_by_its_name() {
    case(
        "ac_config_28_the_page_is_found_by_its_name",
        Some("AC-CONFIG-28"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over("");
            assert!(d.text_dump().has("No programs yet."));
            d.click("settings.search").type_text("programs");
            assert!(d.layout().has_id("programs.list"));
            d.keys("ctrl-a").type_text("volume");
            assert!(!d.layout().has_id("programs.list") && !d.layout().has_id("variables.list"));
        },
    );
}

#[test]
fn ac_config_14_golden_s_settings_programs() {
    super::golden("ac_config_14_golden_s_settings_programs", "s-settings-programs");
}
