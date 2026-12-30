//! The category Notifications (AC-CONFIG-23): what stands there for each of the four choices, and what one row with two
//! values does.

use super::*;
use zookeepr_app::vm::config::keys::SHOWS;
use zookeepr_app::vm::settings::Section;
use zookeepr_app::vm::settings::catalog::{TOLD, TOLD_SOUND, shown_by};

fn section(page: &Page) -> &Section {
    let found = page.sections.iter().find(|section| section.title == "Notifications");
    found.expect("the category")
}

/// Each row as `id: labels of its controls`.
fn stands(show: &str) -> Vec<String> {
    let page = page(&format!("[notify]\nshow = \"{show}\"\n"));
    let row = |row: &Row| format!("{}: {}", row.id, labels(row).join(", "));
    section(&page).rows.iter().map(row).collect()
}

/// Nothing that decides nothing now is there.
#[test]
fn each_choice_has_what_counts_with_it() {
    let sounds = [
        "notify.sound_volume: 100%",
        "notify.asks: Owl, Play, On",
        "notify.done: Zookeeper's keys, Play, On",
        "notify.failed: Turtle, Play, On",
        "notify.commands: On",
    ];
    let with = |first: &str, rest: &[&str]| -> Vec<String> {
        let first = format!("notify.show: {first}");
        std::iter::once(first)
            .chain(rest.iter().map(|&row| row.to_owned()))
            .collect()
    };
    assert_eq!(stands("zookeepr"), with("zookeepr", &sounds));
    assert_eq!(stands("sound"), with("Only sound", &sounds));
    let switches = [
        "notify.asks: On",
        "notify.done: On",
        "notify.failed: On",
        "notify.commands: On",
    ];
    assert_eq!(stands("system"), with("System", &switches));
    assert_eq!(stands("off"), with("Off", &[]));
}

#[test]
fn the_rows_say_what_the_spec_says() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table = std::fs::read_to_string(path).expect("ui-spec").parse().expect("parses");
    let copy = |key: &str| spec["copy"][key].clone();
    let labels: Vec<_> = SHOWS.iter().map(|(_, label)| *label).collect();
    assert_eq!(copy("notify_show"), Value::from(labels));
    assert_eq!(copy("settings_told"), Value::from(TOLD));
    assert_eq!(copy("settings_told_sound"), Value::from(TOLD_SOUND.trim_start()));
    use zookeepr_app::vm::config::Show;
    let said = [
        shown_by(Show::Zookeepr, NativeOs::Windows, true),
        shown_by(Show::Zookeepr, NativeOs::Linux, false),
        shown_by(Show::System, NativeOs::Windows, true),
        shown_by(Show::System, NativeOs::Linux, true),
        shown_by(Show::Sound, NativeOs::Linux, false),
        shown_by(Show::Off, NativeOs::Linux, false),
    ];
    assert_eq!(copy("settings_show"), Value::from(said.to_vec()));

    let about = |show: &str, id: &str| {
        let page = page(&format!("[notify]\nshow = \"{show}\"\n"));
        row(&page, id).about.clone().expect("a line")
    };
    assert_eq!(about("system", "notify.show"), said[2]);
    assert_eq!(about("system", "notify.commands"), "Over 30 seconds.");
    assert_eq!(
        about("sound", "notify.commands"),
        format!("Over 30 seconds.{TOLD_SOUND}")
    );
    let page = page("");
    let headed = section(&page).rows.iter().filter(|row| row.group == Some(TOLD));
    assert_eq!(headed.count(), 4);
}

/// The first row chooses; what is chosen already asks for nothing.
#[test]
fn the_first_row_chooses_who_shows_them() {
    let page = page("[notify]\nshow = \"system\"\n");
    let Some(Act::Select(choices)) = &row(&page, "notify.show").cells[0].act else {
        panic!("a select box");
    };
    let acts: Vec<_> = choices.iter().map(|choice| Some(choice.act.clone())).collect();
    let to = |value: &str| set("notify.show", value);
    assert_eq!(acts, [to("zookeepr"), Some(Act::Keep), to("sound"), to("off")]);
    assert!(row(&page, "notify.show").reset.is_some());
}

/// `Reset` of a row with two values is there for either, and takes both back; a wrong sound is told at its row, which also
/// comes into view for it.
#[test]
fn a_row_with_two_values_resets_and_tells_both() {
    for text in [
        "asks = false",
        "sound_asks = \"owl\"\nasks = false",
        "sound_asks = \"peanut\"",
    ] {
        let page = page(&format!("[notify]\n{text}\n"));
        let reset = row(&page, "notify.asks").reset.clone().expect("a Reset");
        assert_eq!(
            reset.act,
            Some(Act::Reset(["notify.asks", "notify.sound_asks"])),
            "{text}"
        );
        assert_eq!(reset.name, "Reset An agent waits for you");
        assert!(row(&page, "notify.done").reset.is_none());
    }
    let wrong = page("[notify]\nsound_done = \"moo\"\n");
    assert!(row(&wrong, "notify.done").problem.is_some());
    let mut shown = Shown::new(page(""), Some("Usage"));
    assert!(shown.reveal("notify.sound_done"));
    assert_eq!(shown.category(), "Notifications");
    let first = Some("settings.control:notify.sound_done");
    assert_eq!(shown.stand_in("settings.reset:notify.done"), first);
    assert_eq!(shown.stand_in("settings.play:notify.sound_done"), first);
}

/// AC-CONFIG-16: a choice is found though it is not the one in force; what is not there is not found.
#[test]
fn a_search_finds_a_choice_that_is_not_in_force() {
    let mut shown = Shown::new(page("[notify]\nshow = \"off\"\n"), None);
    shown.search("only sound");
    assert_eq!(in_view(&shown), ["notify.show"]);
    shown.search("volume");
    assert!(in_view(&shown).is_empty());
    shown.search("tell me when");
    assert!(in_view(&shown).is_empty());
}
