//! Size ownership of a terminal (M1.T10, D46, RA-F9, PLAN §Attach): only the active GUI attachment sets the size.
//! Pure: `term::attach` asks these questions under the terminal's locks.
//!
//! - An attachment owns the size only when an `app` connection attached it with `owner:true`; a CLI never does,
//!   and `terminal.read` never resizes.
//! - A newer owner from another connection supersedes the stale one (`CLOSE superseded`); a newer owner on the
//!   same connection only takes the ownership over. Other attachments are untouched.
//! - Hidden and headless terminals keep their last valid geometry: a size outside `1..=MAX_COLS` ×
//!   `1..=MAX_ROWS` is ignored.

use zookeepr_proto::handshake::Role;

/// Widest grid a terminal takes (cells), so that a bad size cannot make the daemon allocate a huge screen.
pub const MAX_COLS: u16 = 2048;
/// Tallest grid a terminal takes (cells).
pub const MAX_ROWS: u16 = 1024;

/// Whether an attach request makes the attachment the size owner.
pub fn is_owner(role: Option<Role>, requested: bool) -> bool {
    requested && role == Some(Role::App)
}

/// Whether `cols`×`rows` is a geometry a terminal takes.
pub fn valid(cols: u16, rows: u16) -> bool {
    (1..=MAX_COLS).contains(&cols) && (1..=MAX_ROWS).contains(&rows)
}

/// What a new attachment does to an existing one of the same terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Displace {
    Keep,
    /// It stays attached but no longer owns the size.
    Demote,
    /// It ends with `CLOSE superseded`.
    Supersede,
}

/// The effect of a new attachment from connection `conn` (`owner` as decided by [`is_owner`]) on an existing one
/// from connection `old_conn` that `old_owner`s the size.
pub fn displace(conn: u64, owner: bool, old_conn: u64, old_owner: bool) -> Displace {
    match (owner && old_owner, conn == old_conn) {
        (false, _) => Displace::Keep,
        (true, true) => Displace::Demote,
        (true, false) => Displace::Supersede,
    }
}

/// Whether a `RESIZE` to `cols`×`rows` from an attachment that does (`owner`) or does not own the size applies.
pub fn applies(owner: bool, cols: u16, rows: u16) -> bool {
    owner && valid(cols, rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_app_owner_request_owns_the_size() {
        assert!(is_owner(Some(Role::App), true));
        assert!(!is_owner(Some(Role::App), false));
        for role in [Role::Cli, Role::Keepalive, Role::Reporter, Role::Unknown] {
            assert!(!is_owner(Some(role), true), "{role:?}");
        }
        assert!(!is_owner(None, true));
    }

    #[test]
    fn geometry_bounds_are_inclusive() {
        assert!(valid(1, 1));
        assert!(valid(MAX_COLS, MAX_ROWS));
        assert!(valid(80, 24));
        assert!(!valid(0, 24));
        assert!(!valid(80, 0));
        assert!(!valid(MAX_COLS + 1, 24));
        assert!(!valid(80, MAX_ROWS + 1));
        assert_eq!((MAX_COLS, MAX_ROWS), (2048, 1024));
    }

    #[test]
    fn a_new_owner_supersedes_another_connections_owner_and_demotes_its_own() {
        assert_eq!(displace(2, true, 1, true), Displace::Supersede);
        assert_eq!(displace(1, true, 1, true), Displace::Demote);
        assert_eq!(displace(2, true, 1, false), Displace::Keep);
        assert_eq!(displace(1, true, 1, false), Displace::Keep);
        assert_eq!(displace(2, false, 1, true), Displace::Keep);
        assert_eq!(displace(1, false, 1, true), Displace::Keep);
    }

    #[test]
    fn only_the_owner_resizes_and_only_to_a_valid_size() {
        assert!(applies(true, 120, 40));
        assert!(!applies(false, 120, 40));
        assert!(!applies(true, 0, 40));
        assert!(!applies(true, 120, 0));
        assert!(!applies(false, 0, 0));
    }
}
