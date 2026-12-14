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

/// The copy is complete: its executable has the source's length.
fn complete(bin: &Path, len: u64) -> bool {
    fs::metadata(bin).is_ok_and(|md| md.is_file() && md.len() == len)
}

fn unique_suffix() -> String {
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

/// Fills `tmp` with the executable (and the sidecars next to it).
fn fill(tmp: &Path, source: &Path) -> io::Result<()> {
    fs::create_dir(tmp)?;
    copy_tree(source, &tmp.join(exe_name()))?;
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

/// Ensures `<core>/<ver>-<hash8>/` holds a complete copy of `source`. Idempotent: an existing complete copy is
/// left untouched. Safe against concurrent callers: exactly one rename wins and the others drop their temp dir.
pub fn ensure(layout: &Layout, version: &str, source: &Path) -> io::Result<VersionedCopy> {
    let len = fs::metadata(source)?.len();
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
    if !complete(&bin, len) {
        // Usually nothing is there; else an incomplete or corrupt copy (a rename publishes only complete ones),
        // which goes. A failure here (nothing to remove, or no permission) surfaces as the rename's error below.
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let _ = discard(&layout.core, &name);
    }
    let tmp = layout.core.join(format!("{TMP_PREFIX}{key}-{}", unique_suffix()));
    let published = fill(&tmp, source).and_then(|()| fs::rename(&tmp, &dir));
    match published {
        Ok(()) => Ok(ready(true)),
        Err(_) if complete(&bin, len) => {
            // Another launcher published the same build first.
            fs::remove_dir_all(&tmp)?;
            Ok(ready(false))
        }
        Err(err) => {
            let _ = fs::remove_dir_all(&tmp);
            Err(err)
        }
    }
}

fn modified_ms(md: &fs::Metadata) -> u64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Names of the version dirs that hold a running executable.
fn in_use(core: &Path) -> Vec<String> {
    let core = fs::canonicalize(core).unwrap_or_else(|_| core.to_path_buf());
    platform::sys_running_exes()
        .into_iter()
        .filter_map(|exe| {
            let rest = exe.strip_prefix(&core).ok()?;
            let first = rest.components().next()?;
            Some(first.as_os_str().to_string_lossy().into_owned())
        })
        .collect()
}

/// Collects old copies, keeping `current`, the newest two and every copy in use. Returns what it removed;
/// a copy that cannot be removed (in use on Windows) is skipped.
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
    let victims = versions::gc_victims(&entries, &current_name, &in_use(&layout.core), now_ms);
    Ok(victims
        .into_iter()
        .filter(|name| discard(&layout.core, name).is_ok())
        .collect())
}
