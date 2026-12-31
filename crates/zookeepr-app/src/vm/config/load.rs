//! Loading `config.toml`: when the file is read again, what a load puts in force and the problems it leaves.
//!
//! Everything that touches the disk goes through [`ConfigFs`]; the rest is pure.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::check::{Problem, check};
use super::edit::{Edit, EditError, Key, ProgramEdit, change, change_program};
use super::keys;
use super::servers::{self, Listed, Step};
use super::sheets::change_sheet;
use super::{Config, ConfigDiff, FILE_NAME, Section, TEMPLATE};
use crate::vm::settings::sheet::steps::{Done, Write};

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
    /// Puts `contents` in the place of the file (of the one a link leads to) in one step, with its permissions. False,
    /// and nothing is written, when its state is no longer `read`. A read-only file is an error.
    fn replace(&self, path: &Path, read: &Stamp, contents: &str) -> io::Result<bool>;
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

    fn replace(&self, path: &Path, read: &Stamp, contents: &str) -> io::Result<bool> {
        (**self).replace(path, read, contents)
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

    fn replace(&self, path: &Path, read: &Stamp, contents: &str) -> io::Result<bool> {
        let Some(FileStamp { at: file, .. }) = read else {
            return Ok(false);
        };
        match replace_file(file, contents, || Ok(self.stamp(path)? == *read)) {
            // Removed since it was read.
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            replaced => replaced,
        }
    }
}

/// [`ConfigFs::replace`] for the file itself, while it is `unchanged`.
fn replace_file(file: &Path, contents: &str, unchanged: impl FnMut() -> io::Result<bool>) -> io::Result<bool> {
    let permissions = std::fs::metadata(file)?.permissions();
    if permissions.readonly() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the file is read-only"));
    }
    // A rename needs no right to the file itself, so ask for it: another user's file stays as it is.
    std::fs::OpenOptions::new().write(true).open(file)?;
    let (temp, new) = create_beside(file)?;
    // From here on `temp` is this call's to remove.
    let landed = write_synced(new, private(permissions, contents), contents).and_then(|()| {
        land(
            unchanged,
            || std::fs::rename(&temp, file),
            cfg!(windows),
            std::thread::sleep,
        )
    });
    if !matches!(landed, Ok(true)) {
        let _ = std::fs::remove_file(&temp);
    }
    landed
}

/// `permissions` for `contents`: without those of other users where it has variables, which may be secrets. On Windows the
/// folder keeps them out.
fn private(permissions: std::fs::Permissions, contents: &str) -> std::fs::Permissions {
    let sections = [
        Section::Variables,
        Section::ProjectVariables,
        Section::WorktreeVariables,
    ];
    // One that does not parse may hold them too.
    let file: Result<toml::Table, _> = contents.trim_start_matches('\u{feff}').parse();
    if file.is_ok_and(|file| !sections.iter().any(|section| file.contains_key(section.name()))) {
        return permissions;
    }
    #[cfg(unix)]
    let permissions = {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::Permissions::from_mode(permissions.mode() & 0o700)
    };
    permissions
}

/// A new hidden file beside `file`. The time in its name keeps it apart from one that a crash left behind.
fn create_beside(file: &Path) -> io::Result<(PathBuf, std::fs::File)> {
    let time = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    let mut name = std::ffi::OsString::from(".");
    name.push(file.file_name().unwrap_or_default());
    name.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        time.unwrap_or_default().as_nanos()
    ));
    let temp = file.with_file_name(name);
    let new = std::fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
    Ok((temp, new))
}

/// `contents` on the disk in `file` with `permissions`, which hold before anything is in it.
fn write_synced(mut file: std::fs::File, permissions: std::fs::Permissions, contents: &str) -> io::Result<()> {
    use std::io::Write;
    file.set_permissions(permissions)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()
}

/// Runs `rename`; with `retry` (Windows) again while another program holds the file (D53). That program may save
/// before it lets go, so each try asks first whether the file is `unchanged`; false, and no rename, once it is not.
fn land(
    mut unchanged: impl FnMut() -> io::Result<bool>,
    mut rename: impl FnMut() -> io::Result<()>,
    retry: bool,
    pause: impl FnMut(Duration),
) -> io::Result<bool> {
    let mut ours = true;
    let mut attempt = || {
        ours = unchanged()?;
        if ours { rename() } else { Ok(()) }
    };
    if retry {
        zookeepr_proto::atomic::rename_retrying(attempt, pause)?;
    } else {
        attempt()?;
    }
    Ok(ours)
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

/// How often a change is worked into the file anew because someone else wrote it meanwhile.
const CHANGE_ROUNDS: usize = 5;

/// Why [`ConfigLoader::change`] wrote nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeError {
    /// The edit does not go with the file's settings, in its own words.
    Refused(String),
    /// The file cannot be changed.
    NotSaved(String),
}

fn mistake() -> ChangeError {
    ChangeError::NotSaved(format!("{FILE_NAME} has a mistake. Fix it first"))
}

