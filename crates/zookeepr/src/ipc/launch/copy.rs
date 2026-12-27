//! The filesystem side of the versioned copies (D11, PLAN §Upgrades): build `<core>/<ver>-<hash8>/` in a
//! `.tmp-` directory and rename it into place, so the directory either exists complete or not at all; then
//! collect old copies per `versions::gc_victims`, renaming each out of place before deleting it.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use zookeepr_proto::layout::Layout;

use super::versions::{self, Entry, Fnv32, GC_PREFIX, TMP_PREFIX};
use crate::ipc::platform;

/// Files and directories next to the executable that the daemon needs from its own directory (Windows:
/// `ghostty-vt.dll` in DLL mode and the bundled `conpty\`). Copied when present.
pub const SIDECARS: [&str; 2] = ["ghostty-vt.dll", "conpty"];

/// The executable's file name inside a version directory.
pub fn exe_name() -> String {
    format!("zookeepr{}", std::env::consts::EXE_SUFFIX)
}

/// A ready versioned copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedCopy {
    /// `<ver>+<hash8>`, the build string of unit names.
    pub key: String,
    pub dir: PathBuf,
    pub bin: PathBuf,
    /// Whether this call copied it (false: it already existed).
    pub copied: bool,
}

/// FNV-1a 32 of a file's bytes.
fn hash_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hash = Fnv32::default();
    let mut buf = vec![0u8; 256 << 10];
    loop {
        match file.read(&mut buf)? {
            0 => return Ok(hash.hash8()),
            n => hash.update(&buf[..n]),
        }
    }
}

/// The build of the executable at `exe` for product version `version`: `<ver>+<hash8>`, the key of its versioned
/// copy, so two binaries of one version are two builds (D11). Taken from the name of the versioned dir it runs
/// from (every launcher-started daemon), else hashed.
pub fn exe_build(exe: &Path, version: &str) -> io::Result<String> {
    let dir = exe.parent().and_then(Path::file_name).and_then(|name| name.to_str());
    match dir.and_then(|name| versions::dir_build(name, version)) {
        Some(build) => Ok(build),
        None => Ok(versions::version_key(version, &hash_file(exe)?)),
    }
}

/// The copy is complete: its executable has the source's length.
fn complete(bin: &Path, len: u64) -> bool {
    fs::metadata(bin).is_ok_and(|md| md.is_file() && md.len() == len)
}

/// `<pid>-<nanos>-<n>`: a name suffix no other launcher or core picks.
pub(crate) fn unique_suffix() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    format!("{}-{nanos}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    if fs::metadata(from)?.is_dir() {
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(from, to)?;
        // Write access: Windows `FlushFileBuffers` refuses a read-only handle (ERROR_ACCESS_DENIED).
        OpenOptions::new().write(true).open(to)?.sync_all()
    }
}

/// Whether a second name for the executable `source` is as good as a copy of it. It is for one in a versioned dir, which
/// is written once and only ever renamed or removed, so its bytes stay. Not on Windows, which removes no name of an
/// executable while it runs: the old build would stay as long as a terminal's copy does.
fn linkable(source: &Path) -> bool {
    let dir = source.parent().and_then(Path::file_name).and_then(|name| name.to_str());
    cfg!(unix) && dir.is_some_and(versions::is_version_dir)
}

/// Fills `tmp`, which it creates, with the executable (and the sidecars next to it); the executable takes no room of its
/// own where it can be the same file.
pub(crate) fn fill(tmp: &Path, source: &Path) -> io::Result<()> {
    fs::create_dir(tmp)?;
    let exe = tmp.join(exe_name());
    // Another file system, or one without hard links: a copy.
    if !linkable(source) || fs::hard_link(source, &exe).is_err() {
        copy_tree(source, &exe)?;
    }
    if let Some(src_dir) = source.parent() {
        for name in SIDECARS {
            let from = src_dir.join(name);
            if fs::symlink_metadata(&from).is_ok() {
                copy_tree(&from, &tmp.join(name))?;
            }
        }
    }
    Ok(())
}

/// Renames `dir` out of place, then deletes it. A directory whose files are executing cannot be renamed on
/// Windows; it stays.
fn discard(core: &Path, name: &str) -> io::Result<()> {
    let from = core.join(name);
    if name.starts_with(GC_PREFIX) {
        return fs::remove_dir_all(from);
    }
    let target = core.join(format!("{GC_PREFIX}{name}-{}", unique_suffix()));
    fs::rename(&from, &target)?;
    fs::remove_dir_all(target)
}

