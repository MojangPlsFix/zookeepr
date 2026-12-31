//! What the window says about a server that is not connected, or whose programs do not outlive the connection: the banner
//! over the terminal with its next step, the panel's line and the rail's note (AC-SSH-48, AC-SSH-54, AC-SSH-55). Pure.
//!
//! The dialog that adds a server says more about a first connection (`vm/server_words.rs`). Here the server was reached
//! before, and usually nobody asked: most attempts are the app's own.

use zookeepr_proto::linger::LingerState;

use super::close::CANCEL;
use super::config::servers::user;
use super::conn_state::{Phase, START_AGAIN};
use super::env_chooser::{self, CONNECT, NOTICE_STARTING, NOTICE_STOPPED, Notice};
use super::rail::EnvState;
use super::server::{Destination, End, Server};
use super::server_words;
use super::sign::Sign;

/// `copy.server_connecting`.
const CONNECTING: &str = "Connecting to {name}…";
/// `copy.server_installing`: in the panel, which has the server's name above.
const INSTALLING: &str = "Setting up, {percent}%…";
/// `copy.server_away`: no answer, no address, nobody listens; then a connection that ended.
const AWAY: &str = "{name} does not answer. zookeepr keeps trying.";
const NOT_FOUND: &str = "{name} was not found on the network. zookeepr keeps trying.";
const CLOSED: &str = "{name} takes no SSH connections now. zookeepr keeps trying.";
const LOST: &str = "The connection to {name} is lost. zookeepr connects again.";
/// `copy.server_waits`: an attempt of the app's own needed an answer.
const SIGN_IN: &str = "{name} needs you to sign in.";
const UNKNOWN: &str = "This computer does not know {name} yet. Connect and compare its fingerprint.";
/// `copy.server_changed`.
const CHANGED: &str = "The identity of {name} has changed, so zookeepr does not connect.";
/// `copy.server_return`: the note of a server that is away.
const RETURN: &str = "After a restart of the server its agents come back once zookeepr is connected.";
/// `copy.server_logout`: a server that ends programs at logout; while that is changed; and what the change can come to.
const ENDS: &str = "Programs on {name} end when you disconnect.";
const CHANGING: &str = "Changing {name} so that its programs keep running…";
const NOT_ALLOWED: &str = "On {name} only an administrator may change this. Run {command} there once, then try again.";
const CANNOT: &str = "Programs on {name} end when you disconnect. zookeepr cannot change that there.";
const LATER: &str =
    "What is open on {name} now still ends when you disconnect. What you start from now on keeps running.";
/// `copy.server_stopped`: from another app.
const STOPPED: &str = "All terminals on {name} were stopped outside this window.";
/// `copy.server_set_up_action`: where zookeepr is not; the texts are [`server_words::failure`]'s. The question follows.
const SET_UP: &str = "Set up…";
/// `copy.server_actions`.
const TRY_NOW: &str = "Try now";
const TRY_AGAIN: &str = "Try again";
const REMOVE: &str = "Remove server";
const SHOW: &str = "Show it";
const KEEP: &str = "Keep them running";
const COPY: &str = "Copy command";
const DETAILS: &str = "Show details";

/// What a button of the banner does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// Connect now, and let `ssh` ask.
    Connect,
    /// The dialog about the server's changed identity.
    Details,
    /// Ask to remove the server.
    Remove,
    /// Select this environment.
    Show(String),
    /// `core.linger`.
    KeepRunning,
    /// End the attempt that runs.
    Disconnect,
    Copy(String),
    /// Stop the core and start it again from this desktop, after the question about what ends (`vm/network_login.rs`).
    RestartHere,
    /// The user read what the banner says.
    Read,
}

/// The banner of a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerBanner {
    /// The `ui_id` key: `term.banner:<key>`.
    pub key: &'static str,
    pub sign: Option<Sign>,
    pub text: String,
    pub actions: Vec<(&'static str, Act)>,
}

/// What came of asking a server to keep the user's programs after a logout.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Linger {
    /// Not asked, or without an answer.
    #[default]
    Untold,
    Asked,
    Told(LingerState),
}

/// A server's connection.
#[derive(Clone, Copy, Debug)]
pub struct Link<'a> {
    pub server: &'a Server,
    pub phase: Phase,
    /// Why it was last not connected, since then not connected again.
    pub reason: Option<&'a End>,
    /// The user started the last attempt.
    pub asked: bool,
    /// That attempt still runs.
    pub asking: bool,
    pub installing: Option<u8>,
}

