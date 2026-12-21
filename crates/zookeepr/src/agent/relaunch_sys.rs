//! IO of the resume launch ([`super::relaunch`]): the private launch files under `<state>/resume/` (written by the
//! daemon, swept at its start) and the `zookeepr __resume` helper, which claims its file once (a rename to
//! `.claim`), checks that it is a private regular file of this user, deletes it, changes to its cwd and hands the
//! process over to the agent. A failure prints one line and returns 1, so the shell carries on.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::relaunch::{ENV, LaunchFile};
use crate::ipc::platform;
use crate::term::spawn::{self, Os};

/// Where the launch files of the instance whose state dir is `state` live.
pub fn dir(state: &Path) -> PathBuf {
    state.join("resume")
}

/// The largest launch file the helper reads.
const MAX_FILE: u64 = 64 * 1024;

/// A fresh name for terminal `terminal`'s launch file.
fn name(terminal: &str) -> io::Result<String> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(|err| io::Error::other(err.to_string()))?;
    let nonce: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{terminal}-{nonce}.json"))
}

/// Writes terminal `terminal`'s launch file `file` into `dir` (made private) and returns its path.
pub fn write(dir: &Path, terminal: &str, file: &LaunchFile) -> io::Result<PathBuf> {
    platform::sys_private_dir(dir)?;
    let path = dir.join(name(terminal)?);
    let text = serde_json::to_vec(file).map_err(io::Error::other)?;
    let mut out = platform::sys_create_private(&path)?;
    if let Err(err) = out.write_all(&text).and_then(|()| out.sync_all()) {
        let _ = fs::remove_file(&path);
        return Err(err);
    }
    Ok(path)
}

/// Removes the launch files a previous daemon left (shells that never claimed theirs), except those of the terminals
/// `keep` names (by terminal id): a shell a PTY holder kept running may still claim its own. Run at the start, once
/// the held terminals were adopted, before anything resumes.
pub fn sweep(dir: &Path, keep: &dyn Fn(&str) -> bool) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.extension().is_some_and(|ext| ext == "json" || ext == "claim") {
            continue;
        }
        let name = entry.file_name();
        let terminal = name
            .to_str()
            .and_then(|name| name.split_once('-'))
            .map(|(terminal, _)| terminal);
        if !terminal.is_some_and(keep) {
            let _ = fs::remove_file(&path);
        }
    }
}

/// `path` opened when it is private: this user's alone, not a link, one name for a file
/// ([`platform::sys_owner_only`], checked on the handle that is read).
fn open_private(path: &Path) -> Option<fs::File> {
    let file = platform::sys_open_nofollow(path).ok()?;
    platform::sys_owner_only(&file).ok()?.then_some(file)
}

/// Claims, reads and deletes the launch file at `path`: `None` when it is not there (claimed already), not in a
/// private dir, not a private regular file or not a runnable launch file. Every check is on the opened handle.
fn claim(path: &Path) -> Option<LaunchFile> {
    open_private(path.parent()?)?
        .metadata()
        .ok()
        .filter(fs::Metadata::is_dir)?;
    let mut claimed = path.as_os_str().to_owned();
    claimed.push(".claim");
    let claimed = PathBuf::from(claimed);
    fs::rename(path, &claimed).ok()?;
    let read = || -> Option<LaunchFile> {
        let file = open_private(&claimed)?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() > MAX_FILE {
            return None;
        }
        let mut text = Vec::new();
        file.take(MAX_FILE).read_to_end(&mut text).ok()?;
        serde_json::from_slice::<LaunchFile>(&text)
            .ok()
            .filter(LaunchFile::runnable)
    };
    let file = read();
    let _ = fs::remove_file(&claimed);
    file
}

/// What the launch file's program `name` runs from: on Windows a bare name is looked up on the shell's `PATH`
/// (`env()`) with its `PATHEXT` ([`spawn::resolve`]: npm installs `pi` as `pi.cmd`, and `Command` alone tries `.exe`
/// only), else as given; Unix's `exec` searches `PATH` itself.
fn program(
    os: Os,
    name: &str,
    env: impl FnOnce() -> Vec<(OsString, OsString)>,
    executable: &dyn Fn(&Path) -> bool,
) -> PathBuf {
    match os {
        Os::Windows => spawn::resolve(os, OsStr::new(name), &env(), executable).unwrap_or_else(|| PathBuf::from(name)),
        Os::Unix => PathBuf::from(name),
    }
}

