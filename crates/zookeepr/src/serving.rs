//! The `zookeepr` that terminals run (Agent decisions 2026-12-21, terminals run the serving core's build):
//! `<state>/bin` is their `ZOOKEEPR_BIN_DIR` and first on their `PATH`. A terminal outlives upgrades (the PTY
//! holder), so it never names a versioned core dir.
//!
//! `bin/zookeepr`, with the files it needs to start, is published once, by renaming a complete dir into place, and
//! never replaced: Windows cannot overwrite a running exe, and renaming it aside would leave a moment with none.
//! `bin/serving` holds the path of the serving core's executable, replaced atomically by every core before it serves;
//! started beside it, `zookeepr` hands over to that executable ([`forward`]). The copy in `bin` stays the build that
//! first made it, so what it reads is frozen: `serving` is one absolute UTF-8 path and nothing else.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::ipc::launch::copy;
use crate::ipc::platform;
use crate::store::rename_over;

/// The file beside the `bin` executable that names the serving one.
const POINTER: &str = "serving";

/// `<state>/bin`, private to the user.
pub fn dir(state: &Path) -> PathBuf {
    state.join("bin")
}

/// The `zookeepr` of [`dir`].
pub fn exe(state: &Path) -> PathBuf {
    dir(state).join(copy::exe_name())
}

/// Makes [`exe`] run `serving`, the executable of the core about to serve; a crash on the way leaves what was there
/// working. Only the holder of `core.lock` calls this.
pub fn install(state: &Path, serving: &Path) -> io::Result<()> {
    let target = serving.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not UTF-8", serving.display()),
        )
    })?;
    let bin = dir(state);
    if !exe(state).is_file() {
        let tmp = state.join("bin.tmp");
        remove(&tmp)?;
        copy::fill(&tmp, serving)?;
        // A `bin` that lost its executable is in the way of the rename.
        remove(&bin)?;
        rename_over(&tmp, &bin)?;
    }
    platform::sys_private_dir(&bin)?;
    let tmp = bin.join("serving.tmp");
    let mut file = File::create(&tmp)?;
    file.write_all(target.as_bytes())?;
    file.sync_all()?;
    drop(file);
    rename_over(&tmp, &bin.join(POINTER))
}

