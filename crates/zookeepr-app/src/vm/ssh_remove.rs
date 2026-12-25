//! Taking zookeepr off a server again (AC-SSH-43): the script that does it and what its answer means. Pure;
//! `ssh_remove.rs` runs it.

use super::server::{End, Server};
use super::server_words;
use super::ssh_end::{self, Local, Said, Stage};
use super::status::sanitize_msg;

/// The script (`assets/ssh-remove.sh`): functions, which [`script`] calls in its last line.
pub const SCRIPT: &str = include_str!("../../assets/ssh-remove.sh");

/// The script with its call: `id` marks its answer, `root` is the folder below the home there. The call comes last, so
/// that no part of the text does anything without the rest.
pub fn script(id: &str, root: &str, isolated: bool) -> String {
    let isolated = u8::from(isolated);
    format!("{SCRIPT}\nzookeepr_leaves '{id}' '{root}' '{isolated}'\n")
}

/// Why zookeepr is still on the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    /// No connection.
    NoLink(End),
    /// It was installed there on its own, with the installer.
    Own,
    /// It said why.
    Refused(String),
}

/// What came of the script, whose run ended with `code` and `said` this. The user started it, so `local` may be asked.
pub fn outcome(id: &str, code: Option<i32>, said: &Said, local: impl FnOnce() -> Local) -> Result<(), Kept> {
    let answer = said
        .printed
        .lines()
        .rev()
        .find_map(|line| line.trim_end().strip_prefix(id)?.strip_prefix(' '));
    match answer.map(|answer| answer.split_once(' ').unwrap_or((answer, ""))) {
        Some(("removed", _)) => Ok(()),
        Some(("own", _)) => Err(Kept::Own),
        Some((_, why)) => Err(Kept::Refused(sanitize_msg(why))),
        None => Err(match ssh_end::end(Stage::Connecting, code, said, true, local) {
            End::NotInstalled(why) => Kept::Refused(why),
            end => Kept::NoLink(end),
        }),
    }
}

/// `copy.server_uninstall_failed`: the server stays in the list, and why.
pub fn failure(server: &Server, kept: &Kept) -> String {
    let name = server.name();
    let why = match kept {
        Kept::NoLink(end) => server_words::failure(server, end),
        Kept::Own => "It was installed there with its own installer. Remove the server here without the tick, or run \
             install.sh --uninstall there."
            .to_owned(),
        Kept::Refused(why) => format!("The server says: {}.", why.trim_end_matches('.')),
    };
    format!("zookeepr is still on {name}. {why}")
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::model::ServerKey;

    use super::*;
    use crate::vm::server::Destination;

    fn said(printed: &str, errors: &[&str]) -> Said {
        Said {
            printed: printed.to_owned(),
            errors: errors.iter().map(|line| (*line).to_owned()).collect(),
        }
    }

    fn outcome(id: &str, code: Option<i32>, said: &Said) -> Result<(), Kept> {
        super::outcome(id, code, said, || Local::Unknown)
    }

    #[test]
    fn only_the_scripts_own_word_counts_as_removed() {
        let of = |printed: &str, code| outcome("k7", Some(code), &said(printed, &[]));
        assert_eq!(of("Welcome!\n\nk7 removed\n", 0), Ok(()));
        assert_eq!(of("\nk7 removed\r\n", 0), Ok(()));
        assert_eq!(of("\nk7 own\n", 0), Err(Kept::Own));
        assert_eq!(
            of("\nk7 kept its core is\u{1b}still running\n", 0),
            Err(Kept::Refused("its core is still running".into()))
        );
        assert_eq!(of("k71 removed\nremoved\n", 0), Err(Kept::Refused("removed".into())));
        let refused = said("", &["dev@h: Permission denied (publickey)."]);
        assert_eq!(outcome("k7", Some(255), &refused), Err(Kept::NoLink(End::SignIn)));
        assert_eq!(
            outcome("k7", Some(2), &said("", &["rm: cannot remove 'x': Permission denied"])),
            Err(Kept::Refused("rm: cannot remove 'x': Permission denied".into()))
        );
    }

    #[test]
    fn a_failure_says_that_it_is_still_there_and_why() {
        let server = Server {
            key: ServerKey::new("box").unwrap(),
            destination: Destination::new("dev@box").unwrap(),
            name: None,
        };
        for (kept, why) in [
            (Kept::NoLink(End::SignIn), "did not accept the sign-in"),
            (Kept::Own, "install.sh --uninstall"),
            (
                Kept::Refused("its core is still running".into()),
                "says: its core is still running.",
            ),
        ] {
            let text = failure(&server, &kept);
            assert!(
                text.starts_with("zookeepr is still on box. ") && text.contains(why),
                "{text}"
            );
        }
    }

    #[test]
    fn the_last_line_is_what_runs_it() {
        let text = script("a1", ".local/share/zookeepr", false);
        assert!(text.ends_with("}\n\nzookeepr_leaves 'a1' '.local/share/zookeepr' '0'\n"));
        assert!(script("a1", "r", true).ends_with(" 'a1' 'r' '1'\n"));
        assert!(!SCRIPT.contains('\r'));
    }
}
