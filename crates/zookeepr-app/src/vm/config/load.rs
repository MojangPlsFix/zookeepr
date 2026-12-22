//! Loading `config.toml`: when the file is read again, what a load puts in force and the problems it leaves.
//!
//! Everything that touches the disk goes through [`ConfigFs`]; the rest is pure.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::check::{Problem, check};
use super::{Config, ConfigDiff, FILE_NAME, TEMPLATE};

/// What tells one state of the file from another without reading it. The size and the file a link leads to count
/// beside the time: a half-written file and the finished one can carry the same time, and so do the files of some
/// dotfile managers (Nix dates everything 1970).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStamp {
    pub modified: SystemTime,
    pub len: u64,
    /// The file itself, behind any link.
    pub at: PathBuf,
}

/// `None`: the file does not exist.
pub type Stamp = Option<FileStamp>;

/// The disk, as the config loader needs it.
pub trait ConfigFs {
    /// The file's state; `Ok(None)` when it does not exist.
    fn stamp(&self, path: &Path) -> io::Result<Stamp>;
    /// Contents; `Ok(None)` when the file does not exist.
    fn read(&self, path: &Path) -> io::Result<Option<String>>;
    /// Creates parent directories and the file, failing with `AlreadyExists` when it exists.
    fn create_new(&self, path: &Path, contents: &str) -> io::Result<()>;
}

/// A boxed file system, so the app can keep one loader type whatever disk it reads (the real one or a test's).
impl<T: ConfigFs + ?Sized> ConfigFs for Box<T> {
    fn stamp(&self, path: &Path) -> io::Result<Stamp> {
        (**self).stamp(path)
    }

    fn read(&self, path: &Path) -> io::Result<Option<String>> {
        (**self).read(path)
    }

    fn create_new(&self, path: &Path, contents: &str) -> io::Result<()> {
        (**self).create_new(path, contents)
    }
}

/// [`ConfigFs`] over `std::fs`.
#[derive(Debug, Clone, Copy, Default)]
pub struct StdFs;

impl ConfigFs for StdFs {
    fn stamp(&self, path: &Path) -> io::Result<Stamp> {
        let found = std::fs::metadata(path).and_then(|meta| {
            Ok(FileStamp {
                modified: meta.modified()?,
                len: meta.len(),
                at: std::fs::canonicalize(path)?,
            })
        });
        match found {
            Ok(stamp) => Ok(Some(stamp)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn read(&self, path: &Path) -> io::Result<Option<String>> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn create_new(&self, path: &Path, contents: &str) -> io::Result<()> {
        use std::io::Write;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
        file.write_all(contents.as_bytes())
    }
}

/// Where the config file and the logs live, resolved from the instance layout's directories (D52).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigPaths {
    file: PathBuf,
    logs: PathBuf,
}

impl ConfigPaths {
    /// `config_dir` and `state_dir` are the layout's `config` and `state` (`app.log` and `core.log` live in the
    /// state directory).
    pub fn new(config_dir: &Path, state_dir: &Path) -> Self {
        Self {
            file: config_dir.join(FILE_NAME),
            logs: state_dir.to_path_buf(),
        }
    }

    /// `config.toml`.
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The folder "Open logs folder" shows.
    pub fn logs_dir(&self) -> &Path {
        &self.logs
    }
}

/// The most links followed from the config file to the file itself, as Linux's own limit.
const MAX_LINKS: usize = 40;

/// The folders where a save of `file` shows: its own and, through links (`link_target` reads one), those of every
/// file on the way to the real one.
pub fn watched_dirs(file: &Path, link_target: impl Fn(&Path) -> Option<PathBuf>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut at = file.to_path_buf();
    for _ in 0..MAX_LINKS {
        let Some(dir) = at.parent().map(Path::to_path_buf) else {
            break;
        };
        let target = link_target(&at);
        if !dirs.contains(&dir) {
            dirs.push(dir.clone());
        }
        match target {
            Some(target) => at = dir.join(target),
            None => break,
        }
    }
    dirs
}

/// What triggered a reload check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// The window gained focus: reload only when the file changed since the last load.
    Focus,
    /// Something in the file's folder changed. As [`Trigger::Focus`], but a file that is gone or empty is left alone:
    /// an editor may be between removing the old file and writing the new one. The next focus takes it as it is.
    Change,
    /// The "Reload config" action (`config.reload`): reload regardless.
    Action,
}

/// The reload decision (AC-PROTO-46, AC-STATE-26): `last` is the stamp of the last load (`None` when it could not be
/// read), `now` the current one.
pub fn should_reload(trigger: Trigger, last: Option<&Stamp>, now: &Stamp) -> bool {
    match trigger {
        Trigger::Action => true,
        Trigger::Focus => last != Some(now),
        Trigger::Change => last != Some(now) && now.as_ref().is_some_and(|s| s.len > 0),
    }
}

/// The outcome of a reload check. Only `Applied` is pushed to the cores with `core.settings` (once per reload,
/// whether or not the contents changed). What is wrong with the file is in [`ConfigLoader::problems`] either way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reload {
    /// Nothing was read: the file is as it was.
    Skipped,
    /// The new settings are in force; the sections that differ from those before.
    Applied(ConfigDiff),
    /// The file could not be used at all; the settings in force stay.
    Failed,
}