/// The rail's state of a server; `linked`: the app connects it.
pub fn rail_state(link: &Link<'_>, linked: bool) -> EnvState {
    match (link.phase, link.reason) {
        (Phase::Connected, _) => EnvState::Connected,
        _ if !linked => EnvState::Stopped,
        (_, Some(end)) if !link.asking => {
            if end.retries() {
                EnvState::Away
            } else {
                EnvState::Stopped
            }
        }
        (phase, _) => env_chooser::env_state(phase, linked),
    }
}

fn named(text: &str, server: &Server) -> String {
    text.replace("{name}", server.name())
}

/// The banner of a server that is not connected; `None` before its first attempt ended, which the panel tells.
pub fn banner(link: &Link<'_>) -> Option<ServerBanner> {
    let Link { server, asked, .. } = *link;
    let end = link.reason.filter(|_| link.phase != Phase::Connected)?;
    if link.asking || link.installing.is_some() {
        return Some(ServerBanner {
            key: "server_connecting",
            sign: Some(Sign::Works),
            text: connecting(server.name(), link.installing),
            actions: vec![(CANCEL, Act::Disconnect)],
        });
    }
    // The connection itself did not come about, or what was to be done over it.
    let sign = match end {
        End::NotSetUp => None,
        End::CannotAsk(_) | End::Bundle(_) | End::Failed(_) | End::NotInstalled(_) | End::NewerCore => {
            Some(Sign::Failed)
        }
        _ => Some(Sign::Lost),
    };
    let own = |text| (named(text, server), CONNECT);
    let (key, (text, label)) = match end {
        End::Lost => ("server_lost", (named(LOST, server), TRY_NOW)),
        End::Unreachable(words) => {
            let text = if words.contains("resolve hostname") {
                NOT_FOUND
            } else if words.contains("Connection refused") {
                CLOSED
            } else {
                AWAY
            };
            ("server_away", (named(text, server), TRY_NOW))
        }
        End::SignIn if !asked => ("server_sign_in", own(SIGN_IN)),
        End::UnknownHost if !asked => ("server_unknown", own(UNKNOWN)),
        End::ChangedHost(_) => {
            return Some(ServerBanner {
                key: "server_changed",
                sign: Some(Sign::Lost),
                text: named(CHANGED, server),
                actions: vec![(DETAILS, Act::Details), (TRY_AGAIN, Act::Connect)],
            });
        }
        End::Unsupported(_) => {
            return Some(ServerBanner {
                key: "server_unsupported",
                sign: Some(Sign::Failed),
                text: server_words::failure(server, end),
                actions: vec![(REMOVE, Act::Remove)],
            });
        }
        End::Same { id, .. } => {
            return Some(ServerBanner {
                key: "server_same",
                sign: None,
                text: server_words::failure(server, end),
                actions: vec![(SHOW, Act::Show(id.clone())), (REMOVE, Act::Remove)],
            });
        }
        End::SignIn => ("server_sign_in", failed(server, end)),
        End::UnknownHost => ("server_unknown", failed(server, end)),
        End::Ssh(_) => ("server_ssh", failed(server, end)),
        End::CannotAsk(_) => ("server_cannot_ask", failed(server, end)),
        End::StrictHost => ("server_strict", failed(server, end)),
        End::Bundle(_) => ("server_bundle", failed(server, end)),
        End::Failed(_) => ("server_failed", failed(server, end)),
        End::NotInstalled(_) => ("server_not_installed", failed(server, end)),
        End::NewerCore => ("server_newer", failed(server, end)),
        End::NotSetUp => ("server_not_set_up", (server_words::failure(server, end), SET_UP)),
        End::Gone => return Some(gone_banner(server)),
    };
    Some(ServerBanner {
        key,
        sign,
        text,
        actions: vec![(label, Act::Connect)],
    })
}

/// The banner of a server from which another app removed zookeepr, whether this one was connected then or not.
pub fn gone_banner(server: &Server) -> ServerBanner {
    ServerBanner {
        key: "server_gone",
        sign: None,
        text: server_words::failure(server, &End::Gone),
        actions: vec![(SET_UP, Act::Connect)],
    }
}

/// The banner of a server on which another app stopped everything.
pub fn stopped_banner(server: &Server) -> ServerBanner {
    ServerBanner {
        key: "server_stopped",
        sign: Some(Sign::Lost),
        text: named(STOPPED, server),
        actions: vec![(START_AGAIN, Act::Connect)],
    }
}

