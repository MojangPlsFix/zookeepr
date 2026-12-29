use serde_json::json;

use super::*;

fn registered(name: &str, guid: &str) -> Registered {
    Registered {
        name: name.into(),
        guid: guid.into(),
        setting_up: false,
    }
}

fn known(name: &str, guid: Option<&str>, state: EnvState) -> Distro {
    Distro {
        name: name.into(),
        state,
        guid: guid.map(Into::into),
    }
}

fn added(name: &str, guid: Option<&str>) -> Added {
    Added::of(&known(name, guid, EnvState::Stopped))
}

fn changes(left: &[&str], new: &[&str], set_up: &[&str], offered: bool) -> Changes {
    let owned = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect();
    Changes {
        left: owned(left),
        new: owned(new),
        set_up: owned(set_up),
        offered,
    }
}

fn names(distros: &[Distro]) -> Vec<&str> {
    distros.iter().map(|d| d.name.as_str()).collect()
}

/// AC-RAIL-30: what discovery finds is offered, and only what the user added is an environment: by its registration, so
/// that a renamed distro stays and another one under its name does not come in.
#[test]
fn only_what_was_added_is_an_environment() {
    let found = vec![
        known("Ubuntu", Some("{u}"), EnvState::Connected),
        known("Debian-12", Some("{D}"), EnvState::Stopped),
        known("Arch", Some("{a2}"), EnvState::Connected),
        known("Old", None, EnvState::Connected),
    ];
    let mut list = DistroList::found(found, vec!["Arch".into()]);
    assert_eq!((list.distros().len(), list.offered().len()), (0, 4));
    assert!(list.setting_up("arch"));
    let mut saved = [
        added("Debian", Some("{d}")),
        added("Arch", Some("{a}")),
        added("old", Some("{o}")),
    ];
    list.take_added(&mut saved);
    assert_eq!(names(list.distros()), ["Debian-12", "Old"]);
    assert_eq!(names(list.offered()), ["Ubuntu", "Arch"]);
    assert_eq!(saved[0].name, "Debian-12", "it is kept under its new name");
    assert_eq!(saved[1], added("Arch", Some("{a}")));
}

#[test]
fn the_user_adds_one_and_takes_it_out_again() {
    let mut list = DistroList::found(vec![known("Ubuntu", None, EnvState::Connected)], Vec::new());
    assert_eq!(list.add("Arch"), None);
    assert_eq!(list.add("ubuntu").map(|d| d.name.as_str()), Some("Ubuntu"));
    assert_eq!((names(list.distros()), list.offered().len()), (vec!["Ubuntu"], 0));
    assert_eq!(list.add("Ubuntu"), None, "it is added");
    assert_eq!(list.remove("UBUNTU").map(|d| d.name.as_str()), Some("Ubuntu"));
    assert_eq!((list.distros().len(), names(list.offered())), (0, vec!["Ubuntu"]));
    assert_eq!(list.remove("Ubuntu"), None);
}

/// AC-RAIL-23: a reading with the same registrations changes nothing; a new one is only offered; a gone one leaves, from the
/// saved ones too; a known one keeps its state.
#[test]
fn a_new_distro_is_offered_and_a_gone_one_leaves() {
    let mut list = DistroList::from(vec![known("Ubuntu", Some("{a}"), EnvState::Connected)]);
    let mut saved = vec![added("Ubuntu", Some("{a}"))];
    assert_eq!(
        list.register(&[registered("Ubuntu", "{A}")], &mut saved),
        Changes::default()
    );

    let now = [registered("Debian", "{d}"), registered("Ubuntu", "{a}")];
    assert_eq!(list.register(&now, &mut saved), changes(&[], &[], &[], true));
    assert_eq!(list.distros(), [known("Ubuntu", Some("{a}"), EnvState::Connected)]);
    assert_eq!(list.offered(), [known("Debian", Some("{d}"), EnvState::Stopped)]);
    assert_eq!(list.register(&now, &mut saved), Changes::default());

    assert_eq!(
        list.register(&[registered("Debian", "{d}")], &mut saved),
        changes(&["Ubuntu"], &[], &[], false)
    );
    assert_eq!((list.distros().len(), saved.len()), (0, 0));
    assert_eq!(list.register(&[], &mut saved), changes(&[], &[], &[], true));
    assert!(list.offered().is_empty());
}

#[test]
fn a_later_query_sets_one_distros_state() {
    let mut list = DistroList::from(vec![
        known("Ubuntu", None, EnvState::Connected),
        known("Arch", None, EnvState::Connected),
    ]);
    list.set_state("Arch", EnvState::Stopped);
    assert_eq!(
        list.distros(),
        [
            known("Ubuntu", None, EnvState::Connected),
            known("Arch", None, EnvState::Stopped),
        ]
    );
}