/// `source` where it is a versioned copy already, of whatever version: only complete ones get such a name.
fn published(layout: &Layout, source: &Path) -> Option<VersionedCopy> {
    let dir = source
        .parent()
        .filter(|dir| dir.parent() == Some(layout.core.as_path()))?;
    let name = dir
        .file_name()?
        .to_str()
        .filter(|name| versions::is_version_dir(name))?;
    let (version, hash8) = name.rsplit_once('-')?;
    Some(VersionedCopy {
        key: versions::version_key(version, hash8),
        dir: dir.to_owned(),
        bin: source.to_owned(),
        copied: false,
    })
}

/// Ensures `<core>/<ver>-<hash8>/` holds a complete copy of `source`. Idempotent: an existing complete copy is
/// left untouched. Safe against concurrent callers: exactly one rename wins and the others drop their temp dir.
pub fn ensure(layout: &Layout, version: &str, source: &Path) -> io::Result<VersionedCopy> {
    let len = fs::metadata(source)?.len();
    if let Some(copy) = published(layout, source) {
        return Ok(copy);
    }
    let key = versions::version_key(version, &hash_file(source)?);
    let dir = layout.core_version_dir(&key);
    let bin = dir.join(exe_name());
    let ready = |copied| VersionedCopy {
        key: key.clone(),
        dir: dir.clone(),
        bin: bin.clone(),
        copied,
    };
    if complete(&bin, len) {
        return Ok(ready(false));
    }
    fs::create_dir_all(&layout.core)?;
    let tmp = layout.core.join(format!("{TMP_PREFIX}{key}-{}", unique_suffix()));
    if let Err(err) = fill(&tmp, source) {
        let _ = fs::remove_dir_all(&tmp);
        return Err(err);
    }
    let mut last = None;
    for _ in 0..PUBLISH_ATTEMPTS {
        match fs::rename(&tmp, &dir) {
            Ok(()) => return Ok(ready(true)),
            Err(err) => last = Some(err),
        }
        // Checked after every failed rename: a concurrent launcher publishes the same build at any moment.
        if complete(&bin, len) {
            fs::remove_dir_all(&tmp)?;
            return Ok(ready(false));
        }
        // Something incomplete holds the name (a rename only ever publishes complete copies): set it aside.
        set_aside(&layout.core, &dir, &exe_name(), len);
    }
    let _ = fs::remove_dir_all(&tmp);
    Err(last.unwrap_or_else(|| io::Error::other("no publish attempt was made")))
}

/// Renames attempted by [`ensure`]; after each failed one an incomplete directory in the way is set aside.
const PUBLISH_ATTEMPTS: u32 = 3;

/// Moves `dir` out of place and deletes it, unless it turns out complete once moved (a concurrent launcher
/// published it after the caller's check): that copy goes back, or is dropped if another one took the name.
/// Failures are left to the caller's next rename to report.
fn set_aside(core: &Path, dir: &Path, exe: &str, len: u64) {
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let aside = core.join(format!("{GC_PREFIX}{name}-{}", unique_suffix()));
    if fs::rename(dir, &aside).is_err() {
        return;
    }
    if complete(&aside.join(exe), len) && fs::rename(&aside, dir).is_ok() {
        return;
    }
    let _ = fs::remove_dir_all(&aside);
}

fn modified_ms(md: &fs::Metadata) -> u64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Names of the version dirs that hold a running executable.
fn in_use(core: &Path) -> io::Result<Vec<String>> {
    let core = fs::canonicalize(core).unwrap_or_else(|_| core.to_path_buf());
    Ok(platform::sys_running_exes()?
        .into_iter()
        .filter_map(|exe| {
            let rest = exe.strip_prefix(&core).ok()?;
            let first = rest.components().next()?;
            Some(first.as_os_str().to_string_lossy().into_owned())
        })
        .collect())
}