/// `copy.server_connecting`, or how much of the program is there.
pub fn connecting(name: &str, installing: Option<u8>) -> String {
    match installing {
        None => CONNECTING.replace("{name}", name),
        Some(_) => server_words::progress(name, installing),
    }
}

fn failed(server: &Server, end: &End) -> (String, &'static str) {
    (server_words::failure(server, end), TRY_AGAIN)
}

/// What an administrator types on the server at `destination`. Made here: the user may paste it there, so no word of it is
/// the server's. The user's name is the one he typed, where it is a plain one, else the variable his shell has it in.
fn keep_command(destination: &Destination) -> String {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-');
    let user = user(destination)
        .filter(|user| user.starts_with(|c: char| c.is_ascii_lowercase() || c == '_') && user.chars().all(plain));
    format!("sudo loginctl enable-linger {}", user.unwrap_or("\"$USER\""))
}

/// The banner of a connected server that ends the user's programs when he disconnects; `offered`: its core can change that.
pub fn logout_banner(server: &Server, offered: bool, linger: &Linger) -> ServerBanner {
    let keep = |label| (label, Act::KeepRunning);
    let (text, actions) = match linger {
        Linger::Untold => (ENDS.to_owned(), offered.then(|| keep(KEEP)).into_iter().collect()),
        Linger::Asked => (CHANGING.to_owned(), Vec::new()),
        Linger::Told(state) => match state {
            LingerState::NotAllowed => {
                let command = keep_command(&server.destination);
                (
                    NOT_ALLOWED.replace("{command}", &command),
                    vec![(COPY, Act::Copy(command)), keep(TRY_AGAIN)],
                )
            }
            LingerState::NoLoginctl => (CANNOT.to_owned(), Vec::new()),
            LingerState::Kept | LingerState::NextStart | LingerState::Unknown => {
                (LATER.to_owned(), vec![keep(TRY_AGAIN)])
            }
        },
    };
    ServerBanner {
        key: "server_logout",
        sign: (*linger == Linger::Asked).then_some(Sign::Works),
        text: named(&text, server),
        actions,
    }
}

/// The panel's line of a server in rail state `state`; `told`: the banner says why, and has the button.
pub fn panel_notice(name: &str, state: EnvState, installing: Option<u8>, told: bool) -> Option<Notice> {
    let (kind, text, action) = match state {
        EnvState::Connected => return None,
        EnvState::Starting => {
            let text = match installing {
                None => connecting(name, None),
                Some(percent) => INSTALLING.replace("{percent}", &percent.to_string()),
            };
            (NOTICE_STARTING, text, None)
        }
        EnvState::Away | EnvState::Stopped => {
            let connect = (!told).then(|| CONNECT.to_owned());
            (NOTICE_STOPPED, "Not connected".to_owned(), connect)
        }
    };
    Some(Notice { kind, text, action })
}

/// The rail's note of a connected server whose programs end with the connection.
pub fn ends(server: &Server) -> String {
    named(ENDS, server)
}

