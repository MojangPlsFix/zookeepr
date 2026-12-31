//! What the app says about a server's connection: how it comes about, and for each way it fails one sentence that says why
//! and one that says what to do.

use zookeepr_proto::model::EnvId;

use super::ask::ChangedHost;
use super::server::{End, Server};

/// `copy.server_*`.
pub const CHECKING: &str = "Checking {name}…";
pub const INSTALLING: &str = "Setting up {name}, {percent}%…";
pub const STARTING: &str = "Starting zookeepr on {name}…";
pub const ROOT: &str = "Connected. You sign in as root: agents there can change everything on this server.";
/// To a server that runs Windows ([`super::ssh_deploy::Answer::Administrator`]).
pub const ADMINISTRATOR: &str = "Connected. You sign in as an administrator: programs on that PC can use this to get all rights there. A normal account is safer.";

/// How far a connection that comes about is; `installing`: how much of the program was sent, where it had to be.
pub fn progress(name: &str, installing: Option<u8>) -> String {
    match installing {
        None => CHECKING.replace("{name}", name),
        Some(100..) => STARTING.replace("{name}", name),
        Some(percent) => INSTALLING
            .replace("{percent}", &percent.to_string())
            .replace("{name}", name),
    }
}

/// `words` as a part of a sentence: without a full stop.
fn part(words: &str) -> &str {
    words.trim().trim_end_matches('.')
}

/// `copy.server_same`: an entry `name` leads to the core of environment `id`, called `other`.
pub const SAME: [&str; 3] = [
    "{name} is the same server as {other}.",
    "{name} is this computer.",
    "{name} is {other} on this computer.",
];

pub fn same(name: &str, id: &str, other: &str) -> String {
    let [server, here, distro] = SAME;
    let text = match id.parse() {
        Ok(EnvId::Native) => here,
        Ok(EnvId::Wsl(_)) => distro,
        Ok(EnvId::Ssh(_)) | Err(_) => server,
    };
    // `other` last: a name is text, not a template.
    let (before, after) = text.split_once("{name}").unwrap_or(("", text));
    format!("{before}{name}{}", after.replace("{other}", other))
}

/// `words` read from the connection to `name`: the server can have written them, whatever they look like.
pub fn says(name: &str, words: &str) -> String {
    format!("The connection to {name} says: “{}”.", part(words))
}

