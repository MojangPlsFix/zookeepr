//! What git's last lines mean for the user: one sentence each (pure). Git runs with `LC_ALL=C`; its own words go to the log.

use zookeepr_proto::clone::{CANCELLED, FOLDER};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::repo_address::{Address, Scheme};

/// Why git did not clone; of two that it says, the first here counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    DiskFull,
    /// The server's SSH key is not the one that is known here.
    ChangedKey,
    /// None is known.
    UnknownKey,
    /// Received, but its files could not be written.
    Files,
    SignIn,
    NoConnection,
    NotFound,
    #[default]
    Other,
}

/// What of git's, curl's and OpenSSH's messages tells it, the first that is found.
const SIGNS: [(Why, &[&str]); 7] = [
    (
        Why::DiskFull,
        &[
            "no space left on device",
            "disk quota exceeded",
            "not enough space on the disk",
        ],
    ),
    (Why::ChangedKey, &["remote host identification has changed"]),
    (Why::UnknownKey, &["host key verification failed"]),
    (Why::Files, &["clone succeeded, but checkout failed"]),
    (
        Why::SignIn,
        &[
            "could not read username",
            "could not read password",
            "authentication failed",
            "terminal prompts disabled",
            "access denied",
            "permission denied (",
            "too many authentication failures",
            "returned error: 401",
            "returned error: 403",
        ],
    ),
    (
        Why::NoConnection,
        &[
            "could not resolve host",
            "could not resolve proxy",
            "failed to connect",
            "couldn't connect",
            "could not connect",
            "connection refused",
            "connection timed out",
            "operation timed out",
            "connection reset",
            "connection closed by",
            "network is unreachable",
            "no route to host",
            "early eof",
            "unexpected disconnect",
            "empty reply from server",
        ],
    ),
    (
        Why::NotFound,
        &[
            "repository not found",
            "' not found",
            "could not be found",
            "does not appear to be a git repository",
            "returned error: 404",
            "returned error: 410",
        ],
    ),
];

/// What a line of git's tells of its failure.
#[must_use]
pub fn why(said: &str) -> Why {
    let said = said.to_lowercase();
    SIGNS
        .iter()
        .find(|(_, signs)| signs.iter().any(|sign| said.contains(sign)))
        .map_or(Why::Other, |(why, _)| *why)
}

/// The sentence for the user. `address` is the one git had last.
#[must_use]
pub fn error(why: Why, address: &Address) -> ErrorBody {
    let (host, name) = (&address.host, &address.name);
    let ssh = address.scheme == Scheme::Ssh;
    match why {
        Why::DiskFull => ErrorBody::new(
            ErrorCode::GitFailed,
            format!("The disk is full: {name} was not cloned."),
        )
        .with_detail(FOLDER),
        Why::UnknownKey => ErrorBody::new(
            ErrorCode::NeedsUser,
            format!("Can't sign in to {host}: its SSH key is not known on this machine yet."),
        )
        .with_hint(format!(
            "the user connects once in a terminal, `ssh -T git@{host}`, and confirms the key"
        )),
        Why::ChangedKey => ErrorBody::new(
            ErrorCode::NeedsUser,
            format!("Can't sign in to {host}: its SSH key is another one than this machine knows."),
        ),
        Why::SignIn if ssh => ErrorBody::new(
            ErrorCode::NeedsUser,
            format!("Can't sign in to {host}: git has no login for it here, and it takes no SSH key of yours."),
        )
        .with_hint("the user signs in with git in a terminal, or adds his SSH key there"),
        Why::SignIn => ErrorBody::new(ErrorCode::NeedsUser, format!("Can't sign in to {host}.")),
        Why::NoConnection => ErrorBody::new(ErrorCode::NotConnected, format!("There is no connection to {host}.")),
        Why::NotFound => ErrorBody::new(
            ErrorCode::GitFailed,
            format!("{host} has no repository {name}, or you have no access to it."),
        ),
        Why::Files => ErrorBody::new(
            ErrorCode::GitFailed,
            format!("{name} was received, but git could not write its files here."),
        )
        .with_detail(FOLDER),
        Why::Other => ErrorBody::new(
            ErrorCode::GitFailed,
            format!("Git could not clone {name}. What it said is in the core's log."),
        ),
    }
}

/// Nothing came for `minutes`.
#[must_use]
pub fn quiet(address: &Address, minutes: u64) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Timeout,
        format!(
            "{} sent nothing for {minutes} minutes, so {} was not cloned.",
            address.host, address.name
        ),
    )
}

