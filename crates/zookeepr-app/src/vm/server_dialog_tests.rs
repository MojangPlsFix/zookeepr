use super::*;
use crate::vm::server::{Destination, Server};
use zookeepr_proto::model::ServerKey;

fn dialog(address: &str) -> ServerDialog {
    let mut dialog = ServerDialog::add(false);
    let hosts = ["build", "web-1", "web-2", "db", "mail", "old", "web-3"];
    dialog.set_hosts(hosts.map(str::to_owned).to_vec());
    dialog.set_address(address);
    dialog
}

#[test]
fn hosts_of_the_ssh_config_are_offered_and_taken_with_the_keys() {
    let mut d = dialog("");
    assert_eq!(d.offered(), (vec!["build", "web-1", "web-2", "db", "mail"], None));
    // A typed user stays in front of the host.
    d.set_address("dev@WEB");
    assert_eq!(d.offered(), (vec!["web-1", "web-2", "web-3"], None));
    assert_eq!(d.handle(DialogKey::Up), Outcome::Stay);
    assert_eq!(d.offered().1, None);
    for at in [0, 1, 2, 2] {
        d.handle(DialogKey::Down);
        assert_eq!(d.offered().1, Some(at));
    }
    d.handle(DialogKey::Up);
    assert_eq!(d.handle(DialogKey::Enter), Outcome::Fill("dev@web-2".into()));
    assert_eq!(d.address(), "dev@web-2");
    // The next Enter adds it.
    assert_eq!(d.offered(), (vec![], None));
    assert_eq!(d.handle(DialogKey::Enter), Outcome::Submit);
    // Typing on opens the list again, without a choice.
    d.set_address("dev@web");
    assert_eq!(d.offered(), (vec!["web-1", "web-2", "web-3"], None));
    d.handle(DialogKey::Down);
    d.handle(DialogKey::Next);
    assert_eq!(d.offered(), (vec![], None), "the name has the focus");
    d.handle(DialogKey::Prev);
    assert_eq!(d.offered().1, None);
    d.set_address("build");
    assert!(d.offered().0.is_empty(), "typed whole");
    assert_eq!(d.pick(0), Outcome::Stay);
}

#[test]
fn keys_walk_the_fields_and_buttons() {
    let mut d = dialog("x");
    let order = [Stop::Name, Stop::Cancel, Stop::Primary, Stop::Address];
    for stop in order {
        d.handle(DialogKey::Next);
        assert_eq!(d.focus(), stop);
    }
    d.handle(DialogKey::Prev);
    assert_eq!(d.focus(), Stop::Primary);
    assert!(d.takes(DialogKey::Left) && d.takes(DialogKey::Space));
    for (key, stop) in [
        (DialogKey::Right, Stop::Primary),
        (DialogKey::Left, Stop::Cancel),
        (DialogKey::Left, Stop::Cancel),
        (DialogKey::Right, Stop::Primary),
        (DialogKey::Up, Stop::Primary),
        (DialogKey::Down, Stop::Primary),
    ] {
        assert_eq!(d.handle(key), Outcome::Stay);
        assert_eq!(d.focus(), stop, "{key:?}");
    }
    assert_eq!(d.handle(DialogKey::Space), Outcome::Submit);
    d.handle(DialogKey::Left);
    assert_eq!(d.handle(DialogKey::Enter), Outcome::Cancel);
    d.set_focus(Stop::Address);
    assert!(!d.takes(DialogKey::Left) && !d.takes(DialogKey::Space) && d.takes(DialogKey::Enter));
    d.handle(DialogKey::Down);
    assert_eq!(d.focus(), Stop::Name);
    assert_eq!(d.handle(DialogKey::Enter), Outcome::Submit);
    d.handle(DialogKey::Up);
    assert_eq!(d.focus(), Stop::Address);
    assert_eq!(d.handle(DialogKey::Escape), Outcome::Cancel);
}

/// AC-SSH-40: a failure keeps what was typed and can be tried again.
#[test]
fn a_new_server_is_connected_in_front_of_the_user() {
    let mut d = dialog("dev@build");
    d.set_name("Box");
    assert_eq!((d.primary(), d.line()), (Some(ADD), HINT));
    d.refuse("No.".into(), false);
    assert_eq!((d.error(), d.primary()), (Some("No."), Some(ADD)));
    d.progress("Checking build…".into());
    assert_eq!((d.error(), d.line(), d.primary()), (None, "Checking build…", None));
    assert!(d.connecting() && !d.typing() && d.cancels());
    // Only Cancel is there.
    d.set_focus(Stop::Name);
    d.handle(DialogKey::Next);
    assert_eq!(d.focus(), Stop::Cancel);
    d.progress("Installing…".into());
    assert_eq!(d.handle(DialogKey::Enter), Outcome::Cancel);

    d.refuse("No answer.".into(), true);
    assert!(d.typing() && !d.connecting());
    assert_eq!(
        (d.error(), d.primary(), d.focus()),
        (Some("No answer."), Some(RETRY), Stop::Address)
    );
    assert_eq!((d.address(), d.name()), ("dev@build", "Box"));
    let mut half = dialog("dev@web");
    half.refuse("No answer.".into(), true);
    assert!(half.offered().0.is_empty(), "the reason is not covered");
    d.set_address("dev@build");
    assert!(d.error().is_some());
    d.set_address("dev@build2");
    assert_eq!(d.error(), None);

    d.progress("Checking build2…".into());
    d.tell("Root.".into());
    assert_eq!((d.line(), d.primary(), d.focus()), ("Root.", Some(OK), Stop::Primary));
    assert!(!d.cancels() && !d.typing() && !d.connecting());
    assert_eq!(d.handle(DialogKey::Escape), Outcome::Done);
    assert_eq!(d.handle(DialogKey::Enter), Outcome::Done);
}