fn remove(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// The executable `bin/serving` names.
fn pointed(bin: &Path) -> Option<PathBuf> {
    fs::read_to_string(bin.join(POINTER)).ok().map(PathBuf::from)
}

/// Started as `exe` with `args` (without the program name): when a `serving` file beside `exe` names another build,
/// runs that one through `hand_over` and returns its exit code (Unix `exec`s and never returns). `None`: this
/// process serves the call itself, also when the named executable is gone.
pub fn forward(exe: &Path, args: &[OsString], hand_over: impl FnOnce(&mut Command) -> io::Result<i32>) -> Option<i32> {
    let target = pointed(exe.parent()?)?;
    // A target with a pointer beside it is a `bin` copy again: handing over to it would never end.
    if !target.is_file() || target.with_file_name(POINTER).exists() {
        return None;
    }
    hand_over(Command::new(&target).args(args)).ok()
}

/// The name of the version dir under `core` that `<state>/bin/serving` points into. The collector keeps it, so a
/// `core restart` typed in a terminal can still start that build once newer copies exist.
pub fn version_dir(state: &Path, core: &Path) -> Option<String> {
    let target = fs::canonicalize(pointed(&dir(state))?).ok()?;
    let core = fs::canonicalize(core).ok()?;
    let first = target.strip_prefix(core).ok()?.components().next()?;
    Some(first.as_os_str().to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// A fresh `<state>` holding two builds, `core/<name>/zookeepr` with its DLL sidecar.
    struct Rig {
        root: PathBuf,
    }

    impl Rig {
        fn new() -> Rig {
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!("zk-serving-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            for name in ["old", "new"] {
                let dir = root.join("core").join(name);
                fs::create_dir_all(&dir).unwrap();
                fs::write(dir.join(copy::exe_name()), name).unwrap();
                fs::write(dir.join("ghostty-vt.dll"), "dll").unwrap();
            }
            Rig { root }
        }

        fn build(&self, name: &str) -> PathBuf {
            self.root.join("core").join(name).join(copy::exe_name())
        }

        /// What the `bin` executable hands `args` over to.
        fn handed(&self, args: &[&str]) -> Option<(PathBuf, Vec<OsString>)> {
            let args: Vec<OsString> = args.iter().map(OsString::from).collect();
            let mut seen = None;
            let code = forward(&exe(&self.root), &args, |cmd| {
                seen = Some((
                    PathBuf::from(cmd.get_program()),
                    cmd.get_args().map(OsString::from).collect(),
                ));
                Ok(7)
            });
            assert_eq!(code, seen.as_ref().map(|_| 7), "the exit code of the build handed to");
            seen
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn the_bin_copy_is_published_once_and_hands_over_to_the_serving_build() {
        let rig = Rig::new();
        install(&rig.root, &rig.build("old")).unwrap();
        let bin = dir(&rig.root);
        assert_eq!(fs::read_to_string(exe(&rig.root)).unwrap(), "old");
        assert_eq!(fs::read_to_string(bin.join("ghostty-vt.dll")).unwrap(), "dll");
        assert_eq!(rig.handed(&["status"]), Some((rig.build("old"), vec!["status".into()])));

        install(&rig.root, &rig.build("new")).unwrap();
        // The running exe is never touched; what it runs is the new build.
        assert_eq!(fs::read_to_string(exe(&rig.root)).unwrap(), "old");
        assert_eq!(
            rig.handed(&["core", "restart"]),
            Some((rig.build("new"), vec!["core".into(), "restart".into()]))
        );
        let mut names: Vec<String> = fs::read_dir(&bin)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        let mut want = vec!["ghostty-vt.dll".to_owned(), copy::exe_name(), "serving".to_owned()];
        want.sort();
        assert_eq!(names, want);
        assert!(!rig.root.join("bin.tmp").exists());
    }

    #[test]
    fn a_crash_in_the_middle_of_a_swap_leaves_a_working_zookeepr() {
        let rig = Rig::new();
        // Killed while the first copy was being made: no `bin` yet, a partial dir beside it.
        fs::create_dir_all(rig.root.join("bin.tmp")).unwrap();
        fs::write(rig.root.join("bin.tmp").join(copy::exe_name()), "ha").unwrap();
        install(&rig.root, &rig.build("old")).unwrap();
        assert_eq!(fs::read_to_string(exe(&rig.root)).unwrap(), "old");
        // Killed while the pointer was being written: it still names the build before.
        fs::write(dir(&rig.root).join("serving.tmp"), "/half").unwrap();
        assert_eq!(rig.handed(&[]), Some((rig.build("old"), vec![])));
        install(&rig.root, &rig.build("new")).unwrap();
        assert_eq!(rig.handed(&[]), Some((rig.build("new"), vec![])));
        // A `bin` that lost its executable is made again.
        fs::remove_file(exe(&rig.root)).unwrap();
        install(&rig.root, &rig.build("new")).unwrap();
        assert_eq!(fs::read_to_string(exe(&rig.root)).unwrap(), "new");
    }

    #[test]
    fn a_copy_without_a_usable_pointer_serves_the_call_itself() {
        let rig = Rig::new();
        // A versioned dir has no pointer: the daemon's own executable is never handed over.
        assert_eq!(forward(&rig.build("old"), &[], |_| panic!("handed over")), None);
        install(&rig.root, &rig.build("old")).unwrap();
        // The named build is gone.
        fs::remove_file(rig.build("old")).unwrap();
        assert_eq!(rig.handed(&[]), None);
        // A core that ran from `bin` itself names it: no loop.
        install(&rig.root, &exe(&rig.root)).unwrap();
        assert_eq!(rig.handed(&[]), None);
        // The hand-over failed (the named file does not run).
        install(&rig.root, &rig.build("new")).unwrap();
        let failed = |_: &mut Command| Err(io::Error::from(io::ErrorKind::PermissionDenied));
        assert_eq!(forward(&exe(&rig.root), &[], failed), None);
    }

    #[test]
    fn the_collector_is_told_the_version_dir_the_pointer_names() {
        let rig = Rig::new();
        let core = rig.root.join("core");
        assert_eq!(version_dir(&rig.root, &core), None);
        install(&rig.root, &rig.build("old")).unwrap();
        assert_eq!(version_dir(&rig.root, &core).as_deref(), Some("old"));
        // A build outside the core dir is none of its business.
        let outside = rig.root.join("elsewhere");
        fs::write(&outside, "x").unwrap();
        install(&rig.root, &outside).unwrap();
        assert_eq!(version_dir(&rig.root, &core), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_bin_dir_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let rig = Rig::new();
        install(&rig.root, &rig.build("old")).unwrap();
        let mode = fs::metadata(dir(&rig.root)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}
