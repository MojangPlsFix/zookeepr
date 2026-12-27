//! IO shell of the app's own update (D55): the `zookeepr update` calls (the release check and the download, which hold
//! the HTTP client), the release's installer, and starting the updated app. What happens when is `vm/update.rs` and
//! `ui/root/updates.rs`.
//!
//! - Linux: `install.sh --update` replaces the files under the running app, so a failure shows in the window that
//!   asked. Then the app quits and starts the new one ([`restart`]).
//! - Windows does not replace a running program: `install.ps1 -Update` checks and unpacks the release, says so (the
//!   file [`READY`]), waits until the app has quit, installs, and starts the app that is there then, the old one after
//!   a failure, whose reason it leaves in [`ERROR`].

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Mutex;

use zookeepr_proto::release::{CheckFailure, Checked, MARK, Version};

use crate::vm::update::{Installation, Unanswered, reason};

/// The download's folder in the app state dir. It exists only while an update runs, and is ours only with [`MARK`] in it:
/// the state dir may be one the user keeps other things in.
pub const DIR: &str = "update";
/// `install.ps1` writes it when only the running app keeps it from installing.
#[cfg(windows)]
const READY: &str = "ready";
/// Why `install.ps1` failed.
const ERROR: &str = "error.txt";

/// The installation this app runs from, when its installer can replace it.
pub fn installation() -> Option<Installation> {
    let exe = std::env::current_exe().ok()?;
    let found = Installation::of(&exe, cfg!(windows), Path::is_file)?;
    found.writes.iter().all(|dir| writable(dir)).then_some(found)
}

/// Whether a file can be made in `dir`: permissions, a read-only mount and ACLs at once. A name that is taken, by a link
/// too, is left alone and the next one tried.
fn writable(dir: &Path) -> bool {
    let made = (0u32..).find_map(|n| {
        let probe = dir.join(format!(".zookeepr-write-{}-{n}", std::process::id()));
        match fs::File::create_new(&probe).map(drop) {
            Ok(()) => {
                let _ = fs::remove_file(&probe);
                Some(true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
            Err(_) => Some(false),
        }
    });
    made == Some(true)
}

/// `zookeepr app-update <args>`; what it printed.
fn update(zookeepr: &Path, args: &[&std::ffi::OsStr]) -> Result<Output, String> {
    let mut cmd = Command::new(zookeepr);
    cmd.arg("app-update")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    let child = crate::win_job::spawn(&mut cmd);
    #[cfg(not(windows))]
    let child = cmd.spawn();
    child
        .and_then(std::process::Child::wait_with_output)
        .map_err(|e| format!("cannot run {}: {e}", zookeepr.display()))
}

/// The reason a `zookeepr app-update` that failed gave.
fn why(out: &Output) -> String {
    reason(&String::from_utf8_lossy(&out.stderr))
        .unwrap_or_else(|| format!("zookeepr app-update ended with {}", out.status))
}

/// The release check of an app that knows all about the release `known`.
pub fn check(zookeepr: &Path, known: Option<&Version>) -> Result<Checked, Unanswered> {
    let known = known.map(Version::to_string);
    let args: Vec<&std::ffi::OsStr> = std::iter::once("check")
        .chain(known.as_deref())
        .map(AsRef::as_ref)
        .collect();
    let local = |detail| Unanswered {
        why: CheckFailure::Local,
        detail,
    };
    let out = update(zookeepr, &args).map_err(local)?;
    if !out.status.success() {
        return Err(Unanswered {
            // One that ended before it could say so did not run.
            why: serde_json::from_slice(&out.stdout).unwrap_or(CheckFailure::Local),
            detail: why(&out),
        });
    }
    serde_json::from_slice(&out.stdout).map_err(|e| local(format!("zookeepr app-update check: {e}")))
}

/// Downloads release `version` into `dir` and checks it against its `SHA256SUMS`.
pub fn fetch(zookeepr: &Path, version: &Version, dir: &Path) -> Result<(), String> {
    clear(dir);
    // An empty one is what is left when an end came between two steps; `fetch` refuses any other.
    let _ = fs::remove_dir(dir);
    let version = version.to_string();
    let out = update(zookeepr, &["fetch".as_ref(), version.as_ref(), dir.as_ref()])?;
    if out.status.success() { Ok(()) } else { Err(why(&out)) }
}

/// Runs the release's installer from `dir`. `Ok`: the app quits now, and is started again.
#[cfg(not(windows))]
pub fn install(at: &Installation, dir: &Path) -> Result<(), String> {
    let out = Command::new("bash")
        .arg(dir.join("install.sh"))
        .arg("--update")
        .arg(dir)
        .env("XDG_DATA_HOME", &at.target)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run bash: {e}"));
    let done = out.and_then(|out| {
        let why = || reason(&String::from_utf8_lossy(&out.stderr));
        match out.status.success() {
            true => Ok(()),
            false => Err(why().unwrap_or_else(|| format!("the installer ended with {}", out.status))),
        }
    });
    clear(dir);
    done?;
    *RESTART.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(at.app.clone());
    Ok(())
}

/// Starts the release's installer from `dir` and returns once it waits for the app to quit.
#[cfg(windows)]
pub fn install(at: &Installation, dir: &Path) -> Result<(), String> {
    use crate::vm::update::ps_quote;
    use std::time::{Duration, Instant};

    let quoted = |path: &Path| ps_quote(&path.to_string_lossy());
    // As text, like the one-line install: an execution policy that forbids script files would end the app for nothing.
    let script = format!(
        "& ([scriptblock]::Create([IO.File]::ReadAllText({}))) -Update {} -InstallDir {}",
        quoted(&dir.join("install.ps1")),
        quoted(dir),
        quoted(&at.target)
    );
    let windows = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let log_file = dir.join("install.log");
    let log = fs::File::create(&log_file).map_err(|e| format!("cannot write {}: {e}", log_file.display()))?;
    let errors = log.try_clone().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(windows.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    cmd.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
    ])
    .arg(script)
    // Another PowerShell's modules would hide this one's own.
    .env_remove("PSModulePath")
    // Not in the install dir, which cannot be renamed while a process works in it.
    .current_dir(windows)
    .stdin(Stdio::null())
    .stdout(log)
    .stderr(errors);
    // Not in the bridge job: it outlives the app.
    let mut child = crate::win_job::no_window(&mut cmd)
        .spawn()
        .map_err(|e| format!("cannot run PowerShell: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(10 * 60);
    let failed = loop {
        if dir.join(READY).exists() {
            return Ok(());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let log = fs::read(&log_file).unwrap_or_default();
                break error(dir)
                    .or_else(|| reason(&String::from_utf8_lossy(&log)))
                    .unwrap_or_else(|| format!("the installer ended with {status}"));
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                break "the installer did not finish checking the release".to_owned();
            }
        }
    };
    clear(dir);
    Err(failed)
}

fn error(dir: &Path) -> Option<String> {
    reason(&fs::read_to_string(dir.join(ERROR)).ok()?)
}

/// At the app's start: what an installer that ran while no app did reported, and the end of its folder.
pub fn take_failure(dir: &Path) -> Option<String> {
    if !ours(dir) {
        return None;
    }
    let failure = error(dir);
    // On its own: the installer that started this app may still hold a file there, and a reason shows once.
    let _ = fs::remove_file(dir.join(ERROR));
    clear(dir);
    failure
}

fn ours(dir: &Path) -> bool {
    dir.join(MARK).is_file()
}

/// Removes `dir` when it is [`ours`].
fn clear(dir: &Path) {
    if ours(dir)
        && let Err(e) = remove(dir)
    {
        tracing::warn!("cannot remove {}: {e}", dir.display());
    }
}

/// The mark goes last: a folder that could not be emptied is still known the next time.
fn remove(dir: &Path) -> std::io::Result<()> {
    let mark = dir.join(MARK);
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(path)?;
        } else if path != mark {
            fs::remove_file(path)?;
        }
    }
    fs::remove_file(mark)?;
    fs::remove_dir(dir)
}

