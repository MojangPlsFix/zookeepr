//! The environments on the settings page.

use super::*;

/// The environments found, and those the list still names, each with its own switch. A distro goes by its name in any
/// case, as in the rail.
#[test]
fn environments_show_as_switches() {
    let page = page("[environments]\nhidden = [\"wsl:Gone\", \"wsl:arch\", \"wsl:gone\"]\n");
    let rows: Vec<_> = page
        .rows()
        .filter_map(|row| Some((row.id.strip_prefix("environments.hidden:")?, row)))
        .collect();
    let ids: Vec<&str> = rows.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, ["wsl:Ubuntu", "wsl:Arch", "wsl:Gone"]);
    let missing = Some("Not found on this computer.");
    // The core of Arch is of another version.
    let old = Some("Runs zookeepr 0.1.0-alpha.5 until Restart core.");
    for ((id, row), (title, shown, about)) in
        rows.into_iter()
            .zip([("Ubuntu", true, None), ("Arch", false, old), ("Gone", false, missing)])
    {
        let cell = &row.cells[0];
        assert_eq!((row.title.as_str(), row.about.as_deref()), (title, about));
        assert_eq!(cell.label, if shown { "Shown" } else { "Hidden" });
        assert_eq!(cell.look, Look::Switch(shown));
        assert_eq!(cell.name, format!("Show {title}"));
        let act = Act::Show {
            id: id.to_owned(),
            shown: !shown,
        };
        assert_eq!(cell.act, Some(act));
    }
    assert!(row(&page, "environments.hidden").reset.is_some());
}

/// Shown, a distro leaves the list however often and in whatever case it is there; hidden, it is there once.
#[test]
fn showing_an_environment_takes_every_way_it_is_listed() {
    let listed = |ids: &[&str]| Environments {
        looks: Default::default(),
        hidden: ids.iter().map(|id| (*id).to_owned()).collect(),
    };
    let set = |ids: &[&str]| Edit::Set(ids.to_vec().into());
    let hidden = listed(&["wsl:ubuntu", "Ubuntu", "wsl:Ubuntu", "wsl:Arch"]);
    assert_eq!(hidden.show("wsl:Ubuntu", true), set(&["Ubuntu", "wsl:Arch"]));
    assert_eq!(hidden.show("wsl:UBUNTU", false), Edit::Keep);
    assert_eq!(
        hidden.show("ubuntu", true),
        Edit::Keep,
        "no distro id: as it is written"
    );
    assert_eq!(
        listed(&["wsl:Arch"]).show("wsl:Ubuntu", false),
        set(&["wsl:Arch", "wsl:Ubuntu"])
    );
}

/// AC-CONFIG-22: a distro the user has not added has `Add` alone, under the sentence that says what adding does; an added one
/// has its switch and `Remove`. Both work while the file is broken, which does not hold them, and the focus stays on the row
/// whose button did it.
#[test]
fn distros_are_added_and_removed_on_the_page() {
    let debian = ["wsl:Debian".to_owned()];
    let act = |page: &Page, stop: &str| page.cell(stop).and_then(|cell| cell.act.clone());
    let distro = |id: &str, add| Some(Act::Distro { id: id.into(), add });
    for text in [
        "[environments]\nhidden = [\"wsl:Debian\", \"wsl:Gone\"]\n",
        "[environments",
    ] {
        let page = page_offering(text, &[], &debian);
        assert_eq!(act(&page, "settings.distro.add:wsl:Debian"), distro("wsl:Debian", true));
        assert_eq!(act(&page, "settings.distro.remove:wsl:Arch"), distro("wsl:Arch", false));
        assert_eq!(act(&page, "settings.distro.add:wsl:Arch"), None);
    }
    let page = page_offering(
        "[environments]\nhidden = [\"wsl:Debian\", \"wsl:Gone\"]\n",
        &[],
        &debian,
    );
    let offered = row(&page, "environments.hidden:wsl:Debian");
    assert_eq!((offered.about.as_deref(), offered.cells.len()), (Some("Not added."), 1));
    assert_eq!(offered.reset, None);
    let gone = row(&page, "environments.hidden:wsl:Gone");
    assert_eq!(gone.about.as_deref(), Some("Not found on this computer."));
    assert_eq!(gone.reset, None, "nothing of it is there to remove");
    // The row that comes in its place has the same id.
    let shown = Shown::new(page, Some("Environments"));
    for (gone, there) in [
        ("settings.distro.remove:wsl:Debian", "settings.distro.add:wsl:Debian"),
        (
            "settings.distro.add:wsl:Ubuntu",
            "settings.control:environments.hidden:wsl:Ubuntu",
        ),
    ] {
        assert_eq!(shown.stand_in(gone), Some(there));
    }
}
