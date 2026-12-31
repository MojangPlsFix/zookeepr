//! A Windows core that a login over the network started (DECISIONS "Windows PCs as servers: like Herdr, but never with
//! administrator rights"): Windows gives its programs none of the logins it keeps for a user at the desktop, also after he
//! has sat down there. Whoever comes later joins the core that runs, and it changes its kind only when the user says so.

use super::remove::DISMISS;
use super::server::Server;
use super::server_state::{Act, ServerBanner};

/// `welcome.warnings` / `core` event code: the core says it of itself (`zookeepr`, `core/info.rs`: `NETWORK_LOGIN`).
pub const CODE: &str = "network_login";

/// `copy.network_login`: on this computer; while its core is newer than this app; and on a server.
const TEXTS: [&str; 3] = [
    "zookeepr was started here over the network, so programs cannot use the logins that Windows keeps, such as git's.",
    "zookeepr was started here over the network, so programs cannot use the logins that Windows keeps, such as git's. \
     Update zookeepr to restart it here.",
    "zookeepr on {name} was started over the network, so programs there cannot use the logins that Windows keeps, such \
     as git's.",
];
/// `copy.network_login_actions`.
const ACTIONS: [&str; 2] = ["Restart it here", DISMISS];

/// Whether a core was started by the other kind of login than this connection's: one of the desktop reached from outside
/// (`windows_server`), or one that a login over the `network` started found at the desktop.
pub fn is_others(network: bool, windows_server: bool) -> bool {
    network != windows_server
}

/// The banner of a connected core that says [`CODE`]: `server` is where it runs, none for this computer; `newer`: this app's
/// own build could not go on with what that one saved.
pub fn banner(server: Option<&Server>, newer: bool) -> ServerBanner {
    let [restart, read] = ACTIONS;
    let read = (read, Act::Read);
    let [here, here_newer, there] = TEXTS;
    let (text, actions) = match server {
        Some(server) => (there.replace("{name}", server.name()), vec![read]),
        None if newer => (here_newer.to_owned(), vec![read]),
        None => (here.to_owned(), vec![(restart, Act::RestartHere), read]),
    };
    ServerBanner {
        key: "network_login",
        sign: None,
        text,
        actions,
    }
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::model::ServerKey;

    use super::*;
    use crate::vm::server::Destination;

    #[test]
    fn each_kind_of_login_leaves_the_others_core_alone() {
        let kinds = [(false, false), (false, true), (true, false), (true, true)];
        assert_eq!(
            kinds.map(|(network, server)| is_others(network, server)),
            [false, true, true, false]
        );
    }

    /// AC-SSH-100: only at the desktop a button brings the logins back, and never an older core in a newer one's place.
    #[test]
    fn the_button_that_restarts_is_only_where_it_helps() {
        let server = Server {
            key: ServerKey::new("pc").unwrap(),
            destination: Destination::new("me@pc").unwrap(),
            name: Some("My PC".into()),
        };
        let acts = |banner: ServerBanner| banner.actions.into_iter().map(|(_, act)| act).collect::<Vec<_>>();
        assert_eq!(acts(banner(None, false)), [Act::RestartHere, Act::Read]);
        assert_eq!(acts(banner(None, true)), [Act::Read]);
        let there = banner(Some(&server), false);
        assert!(there.text.contains("on My PC was"), "{}", there.text);
        assert_eq!(acts(there), [Act::Read]);
    }

    #[test]
    fn the_texts_are_the_specs() {
        let spec: toml::Value = toml::from_str(include_str!("../../../../docs/ui/ui-spec.toml")).unwrap();
        let list = |words: &[&str]| toml::Value::from(words.iter().map(|&w| toml::Value::from(w)).collect::<Vec<_>>());
        assert_eq!(spec["copy"]["network_login"], list(&TEXTS));
        assert_eq!(spec["copy"]["network_login_actions"], list(&ACTIONS));
        let quit = super::super::quit_stop::restart_dialog(&super::super::quit_stop::Stake::default());
        assert_eq!(
            spec["copy"]["confirm_title_restart_here"],
            toml::Value::from(quit.title)
        );
        assert_eq!(
            spec["copy"]["confirm_action_restart_here"],
            toml::Value::from(quit.confirm)
        );
    }
}
