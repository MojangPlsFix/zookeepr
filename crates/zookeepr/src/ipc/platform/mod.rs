//! Platform syscalls of the core server and its launcher: the listener and stream types, the owner-only bind, the
//! socket-path probe, the peer's user, the boot facts, the detached start and private files. Thin `sys_*` wrappers only;
//! decisions live in `server`, `daemon` and `launch`.
//!
//! Each OS answers with the same functions: Windows in `windows*.rs`; a Unix with what they all share (`unix*.rs`) and a
//! file of its own, `linux.rs`. Another Unix gets a file beside it; until then `unported.rs` refuses what it cannot
//! answer.

mod pindir;
pub use pindir::PinnedDir;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;
#[cfg(unix)]
mod unix_file;
#[cfg(unix)]
pub use unix_file::*;
#[cfg(unix)]
mod tree_unix;
#[cfg(unix)]
pub use tree_unix::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "linux")]
mod login;
#[cfg(target_os = "linux")]
pub use login::*;
#[cfg(not(target_os = "linux"))]
mod no_login;
#[cfg(not(target_os = "linux"))]
pub use no_login::*;
#[cfg(all(unix, not(target_os = "linux")))]
mod unported;
#[cfg(all(unix, not(target_os = "linux")))]
pub use unported::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;
#[cfg(windows)]
mod windows_detach;
#[cfg(windows)]
pub use windows_detach::*;
#[cfg(windows)]
mod windows_end;
#[cfg(windows)]
pub use windows_end::*;
#[cfg(windows)]
mod windows_hand;
#[cfg(windows)]
pub use windows_hand::*;
#[cfg(windows)]
mod windows_file;
#[cfg(windows)]
mod windows_socket;
#[cfg(windows)]
mod windows_start;
#[cfg(windows)]
pub use windows_file::*;
#[cfg(windows)]
pub use windows_start::*;
#[cfg(windows)]
mod tree_windows;
#[cfg(windows)]
pub use tree_windows::*;

#[cfg(test)]
mod socket_tests;

/// Whether a Windows security descriptor in SDDL (owner and DACL) keeps an object to the user `user` (a SID
/// string): the owner is that user, and every ACE that is not a deny allows that user, `SYSTEM` or the
/// Administrators only (who can take any file anyway). A missing or null DACL allows everyone.
#[cfg_attr(not(windows), allow(dead_code))] // pure, so its tests run everywhere
pub fn owner_only_sddl(sddl: &str, user: &str) -> bool {
    let (mut owner, mut dacl) = (None, None);
    let (mut depth, mut section_start) = (0usize, None::<(u8, usize)>);
    let bytes = sddl.as_bytes();
    let mut close = |section: Option<(u8, usize)>, end: usize| match section {
        Some((b'O', start)) => owner = Some(&sddl[start..end]),
        Some((b'D', start)) => dacl = Some(&sddl[start..end]),
        _ => {}
    };
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b':' if depth == 0 && i > 0 && matches!(bytes[i - 1], b'O' | b'G' | b'D' | b'S') => {
                close(section_start, i - 1);
                section_start = Some((bytes[i - 1], i + 1));
            }
            _ => {}
        }
    }
    close(section_start, sddl.len());
    let Some(dacl) = dacl.filter(|d| !d.contains("NO_ACCESS_CONTROL")) else {
        return false;
    };
    let Some(aces) = dacl.find('(').map(|at| &dacl[at..]) else {
        // An empty DACL allows no one.
        return owner == Some(user);
    };
    owner == Some(user)
        && aces.split(['(', ')']).filter(|ace| !ace.is_empty()).all(|ace| {
            let fields: Vec<&str> = ace.split(';').collect();
            match (fields.first(), fields.get(5)) {
                (Some(&("D" | "OD" | "XD")), _) => true,
                (Some(_), Some(&trustee)) => trustee == user || trustee == "SY" || trustee == "BA",
                _ => false,
            }
        })
}

/// The SDDL that makes a Windows object private to the user `sid`: a protected DACL with one Allow ACE, full control
/// for `sid` (inherited by files and subdirectories when `dir`), and `sid` as the owner only for an `elevated` token.
/// Such a token gives what it creates to Administrators, which [`owner_only_sddl`] refuses; a normal token's objects
/// are the user's already, and setting the owner there too made every non-elevated core fail to bind its socket in
/// the run dir ("Access is denied").
#[cfg_attr(not(windows), allow(dead_code))] // pure, so its tests run everywhere
pub fn owner_only_descriptor(sid: &str, dir: bool, elevated: bool) -> String {
    let owner = if elevated { format!("O:{sid}") } else { String::new() };
    let inherit = if dir { "OICI" } else { "" };
    format!("{owner}D:P(A;{inherit};FA;;;{sid})")
}

/// What exists at the socket path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathKind {
    Missing,
    Socket,
    /// A regular file, directory or anything else that is not a socket.
    Other,
}

#[cfg(test)]
mod tests {
    use super::{owner_only_descriptor, owner_only_sddl};

    const ME: &str = "S-1-5-21-1-2-3-1001";

    #[test]
    fn only_a_dacl_for_the_user_alone_is_private() {
        for private in [
            format!("O:{ME}G:{ME}D:P(A;;FA;;;{ME})"),
            format!("O:{ME}D:AI(A;ID;FA;;;{ME})(A;OICIID;FA;;;SY)(A;OICIID;FA;;;BA)"),
            format!("O:{ME}D:P(D;;FA;;;WD)(A;;FA;;;{ME})"),
            format!("O:{ME}D:P"),
        ] {
            assert!(owner_only_sddl(&private, ME), "{private}");
        }
        for shared in [
            format!("O:{ME}D:AI(A;ID;FA;;;{ME})(A;ID;0x1200a9;;;BU)"),
            format!("O:{ME}D:P(A;;FR;;;WD)"),
            format!("O:BAD:P(A;;FA;;;{ME})"),
            format!("O:S-1-5-21-9-9-9-1002D:P(A;;FA;;;{ME})"),
            format!("O:{ME}D:NO_ACCESS_CONTROL"),
            format!("O:{ME}G:{ME}"),
            format!("D:P(A;;FA;;;{ME})"),
            format!("O:{ME}D:P(XA;;FA;;;{ME};(@User.x == 1))"),
            format!("O:{ME}D:P(A;;FA)"),
        ] {
            assert!(!owner_only_sddl(&shared, ME), "{shared}");
        }
    }

    /// An elevated token's files would belong to Administrators, so it names the user as owner; a normal token
    /// keeps the owner it created them with (the user), since setting it broke the non-elevated socket bind.
    #[test]
    fn only_an_elevated_token_sets_the_owner_of_a_private_file() {
        assert_eq!(owner_only_descriptor(ME, false, false), format!("D:P(A;;FA;;;{ME})"));
        assert_eq!(owner_only_descriptor(ME, true, false), format!("D:P(A;OICI;FA;;;{ME})"));
        let elevated = owner_only_descriptor(ME, true, true);
        assert_eq!(elevated, format!("O:{ME}D:P(A;OICI;FA;;;{ME})"));
        assert!(owner_only_sddl(&elevated, ME));
        assert_eq!(
            owner_only_descriptor(ME, false, true),
            format!("O:{ME}D:P(A;;FA;;;{ME})")
        );
    }
}
