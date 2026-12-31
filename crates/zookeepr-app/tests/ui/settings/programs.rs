//! The user's own programs on the settings page (AC-CONFIG-28), over the scene's own `config.toml`.

use zookeepr_app::vm::settings::sheet::Kind;

use super::open;
use super::variables::{ADD, chosen, over, told, window, wrong};
use crate::config::file;
use crate::harness::case;

const P: Kind = Kind::Programs;

const TWO: &str = "# mine\n[[programs]]\nname = \"lazygit\"\ncommand = \"lazygit\" # git\n\n[[programs]]\nname = \"Dev server\"\ncommand = [\"npm\", \"run\", \"dev\"]\n\n[keys]\n\"program.lazygit\" = \"Ctrl+Shift+6\"\n";

/// Each is one entry of the file, whose other text stays; its shortcut goes with its name and comes back with `Undo`.
#[test]
fn ac_config_28_a_program_is_added_changed_and_removed() {
    case(
        "ac_config_28_a_program_is_added_changed_and_removed",
        Some("AC-CONFIG-28"),
        "s-rail-settings",
        "interact, probe",
        || {
            let mut d = over(P, TWO);
            let config = file(&mut d);
            let shown = d.text_dump();
            assert!(shown.has("2 programs") && shown.has("npm run dev"));
            assert_eq!(chosen(&mut d, P), "lazygit", "in the file's order");
            assert!(!d.layout().has_id("programs.paste") && d.layout().has_id("programs.icon:lazygit"));

            // An icon and a colour, and the name: the rest of the entry stays as it is.
            d.double_click("programs.row:lazygit").keys("ctrl-a").type_text("Git");
            let shot = d.layout();
            let icon = shot.ids_matching("modal.icon:");
            let icon = icon.get(3).expect("the icons").id.clone();
            let color = shot.ids_matching("modal.color:");
            let color = color.get(2).expect("the colours").id.clone();
            d.click(&icon).click(&color);
            assert_eq!(config.text(), TWO);
            d.click(ADD);
            let text = config.text();
            assert!(
                text.contains("name = \"Git\"") && text.contains("\"program.Git\" = \"Ctrl+Shift+6\""),
                "{text}"
            );
            assert!(text.starts_with("# mine\n") && text.contains("# git"));
            assert!(text.contains("icon = \"U+") && text.contains("color = \""), "{text}");

            // It comes back with all it had.
            d.click("programs.row:Git").keys("delete");
            assert_eq!(told(&mut d, P), "Git removed.");
            assert!(!config.text().contains("Git") && !config.text().contains("Ctrl+Shift+6"));
            d.click("programs.undo");
            assert_eq!(chosen(&mut d, P), "Git");
            let back = config.text();
            for had in ["\"program.Git\" = \"Ctrl+Shift+6\"", "icon = \"U+", "color = \""] {
                assert!(back.contains(had), "{back}");
            }

            // What is wrong is said at its field and not written.
            d.click("programs.add")
                .type_text("Dev server")
                .keys("enter")
                .type_text("htop \"")
                .keys("enter");
            assert_eq!(
                wrong(&mut d)[1].as_deref(),
                Some("The command has a quote that is not closed.")
            );
            d.keys("backspace enter");
            assert_eq!(
                wrong(&mut d)[0].as_deref(),
                Some("There is a program called Dev server already.")
            );
            assert_eq!(config.text(), back);
            d.keys("ctrl-a").type_text("htop").keys("enter");
            assert_eq!(window(&mut d), None);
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
            let mut d = over(P, "");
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

#[test]
fn ac_config_14_golden_s_settings_program() {
    super::golden("ac_config_14_golden_s_settings_program", "s-settings-program");
}
