//! Platform socket syscalls of the core server: the listener and stream types, the owner-only bind, the
//! socket-path probe and the peer uid (`SO_PEERCRED`). Thin `sys_*` wrappers only; decisions live in `server`.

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

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;
#[cfg(windows)]
mod windows_hand;
#[cfg(windows)]
pub use windows_hand::*;
#[cfg(windows)]
mod windows_file;
#[cfg(windows)]
pub use windows_file::*;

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
    use super::owner_only_sddl;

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
}