/// Collects old copies, keeping `current`, the newest two and every copy in use (none goes when that is unknown).
/// Returns what it removed; a copy that cannot be removed (in use on Windows) is skipped.
pub fn collect(layout: &Layout, current: &VersionedCopy) -> io::Result<Vec<String>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(&layout.core)? {
        let entry = entry?;
        let md = entry.metadata()?;
        if md.is_dir() {
            entries.push(Entry {
                name: entry.file_name().to_string_lossy().into_owned(),
                modified_ms: modified_ms(&md),
            });
        }
    }
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let current_name = current
        .dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut used = in_use(&layout.core)?;
    used.extend(crate::serving::version_dir(&layout.state, &layout.core));
    let victims = versions::gc_victims(&entries, &current_name, &used, now_ms);
    Ok(victims
        .into_iter()
        .filter(|name| discard(&layout.core, name).is_ok())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh core dir holding `<core>/v/` with an executable of `exe_len` bytes (`None`: no `v/`).
    fn core_with(exe_len: Option<usize>) -> (PathBuf, PathBuf) {
        let core = std::env::temp_dir().join(format!("zkcp-{}-{}", std::process::id(), unique_suffix()));
        let dir = core.join("v");
        fs::create_dir_all(&core).unwrap();
        if let Some(n) = exe_len {
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("zk"), vec![7u8; n]).unwrap();
        }
        (core, dir)
    }

    fn entries(core: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(core)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_build_is_the_versioned_copy_key_of_the_binary() {
        // Two binaries of one version are two builds; the copy of either reports what its source does.
        let (core, _) = core_with(None);
        let (a, b) = (core.join("a"), core.join("b"));
        fs::write(&a, b"one binary").unwrap();
        fs::write(&b, b"another binary").unwrap();
        let build_a = exe_build(&a, "0.1.0").unwrap();
        assert_eq!(build_a, versions::version_key("0.1.0", &hash_file(&a).unwrap()));
        assert_ne!(build_a, exe_build(&b, "0.1.0").unwrap());
        let dir = core.join(build_a.replace('+', "-"));
        fs::create_dir_all(&dir).unwrap();
        fs::copy(&a, dir.join("zk")).unwrap();
        assert_eq!(exe_build(&dir.join("zk"), "0.1.0").unwrap(), build_a);
        // In a versioned dir, its name is the build (the launcher named it after the bytes); it is not hashed again.
        let named = core.join("0.1.0-0123abcd");
        fs::create_dir_all(&named).unwrap();
        fs::copy(&b, named.join("zk")).unwrap();
        assert_eq!(exe_build(&named.join("zk"), "0.1.0").unwrap(), "0.1.0+0123abcd");
        assert!(exe_build(&core.join("missing"), "0.1.0").is_err());
        fs::remove_dir_all(&core).unwrap();
    }

    #[test]
    fn set_aside_never_drops_a_complete_copy() {
        // Published by another launcher between the caller's check and the move: it goes back in place.
        let (core, dir) = core_with(Some(5));
        set_aside(&core, &dir, "zk", 5);
        assert_eq!(entries(&core), ["v"]);
        assert_eq!(fs::read(dir.join("zk")).unwrap(), vec![7u8; 5]);
        fs::remove_dir_all(&core).unwrap();
    }

    #[test]
    fn set_aside_removes_an_incomplete_copy() {
        let (core, dir) = core_with(Some(3));
        set_aside(&core, &dir, "zk", 5);
        assert_eq!(entries(&core), Vec::<String>::new());
        // Nothing in the way: nothing happens.
        set_aside(&core, &dir, "zk", 5);
        assert_eq!(entries(&core), Vec::<String>::new());
        fs::remove_dir_all(&core).unwrap();
    }
}

#[cfg(test)]
mod race_tests {
    use std::sync::Barrier;

    use zookeepr_proto::layout::{Env, Inputs, resolve};

    use super::*;
    use crate::layout::{RealFacts, current_platform};

    #[test]
    fn concurrent_ensures_publish_one_complete_copy() {
        // AC-UPG-03 on every platform: 8 launchers at once, one complete copy, no leftovers, no errors. The home
        // name stays short: the layout rejects socket paths over 106 bytes even under a long TMPDIR.
        let home = std::env::temp_dir().join(format!("zr{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        let env = Env::new().with("ZOOKEEPR_HOME", home.to_str().unwrap());
        let cwd = home.to_str().unwrap();
        let layout = resolve(&Inputs {
            platform: current_platform(),
            env: &env,
            cwd,
            facts: &RealFacts::new(),
        })
        .unwrap();
        let source = home.join("source.bin");
        let bytes: Vec<u8> = (0..200_000u32).map(|i| (i % 253) as u8).collect();
        fs::write(&source, &bytes).unwrap();
        let barrier = Barrier::new(8);
        let copies: Vec<VersionedCopy> = std::thread::scope(|s| {
            let all: Vec<_> = (0..8)
                .map(|_| {
                    s.spawn(|| {
                        barrier.wait();
                        ensure(&layout, "0.4.0", &source).unwrap()
                    })
                })
                .collect();
            all.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(copies.iter().all(|c| c.dir == copies[0].dir));
        assert!(copies.iter().any(|c| c.copied));
        let names: Vec<String> = fs::read_dir(&layout.core)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
        assert_eq!(fs::read(&copies[0].bin).unwrap(), bytes);
        fs::remove_dir_all(&home).unwrap();
    }
}