/// The rail's note of a server that is away: what `ssh` said, and what becomes of its agents.
pub fn note(link: &Link<'_>) -> Option<String> {
    let end = link
        .reason
        .filter(|end| link.phase != Phase::Connected && end.retries())?;
    Some(match end {
        End::Unreachable(words) if !words.is_empty() => {
            format!("{}\n{RETURN}", server_words::says(link.server.name(), words))
        }
        _ => RETURN.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::model::ServerKey;

    use super::*;

    fn server() -> Server {
        Server {
            key: ServerKey::new("build").unwrap(),
            destination: Destination::new("dev@build.example").unwrap(),
            name: Some("Build box".into()),
        }
    }

    fn link<'a>(server: &'a Server, reason: Option<&'a End>, asked: bool) -> Link<'a> {
        Link {
            server,
            phase: Phase::Disconnected { since: 0 },
            reason,
            asked,
            asking: false,
            installing: None,
        }
    }

    fn every_end() -> [End; 17] {
        [
            End::NotSetUp,
            End::SignIn,
            End::UnknownHost,
            End::StrictHost,
            End::ChangedHost(Default::default()),
            End::Unreachable("connect to host h port 22: Connection timed out".into()),
            End::Unreachable("Could not resolve hostname h: Name or service not known".into()),
            End::Unreachable("connect to host h port 22: Connection refused".into()),
            End::Ssh("This computer has no ssh. Install the OpenSSH client.".into()),
            End::CannotAsk("No such file or directory".into()),
            End::Bundle("/app/linux/zookeepr: No such file".into()),
            End::Failed("Unable to negotiate with 192.0.2.1 port 22".into()),
            End::Unsupported("Linux aarch64".into()),
            End::NotInstalled("The server runs no programs from /h.".into()),
            End::NewerCore,
            End::Gone,
            End::Lost,
        ]
    }

    /// AC-SSH-48: a question is no fault, and what the network did is not what this computer or the server lacks.
    #[test]
    fn a_reason_has_the_sign_of_its_kind() {
        let server = server();
        let sign = |end: End| banner(&link(&server, Some(&end), false)).expect("a banner").sign;
        assert_eq!(sign(End::NotSetUp), None);
        assert_eq!(sign(End::Lost), Some(Sign::Lost));
        assert_eq!(sign(End::CannotAsk("gone".into())), Some(Sign::Failed));
    }

    /// AC-SSH-48: each reason has its own words with the server's name, and at least one button.
    #[test]
    fn every_reason_has_its_text_and_one_next_step() {
        let server = server();
        for asked in [false, true] {
            let mut texts = Vec::new();
            for end in every_end() {
                let banner = banner(&link(&server, Some(&end), asked)).expect("a banner");
                assert!(!banner.actions.is_empty(), "{end:?}");
                assert!(!banner.text.contains('{'), "{}", banner.text);
                // What is wrong on this computer is about no server.
                assert!(
                    banner.text.contains("Build box")
                        || matches!(end, End::Ssh(_) | End::CannotAsk(_) | End::Bundle(_)),
                    "{}",
                    banner.text
                );
                // What the app tries again by itself says so, and the other way round.
                let says = banner.text.contains("keeps trying") || banner.text.contains("connects again");
                assert_eq!(says, end.retries(), "{}", banner.text);
                texts.push(banner.text);
            }
            texts.sort();
            texts.dedup();
            assert_eq!(texts.len(), every_end().len());
        }
    }

    #[test]
    fn an_attempt_of_the_apps_own_asks_for_a_click_and_the_users_says_what_went_wrong() {
        let server = server();
        let text = |end: &End, asked| {
            let banner = banner(&link(&server, Some(end), asked)).expect("a banner");
            (banner.text, banner.actions[0].clone())
        };
        assert_eq!(
            text(&End::SignIn, false),
            ("Build box needs you to sign in.".into(), ("Connect", Act::Connect))
        );
        let (refused, action) = text(&End::SignIn, true);
        assert!(refused.contains("did not accept"), "{refused}");
        assert_eq!(action, ("Try again", Act::Connect));
        assert!(text(&End::UnknownHost, false).0.contains("compare its fingerprint"));
        assert!(text(&End::UnknownHost, true).0.contains("was not confirmed"));
        assert_eq!(
            text(&End::Unsupported("Linux aarch64".into()), false).1,
            ("Remove server", Act::Remove)
        );
    }

    #[test]
    fn a_running_attempt_of_the_user_takes_the_place_of_the_reason() {
        let (server, end) = (server(), End::SignIn);
        let mut asking = link(&server, Some(&end), true);
        asking.asking = true;
        let shown = banner(&asking).expect("a banner");
        assert_eq!(
            (shown.text.as_str(), shown.actions.len()),
            ("Connecting to Build box…", 1)
        );
        asking.installing = Some(40);
        assert!(banner(&asking).expect("a banner").text.contains("40%"));
        // Before the first attempt ended the panel tells it, and a connected server has none.
        assert_eq!(banner(&link(&server, None, false)), None);
        asking.phase = Phase::Connected;
        assert_eq!(banner(&asking), None);
    }

    #[test]
    fn a_server_that_is_away_is_none_that_starts() {
        let server = server();
        let state = |end: Option<&End>, asking, linked| {
            let mut link = link(&server, end, asking);
            link.asking = asking;
            rail_state(&link, linked)
        };
        assert_eq!(state(None, false, true), EnvState::Starting);
        assert_eq!(state(Some(&End::Lost), false, true), EnvState::Away);
        assert_eq!(state(Some(&End::SignIn), false, true), EnvState::Stopped);
        assert_eq!(state(Some(&End::Lost), true, true), EnvState::Starting);
        assert_eq!(state(Some(&End::Lost), false, false), EnvState::Stopped);
        // Once it is connected neither the last reason nor a link that is being ended counts.
        let mut connected = link(&server, Some(&End::Lost), false);
        connected.phase = Phase::Connected;
        for linked in [true, false] {
            assert_eq!(rail_state(&connected, linked), EnvState::Connected);
        }
    }

    #[test]
    fn the_panel_has_the_button_only_where_no_banner_has_it() {
        let action = |state, told| panel_notice("box", state, None, told).map(|n| (n.text, n.action));
        assert_eq!(
            action(EnvState::Stopped, false),
            Some(("Not connected".into(), Some("Connect".into())))
        );
        for state in [EnvState::Stopped, EnvState::Away] {
            assert_eq!(action(state, true), Some(("Not connected".into(), None)));
        }
        assert_eq!(
            action(EnvState::Starting, false),
            Some(("Connecting to box…".into(), None))
        );
        assert_eq!(action(EnvState::Connected, false), None);
        let installing = panel_notice("box", EnvState::Starting, Some(7), false).expect("a line");
        assert_eq!(installing.text, "Setting up, 7%…");
    }

    /// AC-SSH-54: what becomes of the agents is told while nobody can see them.
    #[test]
    fn the_note_of_a_server_that_is_away_speaks_of_its_agents() {
        let server = server();
        let told = |end: &End| note(&link(&server, Some(end), false));
        assert_eq!(
            told(&End::Unreachable("No route to host".into())).as_deref(),
            Some(
                "The connection to Build box says: “No route to host”.\nAfter a restart of the server its agents come back once zookeepr is connected."
            )
        );
        assert!(told(&End::Lost).is_some_and(|note| !note.contains('\n')));
        assert!(told(&End::Unreachable(String::new())).is_some_and(|note| !note.contains('\n')));
        assert_eq!(told(&End::SignIn), None);
    }

    #[test]
    fn copy_matches_the_spec() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let list = |ours: &[&str]| toml::Value::from(ours.to_vec());
        let any = Server {
            name: Some("{name}".into()),
            ..server()
        };
        for (key, ours) in [
            ("server_connecting", toml::Value::from(CONNECTING)),
            ("server_installing", toml::Value::from(INSTALLING)),
            ("server_away", list(&[AWAY, NOT_FOUND, CLOSED, LOST])),
            ("server_waits", list(&[SIGN_IN, UNKNOWN])),
            ("server_stopped", toml::Value::from(STOPPED)),
            ("server_gone", toml::Value::from(gone_banner(&any).text)),
            ("server_set_up_action", toml::Value::from(SET_UP)),
            (
                "server_not_set_up",
                toml::Value::from(server_words::failure(&any, &End::NotSetUp)),
            ),
            ("server_changed", toml::Value::from(CHANGED)),
            ("server_return", toml::Value::from(RETURN)),
            ("server_logout", list(&[ENDS, CHANGING, NOT_ALLOWED, CANNOT, LATER])),
            (
                "server_actions",
                list(&[TRY_NOW, TRY_AGAIN, REMOVE, KEEP, COPY, DETAILS, SHOW]),
            ),
        ] {
            assert_eq!(spec["copy"][key], ours, "copy.{key}");
        }
    }

    /// AC-SSH-55: what each answer of `core.linger` leaves to do.
    #[test]
    fn each_answer_about_logout_has_its_next_step() {
        let server = server();
        let told = |state| {
            let banner = logout_banner(&server, true, &Linger::Told(state));
            let labels: Vec<_> = banner.actions.iter().map(|(label, _)| *label).collect();
            (banner, labels)
        };
        let (banner, labels) = told(LingerState::NotAllowed);
        assert!(
            banner.text.contains("Run sudo loginctl enable-linger dev there once"),
            "{}",
            banner.text
        );
        assert_eq!(labels, [COPY, TRY_AGAIN]);
        assert_eq!(banner.actions[0].1, Act::Copy("sudo loginctl enable-linger dev".into()));
        assert_eq!(told(LingerState::NoLoginctl).1, [""; 0]);
        for state in [LingerState::NextStart, LingerState::Unknown] {
            let (banner, labels) = told(state);
            assert!(banner.text.contains("still ends"), "{}", banner.text);
            assert_eq!(labels, [TRY_AGAIN]);
        }
        assert!(logout_banner(&server, false, &Linger::Untold).actions.is_empty());
        for (address, user) in [
            ("_apt.x-1@h", "_apt.x-1"),
            ("ssh://dev@h:22", "dev"),
            ("h", "\"$USER\""),
            ("Dev@h", "\"$USER\""),
            ("-x@h", "\"$USER\""),
            ("$(id)@h", "\"$USER\""),
            ("a@b@h", "\"$USER\""),
        ] {
            let to = Destination::new(&format!("ssh://{}", address.trim_start_matches("ssh://"))).unwrap();
            assert_eq!(
                keep_command(&to),
                format!("sudo loginctl enable-linger {user}"),
                "{address}"
            );
        }
    }
}
