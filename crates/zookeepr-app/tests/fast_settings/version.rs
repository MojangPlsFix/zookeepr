//! The app's version on the settings page: its row (AC-CONFIG-18) and the last line (AC-CONFIG-19).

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

/// AC-CONFIG-19: the last line of every category: it copies itself without a name of the user's, and leads to the release.
#[test]
fn the_footer_copies_the_version_and_leads_to_its_news() {
    let page = page("");
    let act = |id: &str| page.cell(id).unwrap_or_else(|| panic!("no {id}")).act.clone();
    let text = "zookeepr 0.1.0-alpha.6 · build 583a4657 · Windows 11 26100 · core in WSL 0.1.0-alpha.5";
    assert_eq!(act("settings.about"), Some(Act::Copy(text.to_owned())));
    let release = "https://github.com/MojangPlsFix/zookeepr/releases/tag/v0.1.0-alpha.6";
    assert_eq!(act("settings.news"), Some(Act::Open(release.to_owned())));
    // A search that finds nothing leaves it below its one line; a category's rows have their heading.
    let mut shown = Shown::new(page.clone(), Some("Log"));
    assert_eq!(shown.lines_in_view(), 4);
    shown.search("no such thing");
    assert_eq!(shown.lines_in_view(), 1);
    assert_eq!(
        shown.controls().collect::<Vec<_>>(),
        ["settings.about", "settings.news", "settings.close"]
    );
}
