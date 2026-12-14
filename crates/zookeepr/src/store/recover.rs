//! Pure: the load-time recovery decision table and the quarantine naming.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::schema::Kind;

/// What `load` must do, decided from the verdicts on the primary and the `.bak`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// The primary is fine: use it (and publish its migration if it was old).
    UsePrimary,
    /// The primary is missing or unusable: use `.bak`, after quarantining the primary when `quarantine_primary`.
    UseBackup { quarantine_primary: bool },
    /// Nothing usable: start empty; the bad files that exist are quarantined, never deleted.
    Empty {
        quarantine_primary: bool,
        quarantine_bak: bool,
    },
    /// A file was written by a newer build: touch nothing and report.
    Refuse { version: u32 },
}

/// The recovery table (D53):
///
/// | primary   | `.bak`    | plan                                   |
/// |-----------|-----------|----------------------------------------|
/// | ok        | any       | use primary                            |
/// | too new   | any       | refuse                                 |
/// | missing   | ok        | use `.bak`                             |
/// | unusable  | ok        | quarantine primary, use `.bak`         |
/// | missing/unusable | too new | refuse                            |
/// | missing   | missing   | empty                                  |
/// | unusable  | missing   | quarantine primary, empty              |
/// | missing   | unusable  | quarantine `.bak`, empty               |
/// | unusable  | unusable  | quarantine both, empty                 |
pub fn decide(primary: Kind, bak: Kind) -> Plan {
    let quarantine_primary = match primary {
        Kind::Ok => return Plan::UsePrimary,
        Kind::TooNew(version) => return Plan::Refuse { version },
        Kind::Unusable => true,
        Kind::Missing => false,
    };
    match bak {
        Kind::Ok => Plan::UseBackup { quarantine_primary },
        Kind::TooNew(version) => Plan::Refuse { version },
        Kind::Missing => Plan::Empty {
            quarantine_primary,
            quarantine_bak: false,
        },
        Kind::Unusable => Plan::Empty {
            quarantine_primary,
            quarantine_bak: true,
        },
    }
}

/// `<path>.corrupt-<unix>` for `attempt == 0`, then `<path>.corrupt-<unix>-<attempt>`.
pub fn quarantine_name(path: &Path, unix_secs: u64, attempt: u32) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_owned();
    name.push(format!(".corrupt-{unix_secs}"));
    if attempt > 0 {
        name.push(format!("-{attempt}"));
    }
    PathBuf::from(name)
}

/// `<path>.bak`.
pub fn bak_path(path: &Path) -> PathBuf {
    suffixed(path, ".bak")
}

/// `<path>.tmp.<pid>`.
pub fn tmp_path(path: &Path, pid: u32) -> PathBuf {
    suffixed(path, &format!(".tmp.{pid}"))
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}