/// Owns the settings in force, the state of the file they were read from and what is wrong with it.
pub struct ConfigLoader<F> {
    fs: F,
    paths: ConfigPaths,
    /// Every action id `[keys]` may name.
    actions: Vec<&'static str>,
    config: Config,
    /// `None` until the file could be read, and after it could not.
    stamp: Option<Stamp>,
    /// A load succeeded: the settings are the user's, not the defaults standing in for an unusable file.
    usable: bool,
    problems: Vec<Problem>,
    set: BTreeSet<String>,
}

impl<F: ConfigFs> ConfigLoader<F> {
    /// Startup: writes the template when the file does not exist, then loads. An unusable file leaves the defaults in
    /// force and [`ConfigLoader::usable`] false. The third value is why the template could not be written.
    pub fn start(fs: F, paths: ConfigPaths, actions: Vec<&'static str>) -> (Self, Reload, Option<String>) {
        let mut loader = Self {
            fs,
            paths,
            actions,
            config: Config::default(),
            stamp: None,
            usable: false,
            problems: Vec::new(),
            set: BTreeSet::new(),
        };
        let template_error = loader.ensure_template().err();
        let result = loader.load();
        (loader, result, template_error)
    }

    /// The settings in force.
    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn paths(&self) -> &ConfigPaths {
        &self.paths
    }

    /// Whether the settings in force come from the user's file. False from a start with an unusable file until it is
    /// fixed: nobody but this app may act on the defaults then (AC-CONFIG-03).
    pub fn usable(&self) -> bool {
        self.usable
    }

    /// What is wrong with the file as last read, in file order.
    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }

    /// Checks the file for `trigger` and loads it when due.
    pub fn check(&mut self, trigger: Trigger) -> Reload {
        if trigger != Trigger::Action {
            match self.fs.stamp(self.paths.file()) {
                Ok(now) if !should_reload(trigger, self.stamp.as_ref(), &now) => return Reload::Skipped,
                Ok(_) => {}
                Err(e) => return self.unreadable(&e),
            }
        }
        self.load()
    }

    /// "Open config": the path to hand to the opener. A deleted file is recreated from the template first.
    pub fn open_config_path(&self) -> Result<PathBuf, String> {
        self.ensure_template()?;
        Ok(self.paths.file().to_path_buf())
    }

    /// Reads the file and, when usable, makes it the config in force. The stamp is taken before the read so that
    /// a write racing with the read is picked up by the next check.
    fn load(&mut self) -> Reload {
        let read = self
            .fs
            .stamp(self.paths.file())
            .and_then(|stamp| Ok((stamp, self.fs.read(self.paths.file())?)));
        let (stamp, text) = match read {
            Ok(read) => read,
            Err(e) => return self.unreadable(&e),
        };
        // A missing file means defaults; a broken one is not retried until it changes again.
        self.stamp = Some(stamp);
        match check(&text.unwrap_or_default(), &self.config, &self.actions) {
            Ok(checked) => {
                // Nothing followed the defaults an unusable file started with, so all of the first usable one is new.
                let diff = if self.usable {
                    self.config.diff(&checked.config)
                } else {
                    ConfigDiff::all()
                };
                self.usable = true;
                self.config = checked.config;
                self.problems = checked.problems;
                self.set = checked.set;
                Reload::Applied(diff)
            }
            Err(e) => self.failed(e.line, e.what),
        }
    }

    /// The file or its state could not be read: the next check tries again, whatever the state is then.
    fn unreadable(&mut self, e: &io::Error) -> Reload {
        self.stamp = None;
        self.failed(None, format!("the file cannot be read ({e})"))
    }

    fn failed(&mut self, line: Option<usize>, what: String) -> Reload {
        let instead = if self.usable {
            "The settings from before stay"
        } else {
            "This window uses the defaults until it is fixed"
        };
        self.problems = vec![Problem {
            line,
            key: None,
            what,
            instead: instead.to_owned(),
        }];
        Reload::Failed
    }

    /// Writes the template unless the file exists. The existing file is never touched.
    fn ensure_template(&self) -> Result<(), String> {
        match self.fs.create_new(self.paths.file(), TEMPLATE) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}
