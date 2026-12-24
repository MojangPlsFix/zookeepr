//! The command line of the system's `ssh` for a server (`docs/spikes/f-ssh.md` section 4). Pure; `ssh_deploy.rs` runs it.
//!
//! Host names, keys, agent, jump hosts and known hosts stay the user's own (`~/.ssh/config`). What is set here is what a
//! plain byte stream needs, whatever his config asks for in an interactive session, and that nothing is forwarded.

use super::server::Destination;

/// The version of an OpenSSH client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SshVersion(u32, u32);

/// The first that puts `(user@host) ` before what a server asks: from an older one a server's question can pass for `ssh`'s
/// own (`vm/ask.rs`).
pub const OLDEST: SshVersion = SshVersion(8, 5);
/// The first that knows [`UNSET`]; an older one refuses to start with them, and its user cannot have set them.
const SESSION_OPTIONS: SshVersion = SshVersion(8, 7);
/// What a config may set that would take the command or the stream away.
const UNSET: [&str; 3] = ["SessionType=default", "StdinNull=no", "ForkAfterAuthentication=no"];

impl SshVersion {
    /// What `ssh -V` prints: `OpenSSH_10.6p1, OpenSSL …`, `OpenSSH_for_Windows_9.5p2, LibreSSL …`.
    pub fn parse(text: &str) -> Option<SshVersion> {
        let (_, rest) = text.split_once("OpenSSH_")?;
        let rest = rest.strip_prefix("for_Windows_").unwrap_or(rest);
        let (major, rest) = rest.split_once('.')?;
        let minor = rest.split(|c: char| !c.is_ascii_digit()).next()?;
        Some(SshVersion(major.parse().ok()?, minor.parse().ok()?))
    }
}

/// The arguments that run `command` on `destination`. Unless `asking`, `ssh` fails where it would need an answer.
pub fn args(version: SshVersion, destination: &Destination, asking: bool, command: &str) -> Vec<String> {
    let mut args = options(version, destination, asking);
    args.push(command.to_owned());
    args
}

/// The arguments that print what `ssh` makes of the user's config for `destination`, without connecting.
pub fn config_args(version: SshVersion, destination: &Destination) -> Vec<String> {
    let mut args = options(version, destination, false);
    args.insert(0, "-G".to_owned());
    args
}

fn options(version: SshVersion, destination: &Destination, asking: bool) -> Vec<String> {
    let mut options = vec![
        "ClearAllForwardings=yes",
        "RemoteCommand=none",
        "PermitLocalCommand=no",
        "Tunnel=no",
        "ControlMaster=no",
        "ControlPath=none",
        // A dead network ends the connection 12 to 18 s after its last sign of life; `ssh` alone would wait for hours.
        "ServerAliveInterval=6",
        "ServerAliveCountMax=2",
        "ConnectTimeout=15",
        // Why it failed is read from its messages (`ssh_end.rs`): not fewer, and not the debug ones either.
        "LogLevel=INFO",
    ];
    if version >= SESSION_OPTIONS {
        options.extend(UNSET);
    }
    if !asking {
        options.push("BatchMode=yes");
    }
    let mut args: Vec<String> = ["-T", "-a", "-x"].map(str::to_owned).to_vec();
    for option in options {
        args.extend(["-o".to_owned(), option.to_owned()]);
    }
    // Behind `--` a name that looks like an option is a name.
    args.extend(["--", destination.as_str()].map(str::to_owned));
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_of_both_systems_are_read() {
        for (text, version) in [
            ("OpenSSH_10.6p1, OpenSSL 4.0.4 1 Dec 2026\n", SshVersion(10, 6)),
            ("OpenSSH_for_Windows_9.5p2, LibreSSL 3.8.2\r\n", SshVersion(9, 5)),
            ("OpenSSH_8.4p1 Debian-5+deb11u3, OpenSSL 1.1.1w", SshVersion(8, 4)),
            ("OpenSSH_9.0", SshVersion(9, 0)),
        ] {
            assert_eq!(SshVersion::parse(text), Some(version), "{text}");
        }
        for text in [
            "",
            "Dropbear v2022.83",
            "OpenSSH_",
            "OpenSSH_x.1",
            "OpenSSH_9",
            "OpenSSH_9.p1",
        ] {
            assert_eq!(SshVersion::parse(text), None, "{text:?}");
        }
        assert!(SshVersion(8, 4) < OLDEST && SshVersion(7, 9) < OLDEST && OLDEST < SshVersion(10, 0));
    }

    /// The values of `-o` in `args`.
    fn set(args: &[String]) -> Vec<&str> {
        args.windows(2)
            .filter(|w| w[0] == "-o")
            .map(|w| w[1].as_str())
            .collect()
    }

    #[test]
    fn nothing_is_forwarded_and_only_a_click_may_ask() {
        let to = Destination::new("dev@build.example").unwrap();
        for asking in [false, true] {
            let args = args(SshVersion(9, 5), &to, asking, "exec x");
            assert!(args.iter().any(|a| a == "-a") && args.iter().any(|a| a == "-x"));
            let set = set(&args);
            assert!(
                set.contains(&"ClearAllForwardings=yes") && set.contains(&"Tunnel=no"),
                "{set:?}"
            );
            assert_eq!(set.contains(&"BatchMode=yes"), !asking, "{set:?}");
            // These belong to the user.
            for own in [
                "StrictHostKeyChecking",
                "UserKnownHostsFile",
                "UpdateHostKeys",
                "Identity",
                "ProxyJump",
            ] {
                assert!(!set.iter().any(|o| o.starts_with(own)), "{own}");
            }
        }
    }

    #[test]
    fn the_server_stands_behind_the_dashes() {
        let to = Destination::new("build").unwrap();
        let args = args(SshVersion(9, 5), &to, false, "exec x");
        assert_eq!(args[args.len() - 3..], ["--", "build", "exec x"]);
        assert_eq!(args.iter().filter(|a| *a == "build").count(), 1);
        let config = config_args(SshVersion(9, 5), &to);
        assert_eq!(
            (config[0].as_str(), &config[config.len() - 2..]),
            ("-G", &["--".to_owned(), "build".to_owned()][..])
        );
    }

    #[test]
    fn an_old_ssh_gets_only_options_it_knows() {
        let to = Destination::new("build").unwrap();
        for (version, known) in [
            (SshVersion(8, 5), false),
            (SshVersion(8, 6), false),
            (SshVersion(8, 7), true),
            (SshVersion(10, 0), true),
        ] {
            let args = args(version, &to, false, "x");
            assert_eq!(set(&args).contains(&"SessionType=default"), known, "{version:?}");
        }
    }
}