pub(super) fn not_edited(e: EditError) -> ChangeError {
    match e {
        EditError::Unparsable(_) => mistake(),
        EditError::ByHand => ChangeError::NotSaved(format!(
            "change it in {FILE_NAME}, which sets it in a form this page does not"
        )),
    }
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
    /// The last load failed: `problems` holds only why.
    broken: bool,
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
            broken: false,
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

    /// The mistake that makes the whole file unusable, as last read.
    pub fn broken(&self) -> Option<&Problem> {
        self.problems.first().filter(|_| self.broken)
    }

    /// Whether the file, as last usable, sets the key at `path`.
    pub fn is_set(&self, path: &str) -> bool {
        self.set.contains(path)
    }

    /// The settings page's change of the key at `path`: what `edit` makes of the settings as the file has them now. The
    /// file is read again first and written only when nobody else wrote it since; else `edit` is asked again over what
    /// they wrote, so an edit from outside is neither lost nor decided against unseen. True when the file was written:
    /// the settings in force follow with the next [`ConfigLoader::check`].
    pub fn change(&self, path: &str, edit: impl Fn(&Config) -> Result<Edit, String>) -> Result<bool, ChangeError> {
        self.rewrite(|text, now| {
            let value = match edit(now).map_err(ChangeError::Refused)? {
                Edit::Keep => return Ok(None),
                Edit::Set(value) => Some(value),
                Edit::Reset => None,
            };
            let made = change(text, Key::at(path), value.as_ref()).map_err(not_edited)?;
            // What stood in its place in alpha 7 would go on deciding.
            if path == keys::SHOW && value.is_none() {
                return change(&made, Key::at(keys::OS_TOASTS), None)
                    .map(Some)
                    .map_err(not_edited);
            }
            Ok(Some(made))
        })
    }

    /// [`ConfigLoader::change`] for the lists of the settings page; what it did, and whether the file was written.
    pub fn change_sheet(&self, write: &Write) -> Result<(bool, Done), ChangeError> {
        let done = RefCell::new(Done::default());
        let written = self.rewrite(|text, now| {
            let (made, did) = change_sheet(text, now, write)?;
            *done.borrow_mut() = did;
            Ok(Some(made))
        })?;
        Ok((written, done.into_inner()))
    }

    /// [`ConfigLoader::change`] for `[servers]`: what `edit` makes of the entries the file has now, in one write.
    pub fn change_servers(&self, edit: impl Fn(&Listed) -> Result<Vec<Step>, String>) -> Result<bool, ChangeError> {
        self.rewrite(|text, now| {
            let steps = edit(&now.listed(text)).map_err(ChangeError::Refused)?;
            servers::apply(text, &steps, &now.environments)
                .map(Some)
                .map_err(not_edited)
        })
    }

    /// [`ConfigLoader::change`] for `[[programs]]`: `edit` over the entries the file has now.
    pub fn change_program(&self, edit: &ProgramEdit) -> Result<bool, ChangeError> {
        self.rewrite(|text, now| match edit.refusal(&now.programs) {
            Some(why) => Err(ChangeError::Refused(why)),
            None => change_program(text, edit).map(Some).map_err(not_edited),
        })
    }

    /// Writes what `make` makes of the file's text and settings as they are now; `None` leaves it.
    fn rewrite(
        &self,
        make: impl Fn(&str, &Config) -> Result<Option<String>, ChangeError>,
    ) -> Result<bool, ChangeError> {
        let file = self.paths.file();
        let not_saved = |e: io::Error| ChangeError::NotSaved(e.to_string());
        let unread = |e: io::Error| ChangeError::NotSaved(format!("{FILE_NAME} cannot be read ({e})"));
        for _ in 0..CHANGE_ROUNDS {
            self.ensure_template().map_err(ChangeError::NotSaved)?;
            let stamp = self.fs.stamp(file).map_err(unread)?;
            let Some(text) = self.fs.read(file).map_err(unread)? else {
                continue;
            };
            let now = check(&text, &self.config, &self.actions).map_err(|_| mistake())?;
            let Some(new) = make(&text, &now.config)?.filter(|new| *new != text) else {
                return Ok(false);
            };
            if self.fs.replace(file, &stamp, &new).map_err(not_saved)? {
                return Ok(true);
            }
        }
        Err(ChangeError::NotSaved(format!(
            "another program keeps writing {FILE_NAME}"
        )))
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
                self.broken = false;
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
        self.broken = true;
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

#[cfg(test)]
mod tests {
    use super::*;
    use zookeepr_proto::atomic::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, RENAME_ATTEMPTS};

    /// [`land`] while the rename fails with `errors` one after the other, and another program saves the file before
    /// look number `saved`: the outcome, and how often the rename ran.
    fn landed(errors: &[i32], retry: bool, saved: usize) -> (Result<bool, Option<i32>>, usize) {
        let (mut looks, mut renames) = (0, 0);
        let outcome = land(
            || {
                looks += 1;
                Ok(looks < saved)
            },
            || {
                renames += 1;
                let error = errors.get(renames - 1);
                error.map_or(Ok(()), |code| Err(io::Error::from_raw_os_error(*code)))
            },
            retry,
            |_| {},
        );
        (outcome.map_err(|e| e.raw_os_error()), renames)
    }

    /// AC-CONFIG-09: the program that holds the file saves it before it lets go, in any of the pauses.
    #[test]
    fn a_rename_tried_again_does_not_overwrite_what_was_saved_meanwhile() {
        let held = [ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_ACCESS_DENIED];
        assert_eq!(landed(&held, true, usize::MAX), (Ok(true), 4));
        for saved in 1..=4 {
            assert_eq!(landed(&held, true, saved), (Ok(false), saved - 1));
        }
        let always = [ERROR_ACCESS_DENIED; RENAME_ATTEMPTS as usize];
        assert_eq!(landed(&always, true, usize::MAX).0, Err(Some(ERROR_ACCESS_DENIED)));
        // Without the retry the codes mean something else.
        assert_eq!(landed(&held, false, usize::MAX), (Err(Some(ERROR_ACCESS_DENIED)), 1));
        assert_eq!(landed(&[], false, 1), (Ok(false), 0));
    }
}
