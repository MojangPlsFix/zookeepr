//! A server over SSH as the app knows it (DECISIONS "Linux servers over SSH"): its entry in `config.toml`, what may stand
//! there as its address, and why a connection to it ended.

use zookeepr_proto::model::{EnvId, ServerKey};

use super::ask::ChangedHost;

/// `[servers.<key>]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub key: ServerKey,
    pub destination: Destination,
    /// What the rail and the texts call it instead of its key.
    pub name: Option<String>,
}

impl Server {
    /// Its environment's id.
    pub fn env_id(&self) -> EnvId {
        EnvId::Ssh(self.key.clone())
    }

    pub fn name(&self) -> &str {
        self.name.as_deref().unwrap_or(self.key.as_str())
    }
}

/// The longest [`Destination`], in bytes: a name, a host of 253 and room for `ssh://` and a port.
pub const DESTINATION_MAX: usize = 512;

/// What the user may type: `user@host`, `user@host:port`, an IPv6 address in brackets, a name of his `~/.ssh/config`, and
/// `ssh://user@host:port`. `ssh` gets it in its own form (`vm/config/servers.rs`, `login`), behind `--`: it runs a program that an option names (`-oProxyCommand=…`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination(String);

impl Destination {
    /// `text` without the white space around it; an error says what is wrong with it.
    pub fn new(text: &str) -> Result<Destination, &'static str> {
        let text = text.trim();
        if text.is_empty() {
            return Err("Type a server, such as user@host.");
        }
        if text.starts_with('-') {
            return Err("A server cannot start with a dash.");
        }
        if text.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("A server cannot contain spaces.");
        }
        if text.len() > DESTINATION_MAX {
            return Err("That is too long for a server.");
        }
        Ok(Destination(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Why a connection to a server ended or never came about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// `ssh` needed an answer that nobody was asked for, or the server refused the ones it got.
    SignIn,
    /// The server is not in the user's known hosts.
    UnknownHost,
    /// Nor may `ssh` ask about it: the user's config takes only known ones (`StrictHostKeyChecking yes`).
    StrictHost,
    /// The server's key is not the known one.
    ChangedHost(ChangedHost),
    /// No answer from the server: no name, no route, refused, timed out, or cut. What `ssh` said, or nothing.
    Unreachable(String),
    /// The `ssh` of this computer is missing or too old, or does not take the user's config: its own words, never the
    /// connection's.
    Ssh(String),
    /// What asks the user for `ssh` does not run on this computer: its own words.
    CannotAsk(String),
    /// The program for servers is missing in this computer's zookeepr.
    Bundle(String),
    /// The connection ended with something that does not pass by itself: its words, which the server can write too.
    Failed(String),
    /// The core does not run on such a system (`Linux aarch64`).
    Unsupported(String),
    /// The core could not be put there or started: the server's own words.
    NotInstalled(String),
    /// The server runs a newer zookeepr with another protocol: this computer's needs the update.
    NewerCore,
    /// This entry leads to the core that environment `id`, called `name`, is connected to: one connection is enough.
    Same { id: String, name: String },
    /// zookeepr is not set up there, and nobody was asked whether it may be, or he said no.
    NotSetUp,
    /// zookeepr was removed from it, by another app or by hand: it is set up again only when the user says so.
    Gone,
    /// It was connected; the bridge or the core ended.
    Lost,
}

impl End {
    /// Whether the user's yes to setting zookeepr up there is what is missing.
    pub fn wants_set_up(&self) -> bool {
        matches!(self, End::NotSetUp | End::Gone)
    }

    /// Whether the app tries again by itself. What only the user can change waits for him: servers lock out an address
    /// that keeps failing to sign in.
    pub fn retries(&self) -> bool {
        match self {
            End::Unreachable(_) | End::Lost => true,
            End::SignIn
            | End::UnknownHost
            | End::StrictHost
            | End::ChangedHost(_)
            | End::Ssh(_)
            | End::CannotAsk(_)
            | End::Bundle(_)
            | End::Failed(_)
            | End::Unsupported(_)
            | End::NotInstalled(_)
            | End::Same { .. }
            | End::NewerCore
            | End::NotSetUp
            | End::Gone => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_is_named_by_its_name_else_its_key() {
        let mut server = Server {
            key: ServerKey::new("build").unwrap(),
            destination: Destination::new("dev@build.example").unwrap(),
            name: None,
        };
        assert_eq!(
            (server.env_id().to_string().as_str(), server.name()),
            ("ssh:build", "build")
        );
        server.name = Some("Build box".to_owned());
        assert_eq!(
            (server.env_id().to_string().as_str(), server.name()),
            ("ssh:build", "Build box")
        );
    }

    #[test]
    fn a_destination_is_what_ssh_takes_but_never_an_option() {
        for ok in [
            "dev@build.example",
            "build",
            "ssh://dev@build.example:2222",
            "dev@[::1]",
            "a-b",
        ] {
            assert_eq!(Destination::new(&format!(" {ok}\n")).unwrap().as_str(), ok);
        }
        let longest = "a".repeat(DESTINATION_MAX);
        assert_eq!(Destination::new(&longest).unwrap().as_str(), longest);
        let long = format!("{longest}a");
        for bad in [
            "",
            "  ",
            "-oProxyCommand=x",
            " -v",
            "a b",
            "a\tb",
            "a\u{1b}b",
            "a\0b",
            &long,
        ] {
            assert!(Destination::new(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn only_what_may_pass_by_itself_is_tried_again() {
        let tried: Vec<End> = [
            End::SignIn,
            End::UnknownHost,
            End::StrictHost,
            End::ChangedHost(ChangedHost::default()),
            End::Unreachable("Connection refused".into()),
            End::Ssh("too old".into()),
            End::CannotAsk("not there".into()),
            End::Bundle("not there".into()),
            End::Failed("no matching host key type found".into()),
            End::Unsupported("Linux aarch64".into()),
            End::NotInstalled("No space left on device".into()),
            End::NewerCore,
            End::Same {
                id: "ssh:a".into(),
                name: "a".into(),
            },
            End::Lost,
        ]
        .into_iter()
        .filter(End::retries)
        .collect();
        assert_eq!(tried, [End::Unreachable("Connection refused".into()), End::Lost]);
    }
}
