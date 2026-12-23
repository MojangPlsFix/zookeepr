//! `errors.json` and `app-errors.json` on disk. The daemon, the app and the command line all change them, so each
//! change is a read and an atomic write under `errors.lock`; nobody keeps a copy.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use zookeepr_proto::errors::{APP_FILE, CORE_FILE, ErrorsFile, ErrorsList, LOCK_FILE, SCHEMA, tidy};

use crate::store::{self, Env, Parsed, bak_path, parse, publish, to_bytes};

/// Tries for `errors.lock`: another process's change takes milliseconds, on a busy disk seconds.
const LOCK_TRIES: u32 = 1000;
const LOCK_POLL: Duration = Duration::from_millis(10);

/// The end of a removal: a file that was not there is gone too.
fn gone(removed: io::Result<()>) -> io::Result<()> {
    match removed {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

/// The files of one state dir.
#[derive(Clone, Debug)]
pub struct Files {
    dir: PathBuf,
}

impl Files {
    pub fn new(state: &Path) -> Files {
        Files { dir: state.to_owned() }
    }

    /// `errors.lock`, held until dropped.
    fn lock(&self) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join(LOCK_FILE))?;
        for _ in 0..LOCK_TRIES {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) => thread::sleep(LOCK_POLL),
                Err(TryLockError::Error(err)) => return Err(err),
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    }

    /// What `name` holds, empty when it is missing or damaged. Takes no lock and changes nothing: a write replaces
    /// the file whole.
    pub fn read(&self, name: &str) -> Result<ErrorsFile, String> {
        let path = self.dir.join(name);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(ErrorsFile::default()),
            Err(err) => return Err(format!("cannot read {}: {err}", path.display())),
        };
        match parse::<ErrorsFile>(&bytes, &SCHEMA) {
            Parsed::Ok { mut value, .. } => {
                // Any process of the user may have written it, and what is read here ends up in a terminal.
                value.errors = tidy(value.errors);
                Ok(value)
            }
            Parsed::TooNew(_) => Err(format!("{} was written by a newer zookeepr", path.display())),
            Parsed::Unusable(_) => Ok(ErrorsFile::default()),
        }
    }

    /// Changes `name`; one written by a newer build stays as it is.
    pub fn change(&self, name: &str, change: impl FnOnce(&mut ErrorsFile)) -> Result<(), String> {
        let path = self.dir.join(name);
        let _lock = self.lock().map_err(|err| format!("{}: {err}", path.display()))?;
        Files::change_locked(&path, change)
    }

    /// [`Files::change`] on `path` with `errors.lock` held.
    fn change_locked(path: &Path, change: impl FnOnce(&mut ErrorsFile)) -> Result<(), String> {
        let failed = |err: &dyn std::fmt::Display| format!("{}: {err}", path.display());
        let env = Env::system();
        let loaded = store::load::<ErrorsFile>(&env, path, &SCHEMA).map_err(|err| err.to_string())?;
        let mut file = loaded.value.unwrap_or_default();
        change(&mut file);
        let bytes = to_bytes(&file).map_err(|err| failed(&err))?;
        publish(&env, path, &bytes).map_err(|err| failed(&err))
    }

    /// Empties both files, the copies of their last versions with them; how many errors there were.
    pub fn clear(&self) -> Result<usize, String> {
        let mut cleared = 0;
        for name in [CORE_FILE, APP_FILE] {
            let path = self.dir.join(name);
            let bak = bak_path(&path);
            // A copy without its file still holds errors: the next change would bring them back.
            if !path.exists() && !bak.exists() {
                continue;
            }
            let _lock = self.lock().map_err(|err| format!("{}: {err}", path.display()))?;
            Files::change_locked(&path, |file| {
                cleared += file.errors.len();
                file.errors.clear();
            })?;
            gone(fs::remove_file(&bak)).map_err(|err| format!("cannot remove {}: {err}", bak.display()))?;
        }
        Ok(cleared)
    }

    /// Keeps `list` as the errors of the Windows app, in place of the ones it sent before.
    pub fn keep_app(&self, list: ErrorsList) -> Result<(), String> {
        self.change(APP_FILE, |file| {
            file.errors = tidy(list.errors);
        })
    }
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::errors::{KeptError, MAX_ERRORS};

    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(what: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("zk-errors-{what}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn error(message: &str) -> KeptError {
        KeptError {
            message: message.into(),
            crash: false,
            place: String::new(),
            count: 1,
            first_ms: 1,
            last_ms: 1,
            build: "b".into(),
            system: "s".into(),
            shown: false,
        }
    }

    /// AC-ERR-03: clearing leaves no error behind, not in a backup either, and keeps the app's own notes.
    #[test]
    fn clearing_leaves_no_error_on_disk() {
        let dir = Dir::new("clear");
        let files = Files::new(&dir.0);
        assert_eq!(files.clear(), Ok(0));
        assert!(
            fs::read_dir(&dir.0).unwrap().next().is_none(),
            "nothing to clear writes nothing"
        );
        for message in ["planted-one", "planted-two"] {
            files
                .change(CORE_FILE, |file| file.errors.push(error(message)))
                .unwrap();
            files
                .change(APP_FILE, |file| {
                    file.errors.push(error(message));
                    file.seen.insert("app".into(), 7);
                })
                .unwrap();
        }
        assert_eq!(
            files.read(CORE_FILE).unwrap().errors,
            [error("planted-one"), error("planted-two")]
        );
        assert_eq!(files.clear(), Ok(4));
        assert_eq!(files.clear(), Ok(0));
        assert_eq!(files.read(APP_FILE).unwrap().seen["app"], 7);
        for entry in fs::read_dir(&dir.0).unwrap() {
            let path = entry.unwrap().path();
            let text = fs::read_to_string(&path).unwrap();
            assert!(!text.contains("planted"), "{}: {text}", path.display());
        }
    }

    /// AC-ERR-03: a copy whose file is gone would come back with the next change, so it is cleared too; a newer
    /// build's stays.
    #[test]
    fn a_copy_without_its_file_is_cleared() {
        let dir = Dir::new("orphan");
        let files = Files::new(&dir.0);
        for _ in 0..2 {
            files.change(CORE_FILE, |file| file.errors.push(error("a"))).unwrap();
        }
        let path = dir.0.join(CORE_FILE);
        fs::remove_file(&path).unwrap();
        assert_eq!(files.clear(), Ok(1));
        assert!(!bak_path(&path).exists());
        files.change(CORE_FILE, |_| {}).unwrap();
        assert_eq!(files.read(CORE_FILE).unwrap().errors, []);

        fs::remove_file(&path).unwrap();
        let newer = r#"{"version":2,"errors":[]}"#;
        fs::write(bak_path(&path), newer).unwrap();
        assert!(files.clear().is_err());
        assert_eq!(fs::read_to_string(bak_path(&path)).unwrap(), newer);
    }

    /// AC-ERR-03: a copy that is not there is no failure, one that stays is.
    #[test]
    fn a_copy_that_stays_fails_the_clearing() {
        assert!(gone(Ok(())).is_ok());
        assert!(gone(Err(io::ErrorKind::NotFound.into())).is_ok());
        assert!(gone(Err(io::ErrorKind::PermissionDenied.into())).is_err());
    }

    /// AC-PERSIST-30: what a newer build wrote is reported and stays; a damaged file starts over.
    #[test]
    fn a_newer_file_is_left_alone() {
        let dir = Dir::new("newer");
        let files = Files::new(&dir.0);
        let path = dir.0.join(CORE_FILE);
        let newer = r#"{"version":2,"errors":[]}"#;
        fs::write(&path, newer).unwrap();
        assert!(files.read(CORE_FILE).unwrap_err().contains("newer zookeepr"));
        assert!(files.change(CORE_FILE, |_| {}).is_err() && files.clear().is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), newer);
        fs::write(&path, "{ torn").unwrap();
        assert_eq!(files.read(CORE_FILE), Ok(ErrorsFile::default()));
        files.change(CORE_FILE, |file| file.errors.push(error("a"))).unwrap();
        assert_eq!(files.read(CORE_FILE).unwrap().errors, [error("a")]);
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(files.read(CORE_FILE).unwrap_err().starts_with("cannot read "));
    }

    /// The daemon, the app and the command line change the files at the same time: no change is lost.
    #[test]
    fn changes_wait_for_each_other() {
        let dir = Dir::new("lock");
        thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..2 {
                        Files::new(&dir.0)
                            .change(CORE_FILE, |file| file.errors.push(error("a")))
                            .unwrap();
                    }
                });
            }
        });
        assert_eq!(Files::new(&dir.0).read(CORE_FILE).unwrap().errors.len(), 8);
    }

    /// The app's list replaces the one it sent before, bounded whatever it sends.
    #[test]
    fn the_apps_list_is_replaced() {
        let dir = Dir::new("app");
        let files = Files::new(&dir.0);
        let list = |n: usize| ErrorsList {
            errors: (0..n).map(|i| error(&i.to_string())).collect(),
        };
        files.keep_app(list(MAX_ERRORS + 1)).unwrap();
        assert_eq!(files.read(APP_FILE).unwrap().errors.len(), MAX_ERRORS);
        files.keep_app(list(1)).unwrap();
        assert_eq!(files.read(APP_FILE).unwrap().errors, [error("0")]);
        let long = ErrorsList {
            errors: vec![error(&"x".repeat(1_000_000))],
        };
        files.keep_app(long).unwrap();
        assert!(fs::metadata(dir.0.join(APP_FILE)).unwrap().len() < 1000);
    }
}
