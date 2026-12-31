//! The app's version on the settings page: its row (AC-CONFIG-18) and the foot of the page (AC-CONFIG-19).

use super::*;

/// AC-CONFIG-18: the version's row offers a newer release and asks for one; a build without updates has no button.
#[test]
fn the_version_has_its_buttons() {
    let page = page("");
    let version = row(&page, "app.check_updates:version");
    assert_eq!(version.title, "Version 0.1.0-alpha.6");
    assert_eq!(version.about.as_deref(), Some("0.1.0-alpha.7 is available."));
    let acts: Vec<_> = version
        .cells
        .iter()
        .map(|c| (c.label.as_str(), c.act.clone()))
        .collect();
    assert_eq!(
        acts,
        [
            ("Update now", Some(Act::Update(update::Action::Update))),
            ("Check now", Some(Act::Run("update.check"))),
        ]
    );
    assert_eq!(
        page.cell("settings.control:app.check_updates:version"),
        Some(&version.cells[1])
    );
    // Once the update runs its button is gone, and the focus is on the row's other one.
    let shown = Shown::new(page.clone(), None);
    let gone = "settings.update:app.check_updates:version";
    assert_eq!(shown.stand_in(gone), Some(gone), "its row's first");
}

/// AC-CONFIG-18: what is new in this version has a quiet button there, unless the row is about a newer one.
#[test]
fn the_versions_row_leads_to_its_news() {
    let mut about = about();
    let page = |line: Line, about: &About| {
        let config = Config::default();
        Page::build(&Input {
            os: NativeOs::Windows,
            own_notices: true,
            places: &[Spot::default()],
            place: "",
            variables: Data::default(),
            config: &config,
            is_set: &|_| false,
            problems: &[],
            broken: None,
            distros: &[],
            offered: &[],
            servers: &[],
            pc: None,
            actions: &ACTIONS,
            keymap: &Keymap::defaults(),
            version: &line,
            editor: None,
            about,
        })
    };
    let news = "settings.news:app.check_updates:version";
    let current = Line {
        newer: false,
        action: None,
        ..version()
    };
    let quiet = page(current, &about);
    let cell = quiet.cell(news).expect("the button");
    assert_eq!((cell.label.as_str(), cell.look), ("What's new", Look::Button));
    let release = "https://github.com/MojangPlsFix/zookeepr/releases/tag/v0.1.0-alpha.6";
    assert_eq!(cell.act, Some(Act::Open(release.to_owned())));
    // An update that runs has no button, and none takes its place.
    let updating = Line {
        action: None,
        ..version()
    };
    assert_eq!(page(updating, &about).cell(news), None);
    about.dev = true;
    let dev = page(Line::development("0.1.0-alpha.6"), &about);
    assert_eq!(labels(row(&dev, "app.check_updates:version")), ["What's new"]);
}

/// AC-CONFIG-19: the version copies more than it shows, and no name of the user's.
#[test]
fn the_version_at_the_foot_copies_itself() {
    let page = page("");
    assert_eq!(page.foot.lines, ["zookeepr 0.1.0-alpha.6", "583a4657 · Windows 11"]);
    assert_eq!(page.foot.cell.label, "zookeepr 0.1.0-alpha.6 · 583a4657");
    let text = "zookeepr 0.1.0-alpha.6 · build 583a4657 · Windows 11 26100 · core in WSL 0.1.0-alpha.5";
    let act = page.cell("settings.about").and_then(|cell| cell.act.clone());
    assert_eq!(act, Some(Act::Copy(text.to_owned())));
    // In a narrow page it stands below the rows and their headings, or the one line of a search without a row.
    let mut shown = Shown::new(page, Some("Log"));
    assert_eq!(shown.lines_in_view(), 4);
    shown.search("no such thing");
    assert_eq!(shown.lines_in_view(), 1);
    assert_eq!(
        shown.controls().collect::<Vec<_>>(),
        ["settings.about", "settings.close"]
    );
}