/// The app to start once this one has quit.
static RESTART: Mutex<Option<PathBuf>> = Mutex::new(None);

/// After the app has quit and let go of `app.lock`: starts the app an update installed, with `args`.
pub fn restart(args: &[&str]) {
    let Some(app) = RESTART.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() else {
        return;
    };
    let mut cmd = Command::new(&app);
    cmd.args(args);
    // Its own group: what ends this one (Ctrl+C in a terminal) does not reach it.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    if let Err(e) = cmd.spawn() {
        tracing::error!(error = %e, "the updated zookeepr-app does not start");
        crate::errors::flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The state dir may be a folder of the user's with an `update` of their own: neither the app's start nor an update
    /// changes it. The updater's own is read and goes.
    #[test]
    fn only_the_updaters_folder_is_read_and_removed() {
        let state = std::env::temp_dir().join(format!("zk-update-dir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        let dir = state.join(DIR);
        fs::create_dir_all(dir.join("photos")).unwrap();
        fs::write(dir.join(ERROR), "mine").unwrap();
        assert_eq!(take_failure(&dir), None);
        let version = Version::parse("9.9.9").unwrap();
        assert!(fetch(Path::new("no-such-zookeepr"), &version, &dir).is_err());
        assert_eq!(fs::read_to_string(dir.join(ERROR)).unwrap(), "mine");
        assert!(dir.join("photos").is_dir());

        fs::write(dir.join(MARK), "").unwrap();
        assert_eq!(take_failure(&dir).as_deref(), Some("mine"));
        assert!(!dir.exists());
        assert_eq!(take_failure(&dir), None);
        fs::remove_dir_all(&state).unwrap();
    }

    /// The probe of the app's start leaves a file and a link's target of its own name as they are.
    #[test]
    fn the_write_probe_changes_no_file_it_finds() {
        let dir = std::env::temp_dir().join(format!("zk-write-probe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let taken = |n: u32| dir.join(format!(".zookeepr-write-{}-{n}", std::process::id()));
        fs::write(taken(0), "kept").unwrap();
        let target = dir.join("target");
        fs::write(&target, "kept").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, taken(1)).unwrap();
        let names = || {
            let mut names: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
            names.sort();
            names
        };
        let before = names();
        assert!(writable(&dir));
        assert_eq!(names(), before);
        for file in [taken(0), target] {
            assert_eq!(fs::read_to_string(file).unwrap(), "kept");
        }
        assert!(!writable(&dir.join("missing")));
        fs::remove_dir_all(&dir).unwrap();
    }
}