/// AC-RAIL-23: the same name with another GUID is another distro, which nobody added. One found without a GUID is the same
/// distro once the registry gives one, and is saved with it.
#[test]
fn a_name_registered_again_is_a_new_distro() {
    let mut list = DistroList::from(vec![
        known("Ubuntu", Some("{a}"), EnvState::Connected),
        known("Arch", None, EnvState::Connected),
    ]);
    let mut saved = vec![added("Ubuntu", Some("{a}")), added("Arch", None)];
    let now = [registered("Ubuntu", "{b}"), registered("arch", "{c}")];
    assert_eq!(list.register(&now, &mut saved), changes(&["Ubuntu"], &[], &[], true));
    assert_eq!(list.distros(), [known("Arch", Some("{c}"), EnvState::Connected)]);
    assert_eq!(list.offered(), [known("Ubuntu", Some("{b}"), EnvState::Stopped)]);
    assert_eq!(saved, [added("Arch", Some("{c}"))]);
}

/// AC-RAIL-23: a distro that is renamed while the app runs stays added, and so does a saved one that discovery could not
/// list at the start.
#[test]
fn an_added_distro_is_known_by_its_registration() {
    let mut list = DistroList::from(vec![known("Ubuntu", Some("{a}"), EnvState::Connected)]);
    let mut saved = vec![added("Ubuntu", Some("{a}")), added("Debian", Some("{d}"))];
    let now = [registered("Work", "{a}"), registered("Debian", "{d}")];
    assert_eq!(
        list.register(&now, &mut saved),
        changes(&["Ubuntu"], &["Work", "Debian"], &[], false)
    );
    assert_eq!(names(list.distros()), ["Work", "Debian"]);
    assert_eq!(saved, [added("Work", Some("{a}")), added("Debian", Some("{d}"))]);
}

/// AC-RAIL-23: an added distro in its first-run setup is reported as set up once that ends, once; an offered one never.
#[test]
fn a_first_run_setup_ends_once() {
    let mut list = DistroList::default();
    let mut saved = Vec::new();
    let setting_up = |name: &str| Registered {
        setting_up: true,
        ..registered(name, name)
    };
    let both = [setting_up("Ubuntu"), setting_up("Arch")];
    assert_eq!(list.register(&both, &mut saved), changes(&[], &[], &[], true));
    list.add("Ubuntu").expect("offered");
    assert!(list.setting_up("ubuntu"));
    assert_eq!(list.register(&both, &mut saved), Changes::default());
    let ended = [registered("Ubuntu", "Ubuntu"), registered("Arch", "Arch")];
    assert_eq!(list.register(&ended, &mut saved), changes(&[], &[], &["Ubuntu"], false));
    assert!(!list.setting_up("Ubuntu"));
    assert_eq!(list.register(&ended, &mut saved), Changes::default());
}

/// AC-RAIL-30: of the distros of an older app those stay that the user had in use. One that merely ran while that app did, a
/// stopped one and one it never met are offered.
#[test]
fn what_the_user_had_in_use_stays() {
    let arch = known("Arch", Some("{a}"), EnvState::Connected);
    let nothing = Content::default();
    let content = |text: serde_json::Value| serde_json::from_value::<Content>(text).expect("a snapshot");
    let project = content(json!({"projects": [{"id": "p_00000001", "name": "x", "kind": "git", "root": "/x"}]}));
    let tab = content(json!({"tabs": [{
        "id": "t_00000001", "title": "x", "env": "wsl:Arch", "cwd": "/", "kind": "shell", "harness": null,
        "running": false, "persistence": "durable", "sessions": 0,
    }]}));
    let ui = |text: serde_json::Value| serde_json::from_value::<UiState>(text).expect("ui.json");
    let looks = |id: &str| BTreeMap::from([(id.to_owned(), Look::default())]);
    let (plain, none) = (UiState::default(), BTreeMap::new());

    assert!(used_before(&arch, Some(&project), &plain, &none));
    assert!(used_before(&arch, Some(&tab), &plain, &none));
    for own in [
        json!({"selected_env": "wsl:arch"}),
        json!({"selection": {"wsl:Arch": {}}}),
        json!({"command_told": ["wsl:Arch"]}),
    ] {
        assert!(used_before(&arch, Some(&nothing), &ui(own.clone()), &none), "{own}");
        assert!(
            !used_before(&arch, None, &ui(own.clone()), &none),
            "another registration: {own}"
        );
    }
    assert!(used_before(&arch, Some(&nothing), &plain, &looks("wsl:Arch")));

    assert!(!used_before(&arch, Some(&nothing), &plain, &none));
    let other = ui(json!({
        "selected_env": "native", "selection": {"wsl:Ubuntu": {}}, "command_told": ["ssh:arch"], "env_order": ["wsl:Arch"],
    }));
    assert!(!used_before(&arch, Some(&nothing), &other, &looks("wsl:Ubuntu")));
}