/// One line on stderr.
fn say(line: &str) {
    let _ = writeln!(io::stderr(), "zookeepr: {line}");
}

/// `zookeepr __resume`: runs the launch file `$ZOOKEEPR_RESUME` names. Returns only when it could not (1), or on
/// Windows with the agent's exit code.
pub fn run() -> i32 {
    let Some(path) = std::env::var_os(ENV).filter(|p| !p.is_empty()) else {
        say("nothing to resume");
        return 1;
    };
    let Some(file) = claim(Path::new(&path)) else {
        say("nothing to resume (the launch file is gone or not private)");
        return 1;
    };
    let name = &file.argv[0];
    if let Err(err) = std::env::set_current_dir(&file.cwd) {
        say(&format!("could not resume {name}: {}: {err}", file.cwd));
        return 1;
    }
    let found = program(
        Os::HOST,
        name,
        || std::env::vars_os().collect(),
        &crate::pty::executable,
    );
    let mut cmd = Command::new(found);
    cmd.args(&file.argv[1..]).env("PWD", &file.cwd).env_remove(ENV);
    match platform::sys_hand_over(&mut cmd) {
        Ok(code) => code,
        Err(err) => {
            say(&format!("could not resume {name}: {err}"));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch() -> LaunchFile {
        LaunchFile {
            argv: vec!["claude".to_owned(), "--resume".to_owned(), "u".to_owned()],
            cwd: "/w".to_owned(),
        }
    }

    #[test]
    fn a_launch_file_is_claimed_once_and_gone() {
        let tmp = super::super::scratch::Scratch::new("relaunch-claim-once");
        let dir = dir(tmp.path());
        let path = write(&dir, "t00000001", &launch()).unwrap();
        assert!(path.file_name().unwrap().to_string_lossy().starts_with("t00000001-"));
        assert_eq!(claim(&path), Some(launch()));
        assert_eq!(claim(&path), None, "claimed once");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "nothing left behind");
    }

    #[test]
    fn two_launch_files_of_one_terminal_never_collide() {
        let tmp = super::super::scratch::Scratch::new("relaunch-collide");
        let a = write(tmp.path(), "t1", &launch()).unwrap();
        let b = write(tmp.path(), "t1", &launch()).unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn an_unrunnable_file_is_dropped() {
        let tmp = super::super::scratch::Scratch::new("relaunch-unrunnable");
        let empty = LaunchFile {
            argv: Vec::new(),
            cwd: "/w".to_owned(),
        };
        let path = write(tmp.path(), "t1", &empty).unwrap();
        assert_eq!(claim(&path), None);
        assert!(!path.exists());
        let garbage = tmp.path().join("g.json");
        fs::write(&garbage, "{").unwrap();
        assert_eq!(claim(&garbage), None);
        assert!(!garbage.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_launch_file_outside_a_private_dir_or_a_fifo_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = super::super::scratch::Scratch::new("relaunch-dir");
        let dir = dir(tmp.path());
        let path = write(&dir, "t1", &launch()).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(claim(&path), None, "a dir others can enter");
        assert!(path.exists(), "left unclaimed");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let fifo = dir.join("t2-fifo.json");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &fifo,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            0,
        )
        .unwrap();
        assert_eq!(claim(&fifo), None, "a FIFO neither blocks nor counts");
        assert_eq!(claim(&path), Some(launch()));
    }

    #[cfg(windows)]
    #[test]
    fn a_launch_file_others_may_read_is_refused() {
        let tmp = super::super::scratch::Scratch::new("relaunch-acl");
        let dir = dir(tmp.path());
        let path = write(&dir, "t1", &launch()).unwrap();
        let shared = |path: &Path| {
            let status = Command::new("icacls")
                .arg(path)
                .args(["/grant", "*S-1-1-0:(R)"])
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
        };
        shared(&path);
        assert_eq!(claim(&path), None, "Everyone may read it");
        let path = write(&dir, "t2", &launch()).unwrap();
        shared(&dir);
        assert_eq!(claim(&path), None, "Everyone may read the dir");
        assert!(path.exists(), "left unclaimed");
    }

    #[cfg(unix)]
    #[test]
    fn a_file_others_can_read_or_a_link_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = super::super::scratch::Scratch::new("relaunch-private");
        let path = write(tmp.path(), "t1", &launch()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(claim(&path), None);
        let target = write(tmp.path(), "t2", &launch()).unwrap();
        let link = tmp.path().join("link.json");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(claim(&link), None, "a symlink is not a private regular file");
        let hard = write(tmp.path(), "t3", &launch()).unwrap();
        fs::hard_link(&hard, tmp.path().join("second")).unwrap();
        assert_eq!(claim(&hard), None, "a second link");
        let made = dir(tmp.path());
        write(&made, "t4", &launch()).unwrap();
        assert_eq!(fs::metadata(&made).unwrap().permissions().mode() & 0o777, 0o700);
    }

    /// A bare name runs from the shell's `PATH` with its `PATHEXT` on Windows (npm's `pi.cmd`); a name not found
    /// there, or any name on Unix, runs as given.
    #[test]
    fn a_bare_name_takes_the_shells_pathext_on_windows() {
        let env = || {
            vec![
                (OsString::from("Path"), OsString::from(r"C:\bin;C:\npm")),
                (OsString::from("PATHEXT"), OsString::from(".EXE;.CMD")),
            ]
        };
        let on_disk = |path: &Path| path.as_os_str() == r"C:\npm\pi.CMD";
        assert_eq!(
            program(Os::Windows, "pi", env, &on_disk),
            PathBuf::from(r"C:\npm\pi.CMD")
        );
        assert_eq!(program(Os::Windows, "omp", env, &on_disk), PathBuf::from("omp"));
        let untouched = || -> Vec<(OsString, OsString)> { panic!("Unix reads no environment") };
        assert_eq!(program(Os::Unix, "pi", untouched, &|_| true), PathBuf::from("pi"));
    }

    /// On Windows a `.cmd` shim found by its bare name runs; `Command` alone would not find it.
    #[cfg(windows)]
    #[test]
    fn a_cmd_shim_runs_from_its_bare_name() {
        let tmp = super::super::scratch::Scratch::new("relaunch-pathext");
        fs::write(tmp.path().join("pi.cmd"), "@exit /b 7\r\n").unwrap();
        let env = || {
            vec![
                (OsString::from("PATH"), tmp.path().as_os_str().to_owned()),
                (OsString::from("PATHEXT"), OsString::from(".com;.exe;.bat;.cmd")),
            ]
        };
        assert!(Command::new("pi").env("PATH", tmp.path()).status().is_err());
        let found = program(Os::Windows, "pi", env, &crate::pty::executable);
        assert_eq!(found, tmp.path().join("pi.cmd"));
        assert_eq!(Command::new(found).status().unwrap().code(), Some(7));
    }

    #[test]
    fn the_sweep_removes_launch_files_only() {
        let tmp = super::super::scratch::Scratch::new("relaunch-sweep");
        write(tmp.path(), "t1", &launch()).unwrap();
        fs::write(tmp.path().join("x.json.claim"), "").unwrap();
        fs::write(tmp.path().join("keep.txt"), "").unwrap();
        sweep(tmp.path(), &|_| false);
        let left: Vec<_> = fs::read_dir(tmp.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["keep.txt"]);
        sweep(&tmp.path().join("missing"), &|_| false);
    }

    #[test]
    fn the_sweep_keeps_the_launch_files_of_live_terminals() {
        let tmp = super::super::scratch::Scratch::new("relaunch-sweep-live");
        let held = write(tmp.path(), "t_held", &launch()).unwrap();
        let gone = write(tmp.path(), "t_gone", &launch()).unwrap();
        fs::write(tmp.path().join("t_held-00.json.claim"), "").unwrap();
        fs::write(tmp.path().join("t_gone-00.json.claim"), "").unwrap();
        sweep(tmp.path(), &|terminal| terminal == "t_held");
        let mut left: Vec<_> = fs::read_dir(tmp.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        let held_name = held.file_name().unwrap().to_str().unwrap().to_owned();
        assert_eq!(left, ["t_held-00.json.claim".to_owned(), held_name]);
        assert!(!gone.exists());
    }
}
