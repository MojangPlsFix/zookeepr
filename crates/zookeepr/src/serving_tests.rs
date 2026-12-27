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

    /// What the terminals' executable hands `args` over to; `Err` is the refusal.
    fn handed(&self, args: &[&str]) -> Result<Option<(PathBuf, Vec<OsString>)>, String> {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let mut seen = None;
        let code = forward(&exe(&self.root), &args, |cmd| {
            seen = Some((
                PathBuf::from(cmd.get_program()),
                cmd.get_args().map(OsString::from).collect(),
            ));
            Ok(7)
        })
        .transpose()?;
        assert_eq!(code, seen.as_ref().map(|_| 7), "the exit code of the build handed to");
        Ok(seen)
    }

    fn names(&self, dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// The files a published `terminal-bin` holds.
fn published() -> Vec<String> {
    let mut names = vec!["ghostty-vt.dll".to_owned(), copy::exe_name(), "serving".to_owned()];
    names.sort();
    names
}

#[test]
fn the_copy_is_published_once_and_hands_over_to_the_serving_build() {
    let rig = Rig::new();
    // An install's own `bin` beside it is never touched.
    rig.write("bin/mine", "keep");
    install(&rig.root, &rig.build("old")).unwrap();
    let bin = dir(&rig.root);
    assert_eq!(bin, rig.root.join("terminal-bin"));
    assert_eq!(fs::read_to_string(exe(&rig.root)).unwrap(), "old");
    assert_eq!(fs::read_to_string(bin.join("ghostty-vt.dll")).unwrap(), "dll");
    assert_eq!(
        rig.handed(&["status"]),
        Ok(Some((rig.build("old"), vec!["status".into()])))
    );

    install(&rig.root, &rig.build("new")).unwrap();
    // The running exe is never touched; what it runs is the new build.
    assert_eq!(fs::read_to_string(exe(&rig.root)).unwrap(), "old");
    assert_eq!(
        rig.handed(&["core", "restart"]),
        Ok(Some((rig.build("new"), vec!["core".into(), "restart".into()])))
    );
    assert_eq!(rig.names(&bin), published());
    assert_eq!(rig.names(&rig.root), ["bin", "core", "terminal-bin"]);
    assert_eq!(fs::read_to_string(rig.root.join("bin/mine")).unwrap(), "keep");
}

#[test]
fn a_directory_that_is_not_zookeeprs_is_refused_and_kept() {
    let rig = Rig::new();
    let exe_name = copy::exe_name();
    // A dir with other content, with or without a `zookeepr` in it.
    for name in ["notes.txt", exe_name.as_str()] {
        rig.write(&format!("terminal-bin/{name}"), "keep");
        let err = install(&rig.root, &rig.build("old")).unwrap_err().to_string();
        assert!(err.contains(&*dir(&rig.root).to_string_lossy()), "{err}");
        assert_eq!(rig.names(&dir(&rig.root)), [name]);
        assert_eq!(fs::read_to_string(dir(&rig.root).join(name)).unwrap(), "keep");
        fs::remove_dir_all(dir(&rig.root)).unwrap();
    }
    // A file in the way.
    rig.write("terminal-bin", "keep");
    assert!(install(&rig.root, &rig.build("old")).is_err());
    assert_eq!(fs::read_to_string(dir(&rig.root)).unwrap(), "keep");
    fs::remove_file(dir(&rig.root)).unwrap();
    // A link to a dir, even to one of zookeepr's.
    #[cfg(unix)]
    {
        rig.write("theirs/serving", "keep");
        std::os::unix::fs::symlink(rig.root.join("theirs"), dir(&rig.root)).unwrap();
        assert!(install(&rig.root, &rig.build("old")).is_err());
        assert_eq!(rig.names(&rig.root.join("theirs")), ["serving"]);
        fs::remove_file(dir(&rig.root)).unwrap();
    }
    // What cannot be looked at is not taken for absent.
    #[cfg(unix)]
    {
        rig.write("a-file", "keep");
        assert!(found(&rig.root.join("a-file").join("terminal-bin")).is_err());
        fs::remove_file(rig.root.join("a-file")).unwrap();
    }
    // An empty one is adopted.
    fs::create_dir(dir(&rig.root)).unwrap();
    install(&rig.root, &rig.build("old")).unwrap();
    assert_eq!(rig.names(&dir(&rig.root)), published());
}

#[test]
fn a_crash_in_the_middle_of_a_swap_leaves_a_working_zookeepr() {
    let rig = Rig::new();
    let exe_name = copy::exe_name();
    // Killed while a copy was being made: no `terminal-bin` yet, a partial staging dir beside it.
    rig.write(&format!("terminal-bin.new-1-2-3/{exe_name}"), "ha");
    rig.write("terminal-bin.new-1-2-3/serving.tmp", "/half");
    rig.write("terminal-bin.new-1-2-3/conpty/x", "ha");
    fs::create_dir(rig.root.join("terminal-bin.new-4-5-6")).unwrap();
    // Not staging dirs of a publish, by name or by content.
    let kept = [
        "terminal-bin.new-1-2",
        "terminal-bin.new-1--3",
        "terminal-bin.new-1-2-x",
        "terminal-bin.new-7-8-9",
    ];
    for name in &kept[..3] {
        rig.write(&format!("{name}/serving"), "keep");
    }
    rig.write("terminal-bin.new-7-8-9/notes.txt", "keep");
    rig.write("terminal-bin.new-7-7-7", "a file");
    install(&rig.root, &rig.build("old")).unwrap();
    let mut want = vec!["core", "terminal-bin", "terminal-bin.new-7-7-7"];
    want.extend(kept);
    want.sort_unstable();
    assert_eq!(rig.names(&rig.root), want);
    assert_eq!(fs::read_to_string(exe(&rig.root)).unwrap(), "old");
    // Killed while the pointer was being written: it still names the build before.
    fs::write(dir(&rig.root).join("serving.tmp"), "/half").unwrap();
    assert_eq!(rig.handed(&[]), Ok(Some((rig.build("old"), vec![]))));
    install(&rig.root, &rig.build("new")).unwrap();
    assert_eq!(rig.handed(&[]), Ok(Some((rig.build("new"), vec![]))));
    // A copy that lost its executable is made again.
    fs::remove_file(exe(&rig.root)).unwrap();
    install(&rig.root, &rig.build("new")).unwrap();
    assert_eq!(fs::read_to_string(exe(&rig.root)).unwrap(), "new");
}

#[test]
fn only_the_terminals_copy_reads_a_pointer() {
    let rig = Rig::new();
    install(&rig.root, &rig.build("old")).unwrap();
    // Installed or unpacked beside a `serving` file of anyone's.
    rig.write("core/old/serving", &rig.build("new").to_string_lossy());
    assert_eq!(forward(&rig.build("old"), &[], |_| panic!("handed over")), None);
    // A copy without one, or a core that ran from the copy itself and names it: it serves.
    install(&rig.root, &exe(&rig.root)).unwrap();
    assert_eq!(rig.handed(&[]), Ok(None));
    fs::remove_file(dir(&rig.root).join("serving")).unwrap();
    assert_eq!(rig.handed(&[]), Ok(None));
}

#[test]
fn a_copy_that_cannot_run_the_named_build_refuses_the_call() {
    let rig = Rig::new();
    install(&rig.root, &rig.build("old")).unwrap();
    // The named build is gone.
    fs::remove_file(rig.build("old")).unwrap();
    let err = rig.handed(&["core", "restart"]).unwrap_err();
    assert!(err.contains(&*rig.build("old").to_string_lossy()), "{err}");
    // Not an absolute path, even one that resolves from here.
    let pointer = dir(&rig.root).join("serving");
    fs::write(&pointer, "Cargo.toml").unwrap();
    assert!(rig.handed(&[]).unwrap_err().contains("Cargo.toml"));
    // It does not run.
    install(&rig.root, &rig.build("new")).unwrap();
    let failed = |_: &mut Command| Err(io::Error::from(io::ErrorKind::PermissionDenied));
    let err = forward(&exe(&rig.root), &[], failed).unwrap().unwrap_err();
    assert!(err.contains(&*rig.build("new").to_string_lossy()), "{err}");
    // Another terminals' copy would hand over again.
    let other = rig.root.join("other");
    fs::create_dir(&other).unwrap();
    install(&other, &rig.build("new")).unwrap();
    fs::write(&pointer, exe(&other).to_str().unwrap()).unwrap();
    assert!(rig.handed(&[]).is_err());
    // The pointer cannot be read.
    fs::remove_file(&pointer).unwrap();
    fs::create_dir(&pointer).unwrap();
    assert!(rig.handed(&[]).unwrap_err().contains(&*pointer.to_string_lossy()));
}

#[cfg(unix)]
#[test]
fn the_dir_is_private_and_a_shared_one_is_not_trusted() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new();
    install(&rig.root, &rig.build("old")).unwrap();
    let mode = fs::metadata(dir(&rig.root)).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    fs::set_permissions(dir(&rig.root), fs::Permissions::from_mode(0o770)).unwrap();
    let err = rig.handed(&[]).unwrap_err();
    assert!(err.contains(&*dir(&rig.root).to_string_lossy()), "{err}");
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

#[test]
fn a_publish_that_fails_leaves_nothing_behind() {
    let rig = Rig::new();
    let before = fs::read_dir(&rig.root).unwrap().count();
    install(&rig.root, &rig.root.join("no-such-build")).unwrap_err();
    assert_eq!(fs::read_dir(&rig.root).unwrap().count(), before);
}

/// A file system without permissions takes the change and ignores it; a link does the same for its own mode.
#[cfg(unix)]
#[test]
fn a_dir_that_does_not_become_private_is_an_error() {
    let rig = Rig::new();
    let (dir, link) = (rig.root.join("d"), rig.root.join("l"));
    fs::create_dir(&dir).unwrap();
    make_private(&dir).unwrap();
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    let err = make_private(&link).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert!(err.to_string().contains(rig.root.to_str().unwrap()), "{err}");
}

#[test]
fn a_process_the_os_does_not_name_goes_by_how_it_was_started() {
    let unknown = || Err(io::Error::from(io::ErrorKind::NotFound));
    let abs = |name: &str| std::env::temp_dir().join(name);
    let named = abs("serving").join("zookeepr");
    let argv0 = named.clone().into_os_string();
    let bin = Some(abs("terminal-bin").into_os_string());
    let bare = OsString::from("zookeepr");
    assert_eq!(own_exe(Ok(abs("real")), Some(&argv0), bin.clone()), Some(abs("real")));
    // The serving build is started by its full path, so it never hands over again.
    assert_eq!(own_exe(unknown(), Some(&argv0), bin.clone()), Some(named));
    let copy = Some(abs("terminal-bin").join(copy::exe_name()));
    assert_eq!(own_exe(unknown(), Some(&bare), bin.clone()), copy);
    assert_eq!(own_exe(unknown(), None, bin), copy);
    assert_eq!(own_exe(unknown(), Some(&bare), None), None);
}

/// AC-SSH-80: the terminals' executable takes no room of its own beside the build it is, and outlives it. One that a build
/// may write again is copied.
#[cfg(unix)]
#[test]
fn the_copy_shares_the_file_of_a_versioned_build() {
    use std::os::unix::fs::MetadataExt as _;

    let file = |path: &Path| fs::metadata(path).unwrap().ino();
    let rig = Rig::new();
    let versioned = rig.root.join("core").join("0.1.0-0123abcd");
    fs::rename(rig.root.join("core/new"), &versioned).unwrap();
    let source = versioned.join(copy::exe_name());
    install(&rig.root, &source).unwrap();
    assert_eq!(file(&exe(&rig.root)), file(&source));
    fs::remove_dir_all(&versioned).unwrap();
    assert_eq!(fs::read(exe(&rig.root)).unwrap(), b"new");

    let rig = Rig::new();
    install(&rig.root, &rig.build("old")).unwrap();
    assert_ne!(file(&exe(&rig.root)), file(&rig.build("old")));
}