/// AC-SSH-101: only the app for Windows offers to prepare a Windows PC, while nothing connects, and only on a click.
#[test]
fn a_windows_pc_is_prepared_only_when_asked() {
    assert_eq!(dialog("x").setups(), []);
    let mut d = ServerDialog::add(true);
    d.set_address("me@pc");
    let offered: Vec<Stop> = d.setups().iter().map(|(stop, _)| *stop).collect();
    assert_eq!(offered, [Stop::SetupCopy, Stop::SetupHere]);
    for stop in [
        Stop::Name,
        Stop::SetupCopy,
        Stop::SetupHere,
        Stop::Cancel,
        Stop::Primary,
    ] {
        assert_eq!(d.handle(DialogKey::Next), Outcome::Stay);
        assert_eq!(d.focus(), stop);
    }
    for (stop, outcome) in [
        (Stop::SetupCopy, Outcome::SetupCopy),
        (Stop::SetupHere, Outcome::SetupHere),
    ] {
        d.set_focus(stop);
        assert_eq!(d.handle(DialogKey::Space), outcome);
    }
    d.refuse("No.".into(), true);
    d.note("Copied.".into());
    assert_eq!((d.error(), d.line(), d.address()), (None, "Copied.", "me@pc"));
    d.set_address("me@pc2");
    assert_eq!(d.line(), HINT);
    d.progress("Checking…".into());
    assert_eq!(d.setups(), []);
}

/// Every text the spec has for servers is the app's.
#[test]
fn the_texts_are_the_specs() {
    use crate::vm::{distro_add, env_chooser, rail, server_remove, server_words as words, settings};
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/ui/ui-spec.toml");
    let spec: toml::Table = std::fs::read_to_string(path).unwrap().parse().unwrap();
    let copy = |key: &str| spec["copy"][key].clone();
    let list = |texts: &[&str]| toml::Value::from(texts.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>());
    assert_eq!(copy("server_title"), ADD_TITLE.into());
    assert_eq!(distro_add::tooltip(false), ADD_TITLE);
    assert_eq!(copy("tooltip_add_env"), distro_add::tooltip(true).into());
    assert_eq!(copy("distro_add_note"), distro_add::NOTE.into());
    assert_eq!(copy("distro_add_server"), distro_add::SERVER_ROW.into());
    assert_eq!(copy("distro_states"), list(&distro_add::STATES));
    assert_eq!(copy("distro_stays"), distro_add::STAYS.into());
    assert_eq!(copy("confirm_title_remove_distro"), distro_add::REMOVE_TITLE.into());
    assert_eq!(copy("confirm_action_remove_distro"), distro_add::REMOVE.into());
    assert_eq!(copy("server_fields"), list(&[ADDRESS, NAME]));
    assert_eq!(copy("server_address_placeholder"), ADDRESS_PLACEHOLDER.into());
    assert_eq!(copy("server_hint"), HINT.into());
    assert_eq!(copy("server_puts"), PUTS.into());
    assert_eq!(copy("server_setup"), list(&SETUP));
    assert_eq!(copy("server_setup_told"), list(&SETUP_TOLD));
    assert_eq!(copy("server_buttons"), list(&[ADD, RETRY, OK]));
    let progress = [words::CHECKING, words::INSTALLING, words::STARTING];
    assert_eq!(copy("server_progress"), list(&progress));
    assert_eq!(copy("server_same"), list(&words::SAME));
    assert_eq!(copy("tooltip_env_menu"), rail::TOOLTIP_ENV_MENU.into());
    assert_eq!(copy("modal_edit_environment"), crate::vm::edit::EDIT_ENVIRONMENT.into());
    assert_eq!(copy("server_root"), words::ROOT.into());
    assert_eq!(copy("server_administrator"), words::ADMINISTRATOR.into());
    let row = [
        env_chooser::CONNECT,
        settings::DISCONNECT,
        settings::EDIT,
        settings::REMOVE,
    ];
    assert_eq!(copy("settings_servers"), list(&row));
    let server = Server {
        key: ServerKey::new("build").unwrap(),
        destination: Destination::new("build").unwrap(),
        name: None,
    };
    let named = |key: &str| copy(key).as_str().unwrap().replace("{name}", "build");
    assert_eq!(server_remove::removing(&server), named("server_removing"));
    assert_eq!(server_remove::removed(&server), named("server_removed"));
    assert_eq!(copy("confirm_title_remove_server"), server_remove::TITLE.into());
    assert_eq!(copy("confirm_action_remove_server"), server_remove::REMOVE.into());
    assert_eq!(copy("confirm_option_uninstall"), server_remove::OPTION.into());
}