#[must_use]
pub fn cancelled(name: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::GitFailed, format!("Cloning {name} was cancelled.")).with_detail(CANCELLED)
}

#[must_use]
pub fn stopped(name: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::Busy, format!("The core ended while it cloned {name}."))
}

/// No git that can be started.
#[must_use]
pub fn no_git() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::GitMissing,
        "Git is not installed on this machine, and cloning needs it.",
    )
    .with_hint("install git; if it is installed, see to it that it is on PATH and run `zookeepr core restart`")
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::repo_address::{Parsed, parse};

    use super::*;

    #[test]
    fn gits_words_are_understood() {
        // Each as git 2.98, curl and OpenSSH 9 wrote it.
        let trailer = "fatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.\n";
        for (said, want) in [
            (
                "fatal: could not read Username for 'https://github.com': terminal prompts disabled\n".to_owned(),
                Why::SignIn,
            ),
            ("fatal: Authentication failed for 'https://h/zoo/'\n".to_owned(), Why::SignIn),
            (format!("git@github.com: Permission denied (publickey).\r\n{trailer}"), Why::SignIn),
            (
                "fatal: unable to access 'https://h/zoo/': The requested URL returned error: 403\n".to_owned(),
                Why::SignIn,
            ),
            (format!("Host key verification failed.\r\n{trailer}"), Why::UnknownKey),
            (
                format!(
                    "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\r\nHost key verification failed.\r\n{trailer}"
                ),
                Why::ChangedKey,
            ),
            (format!("ERROR: Repository not found.\n{trailer}"), Why::NotFound),
            (
                "remote: Repository not found.\nfatal: repository 'https://github.com/o/zoo.git/' not found\n".to_owned(),
                Why::NotFound,
            ),
            (
                "fatal: unable to access 'https://nohost.invalid/x/': Could not resolve host: nohost.invalid\n".to_owned(),
                Why::NoConnection,
            ),
            (
                format!("ssh: Could not resolve hostname nohost.invalid: Name or service not known\r\n{trailer}"),
                Why::NoConnection,
            ),
            (
                "error: RPC failed; curl 56 Recv failure: Connection reset by peer\nfatal: early EOF\n".to_owned(),
                Why::NoConnection,
            ),
            (
                "fatal: write error: No space left on device\nfatal: fetch-pack: invalid index-pack output\n".to_owned(),
                Why::DiskFull,
            ),
            (
                "error: invalid path 'aux.c'\nfatal: unable to checkout working tree\nwarning: Clone succeeded, but checkout failed.\n"
                    .to_owned(),
                Why::Files,
            ),
            (trailer.to_owned(), Why::Other),
            ("fatal: transport 'file' not allowed\n".to_owned(), Why::Other),
        ] {
            assert_eq!(said.lines().map(why).min(), Some(want), "{said}");
        }
    }

    #[test]
    fn every_failure_is_one_sentence_with_a_code_to_act_on() {
        let address = |text: &str| match parse(text) {
            Parsed::Address(address) => address,
            other => panic!("{other:?}"),
        };
        let (https, ssh) = (address("https://h.example/o/zoo"), address("git@h.example:o/zoo"));
        for (why, code) in [
            (Why::DiskFull, ErrorCode::GitFailed),
            (Why::UnknownKey, ErrorCode::NeedsUser),
            (Why::ChangedKey, ErrorCode::NeedsUser),
            (Why::SignIn, ErrorCode::NeedsUser),
            (Why::NoConnection, ErrorCode::NotConnected),
            (Why::NotFound, ErrorCode::GitFailed),
            (Why::Files, ErrorCode::GitFailed),
        ] {
            for address in [&https, &ssh] {
                let error = error(why, address);
                assert_eq!(error.code, code, "{why:?}");
                let folder = matches!(why, Why::DiskFull | Why::Files).then_some(FOLDER);
                assert_eq!(error.detail.as_deref(), folder, "{why:?}: is another folder of use");
                assert!(
                    error.message.ends_with('.') && !error.message.contains('\n'),
                    "{}",
                    error.message
                );
                assert!(
                    error.message.contains("h.example") || error.message.contains("zoo"),
                    "{}",
                    error.message
                );
            }
        }
        assert!(
            error(Why::SignIn, &ssh).message.contains("SSH key"),
            "both ways were tried"
        );
        assert!(!error(Why::SignIn, &https).message.contains("SSH"), "it was not tried");
        assert_eq!(cancelled("zoo").detail.as_deref(), Some(CANCELLED));
        assert_eq!(quiet(&https, 5).code, ErrorCode::Timeout);
    }
}