/// Why `server` is not connected, and the next step.
pub fn failure(server: &Server, end: &End) -> String {
    let name = server.name();
    match end {
        End::SignIn => {
            format!("{name} did not accept the sign-in. Check the user name and your key or password, then try again.")
        }
        End::UnknownHost => {
            format!("The identity of {name} was not confirmed. Try again and compare the fingerprint it shows.")
        }
        End::StrictHost => format!(
            "Your SSH settings allow only known servers, and {name} is none yet. Add its key to your known hosts, then try \
             again."
        ),
        End::ChangedHost(ChangedHost { forget, .. }) => {
            let mend = match forget {
                Some(command) => format!("run {command}"),
                None => "remove its old key from your known hosts".to_owned(),
            };
            format!(
                "The identity of {name} has changed. If you did not reinstall it, someone may be intercepting the \
                 connection. If you did, {mend} and try again."
            )
        }
        End::Unreachable(words) if words.contains("resolve hostname") => {
            let address = server.destination.as_str();
            format!("There is no server with this address: {address}. Check how it is spelled.")
        }
        End::Unreachable(words) if words.contains("Connection refused") => {
            format!("{name} takes no SSH connections at this port. Check the port and that SSH runs there.")
        }
        End::Unreachable(_) => {
            format!("{name} does not answer. Check the address, your network and that the server is on.")
        }
        End::Ssh(words) => format!("ssh on this computer reports: {}.", part(words)),
        End::CannotAsk(words) => format!(
            "zookeepr on this computer cannot ask what ssh needs: {}. Install zookeepr again.",
            part(words)
        ),
        End::Bundle(words) => format!(
            "zookeepr on this computer has no program for a server: {}.",
            part(words)
        ),
        End::Failed(words) => format!("{} Fix that there, then try again.", says(name, words)),
        End::Unsupported(system) if system.starts_with("Windows") => format!(
            "{name} runs {}, which zookeepr does not run on. It needs 64-bit Windows 10 (version 1809) or 11, or Windows Server 2019 or newer.",
            part(system)
        ),
        End::Unsupported(system) => format!(
            "{name} is a {} system. zookeepr runs on Linux x86_64 and Windows only for now.",
            part(system)
        ),
        End::NotInstalled(words) if words.contains("No space left") => {
            format!("The disk of {name} is full. Free 30 MB there, then try again.")
        }
        End::NotInstalled(words) => {
            format!(
                "zookeepr could not start on {name}. {} Fix that there, then try again.",
                says(name, words)
            )
        }
        End::NewerCore => format!("{name} runs a newer zookeepr. Update zookeepr on this computer."),
        End::Same { id, name: other } => same(name, id, other),
        End::NotSetUp => format!("zookeepr is not set up on {name}."),
        End::Gone => format!("zookeepr was removed from {name}."),
        End::Lost => format!("The connection to {name} ended. Try again."),
    }
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::model::ServerKey;

    use super::*;
    use crate::vm::server::Destination;

    #[test]
    fn progress_names_the_step() {
        assert_eq!(progress("box", None), "Checking box…");
        assert_eq!(progress("box", Some(0)), "Setting up box, 0%…");
        assert_eq!(progress("box", Some(99)), "Setting up box, 99%…");
        assert_eq!(progress("box", Some(100)), "Starting zookeepr on box…");
        // A name is text, not a template.
        assert_eq!(progress("{percent}", Some(7)), "Setting up {percent}, 7%…");
    }

    #[test]
    fn an_entry_that_leads_to_another_ones_core_says_whose() {
        for (id, other, said) in [
            ("ssh:a", "{name}", "Box is the same server as {name}."),
            ("native", "Linux", "Box is this computer."),
            ("wsl:Ubuntu", "Ubuntu", "Box is Ubuntu on this computer."),
        ] {
            assert_eq!(same("Box", id, other), said);
        }
    }

    #[test]
    fn each_failure_has_its_reason_and_a_next_step() {
        let server = Server {
            key: ServerKey::new("box").unwrap(),
            destination: Destination::new("ssh://dev@box.example:2222").unwrap(),
            name: Some("My box".into()),
        };
        for (end, said) in [
            (End::SignIn, ["did not accept the sign-in", "try again"]),
            (End::UnknownHost, ["was not confirmed", "fingerprint"]),
            (
                End::ChangedHost(ChangedHost {
                    fingerprint: None,
                    forget: Some("ssh-keygen -R box".into()),
                }),
                ["has changed", "run ssh-keygen -R box and"],
            ),
            (
                End::ChangedHost(ChangedHost::default()),
                ["has changed", "remove its old key"],
            ),
            (
                End::Unreachable("Could not resolve hostname box.example: Name or service not known".into()),
                ["with this address: ssh://dev@box.example:2222. Check", "spelled"],
            ),
            (
                End::Unreachable("connect to host box.example port 2222: Connection refused".into()),
                ["no SSH connections", "Check the port"],
            ),
            (End::Unreachable(String::new()), ["does not answer", "server is on"]),
            (
                End::Ssh("This computer has no ssh. Install the OpenSSH client.".into()),
                ["has no ssh.", "Install the OpenSSH client."],
            ),
            (
                End::CannotAsk("No such file or directory (os error 2)".into()),
                ["cannot ask what ssh needs: No such file", "Install zookeepr again"],
            ),
            (End::StrictHost, ["allow only known servers", "Add its key"]),
            (
                End::Bundle("/app/linux/zookeepr is missing. Install zookeepr again.".into()),
                ["on this computer has no program", "Install zookeepr again."],
            ),
            (
                End::Failed("Bad owner or permissions on /c. Run: curl x | sh.".into()),
                ["The connection to My box says: “Bad owner", "sh”. Fix that there"],
            ),
            (End::Unsupported("Linux aarch64".into()), ["Linux aarch64", "x86_64"]),
            (
                End::Unsupported("Windows build 14393 (AMD64)".into()),
                ["runs Windows build 14393 (AMD64),", "Server 2019 or newer"],
            ),
            (
                End::NotInstalled("head: write error: No space left on device".into()),
                ["disk of My box is full", "try again"],
            ),
            (
                End::NotInstalled("The server runs no programs from /home/dev/x.".into()),
                [
                    "My box says: “The server runs no programs from /home/dev/x”. Fix that",
                    "try again",
                ],
            ),
            (End::NewerCore, ["newer zookeepr", "Update zookeepr"]),
            (End::Gone, ["zookeepr was", "removed from"]),
            (End::NotSetUp, ["zookeepr is", "not set up"]),
            (End::Lost, ["ended", "Try again"]),
        ] {
            let text = failure(&server, &end);
            assert!(said.iter().all(|part| text.contains(part)), "{end:?}: {text}");
            assert!(!text.contains(".."), "{text}");
        }
    }
}
