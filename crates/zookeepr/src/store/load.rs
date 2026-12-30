//! Loading with recovery (D53): executes the `recover::decide` plan against the filesystem.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::io::Env;
use super::publish::{PublishError, publish};
use super::{Kind, Parsed, Plan, Schema, bak_path, decide, parse, quarantine_name};

/// Where the loaded value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Primary,
    Backup,
    /// Nothing usable existed: the caller starts empty (and should log `LoadReport::problems` loudly).
    Empty,
}

#[derive(Debug)]
pub struct LoadReport {
    pub source: Source,
    /// The on-disk version when the loaded document had to be migrated.
    pub migrated_from: Option<u32>,
    /// Bad files moved aside to `<f>.corrupt-<unix>[-n]` (bytes unchanged).
    pub quarantined: Vec<PathBuf>,
    /// One human-readable line per anomaly, naming the files involved; empty on a clean load.
    pub problems: Vec<String>,
}

impl LoadReport {
    /// Logs what was wrong with `file`; the error list has it where nothing usable was left.
    pub fn log(&self, file: &Path) {
        for problem in &self.problems {
            if self.source == Source::Empty {
                tracing::error!(file = %file.display(), %problem, "state file unusable; starting empty");
            } else {
                tracing::warn!(file = %file.display(), %problem, "state file recovered");
            }
        }
    }
}

#[derive(Debug)]
pub struct Loaded<T> {
    /// `None` exactly when `report.source` is `Source::Empty`.
    pub value: Option<T>,
    pub report: LoadReport,
}

#[derive(Debug)]
pub enum LoadError {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    /// The file was written by a newer build (`found == supported`: with values this build does not know). Nothing
    /// was modified.
    TooNew {
        path: PathBuf,
        found: u32,
        supported: u32,
    },
    /// The migrated document could not be published.
    MigrationWrite(PublishError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Io { path, source } => write!(f, "cannot read {}: {source}", path.display()),
            LoadError::TooNew { path, found, supported } if found > supported => {
                write!(
                    f,
                    "{} has version {found}, this build supports up to {supported}",
                    path.display()
                )
            }
            LoadError::TooNew { path, found, .. } => {
                write!(
                    f,
                    "{} (version {found}) holds data of a newer build that this one does not know",
                    path.display()
                )
            }
            LoadError::MigrationWrite(e) => write!(f, "cannot publish the migrated state: {e}"),
        }
    }
}

impl std::error::Error for LoadError {}

enum Probe<T> {
    Missing,
    Found(Parsed<T>),
}

impl<T> Probe<T> {
    fn kind(&self) -> Kind {
        match self {
            Probe::Missing => Kind::Missing,
            Probe::Found(p) => p.kind(),
        }
    }
}

fn probe<T: DeserializeOwned + Serialize>(env: &Env, path: &Path, schema: &Schema) -> Result<Probe<T>, LoadError> {
    match env.fs.read(path) {
        Ok(Some(bytes)) => Ok(Probe::Found(parse(&bytes, schema))),
        Ok(None) => Ok(Probe::Missing),
        Err(source) => Err(LoadError::Io {
            path: path.to_owned(),
            source,
        }),
    }
}

/// Moves `path` aside to the first free `<path>.corrupt-<unix>[-n]`; an existing file is never overwritten.
pub fn quarantine(env: &Env, path: &Path) -> io::Result<PathBuf> {
    const ATTEMPTS: u32 = 1000;
    let unix = env.clock.unix_secs();
    for attempt in 0..ATTEMPTS {
        let to = quarantine_name(path, unix, attempt);
        match env.fs.rename_noreplace(path, &to) {
            Ok(()) => return Ok(to),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "no free quarantine name"))
}

fn quarantine_for_load(env: &Env, path: &Path, report: &mut LoadReport) -> Result<(), LoadError> {
    let to = quarantine(env, path).map_err(|source| LoadError::Io {
        path: path.to_owned(),
        source,
    })?;
    report.quarantined.push(to);
    Ok(())
}

fn describe<T>(path: &Path, probe: &Probe<T>) -> Option<String> {
    match probe {
        Probe::Found(Parsed::Unusable(why)) => Some(format!("{} is unusable ({why})", path.display())),
        Probe::Missing => Some(format!("{} is missing", path.display())),
        _ => None,
    }
}

/// Loads `file` under `schema`.
///
/// - A usable primary wins. If it is older than `schema.current` it is migrated and the result published (so
///   `.bak` keeps the pre-migration bytes); a current-version primary causes no write at all.
/// - A missing or unusable primary falls back to `.bak` (the primary is quarantined first when unusable). This
///   writes nothing else: the next ordinary write republishes the primary.
/// - Neither usable: the bad files are quarantined and `value` is `None`; `report.problems` names both files.
/// - A file from a newer build is an error and nothing is touched.
pub fn load<T: DeserializeOwned + Serialize>(env: &Env, file: &Path, schema: &Schema) -> Result<Loaded<T>, LoadError> {
    let bak = bak_path(file);
    let primary = probe::<T>(env, file, schema)?;
    let backup = if primary.kind() == Kind::Ok {
        None
    } else {
        Some(probe::<T>(env, &bak, schema)?)
    };
    let plan = decide(primary.kind(), backup.as_ref().map_or(Kind::Missing, Probe::kind));

    let mut report = LoadReport {
        source: Source::Primary,
        migrated_from: None,
        quarantined: Vec::new(),
        problems: Vec::new(),
    };
    match (plan, primary, backup) {
        (Plan::UsePrimary, Probe::Found(Parsed::Ok { value, from, migrated }), _) => {
            if let Some(bytes) = migrated {
                publish(env, file, &bytes).map_err(LoadError::MigrationWrite)?;
                report.migrated_from = Some(from);
            }
            Ok(Loaded {
                value: Some(value),
                report,
            })
        }
        (Plan::UseBackup { quarantine_primary }, primary, Some(Probe::Found(Parsed::Ok { value, from, migrated }))) => {
            report.problems.extend(describe(file, &primary));
            if quarantine_primary {
                quarantine_for_load(env, file, &mut report)?;
            }
            report.problems.push(format!("recovered from {}", bak.display()));
            report.source = Source::Backup;
            report.migrated_from = migrated.map(|_| from);
            Ok(Loaded {
                value: Some(value),
                report,
            })
        }
        (
            Plan::Empty {
                quarantine_primary,
                quarantine_bak,
            },
            primary,
            backup,
        ) => {
            // Both files absent is a fresh install, not an anomaly.
            if primary.kind() != Kind::Missing || backup.as_ref().is_some_and(|b| b.kind() != Kind::Missing) {
                report.problems.extend(describe(file, &primary));
                report.problems.extend(backup.as_ref().and_then(|b| describe(&bak, b)));
            }
            if quarantine_primary {
                quarantine_for_load(env, file, &mut report)?;
            }
            if quarantine_bak {
                quarantine_for_load(env, &bak, &mut report)?;
            }
            report.source = Source::Empty;
            Ok(Loaded { value: None, report })
        }
        (Plan::Refuse { version }, primary, _) => {
            let path = if matches!(primary.kind(), Kind::TooNew(_)) {
                file
            } else {
                &bak
            };
            Err(LoadError::TooNew {
                path: path.to_owned(),
                found: version,
                supported: schema.current,
            })
        }
        // `decide` only returns these plans for the verdicts matched above.
        (Plan::UsePrimary | Plan::UseBackup { .. }, ..) => unreachable!("plan contradicts the probed verdicts"),
    }
}
