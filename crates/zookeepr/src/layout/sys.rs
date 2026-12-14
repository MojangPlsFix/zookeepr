//! The IO shell of the layout: real filesystem facts, the process env, and run-dir creation. Decisions live in
//! `zookeepr_proto::layout`; the `sys_*` functions are thin syscall wrappers.

use std::io;
use std::path::Path;

use zookeepr_proto::layout::{
    DirFacts, ENV_KEYS, Env, Facts, Inputs, Layout, LayoutError, Platform, check_dir, resolve,
};

/// The real [`Facts`]: `stat`, `realpath` and `statfs` on the live filesystem.
#[derive(Debug, Clone, Copy)]
pub struct RealFacts {
    uid: u32,
}

impl RealFacts {
    pub fn new() -> Self {
        Self { uid: sys_euid() }
    }
}

impl Default for RealFacts {
    fn default() -> Self {
        Self::new()
    }
}

impl Facts for RealFacts {
    fn uid(&self) -> u32 {
        self.uid
    }

    fn stat(&self, path: &str) -> Option<DirFacts> {
        sys_stat(Path::new(path)).ok()
    }

    fn canonicalize(&self, path: &str) -> Option<String> {
        std::fs::canonicalize(path).ok()?.into_os_string().into_string().ok()
    }

    fn on_drvfs(&self, path: &str) -> bool {
        // The socket dir may not exist yet; its nearest existing ancestor decides the filesystem.
        Path::new(path)
            .ancestors()
            .find_map(|dir| sys_fs_magic(dir).ok())
            .is_some_and(is_drvfs_magic)
    }
}

/// `statfs` magics of filesystems that cannot host an `AF_UNIX` socket: 9p (WSL2 drvfs) and WSL1 drvfs.
pub const DRVFS_MAGICS: [i128; 2] = [0x0102_1997, 0x5346_4846];

pub fn is_drvfs_magic(magic: i128) -> bool {
    DRVFS_MAGICS.contains(&magic)
}

/// The layout variables of this process. A non-Unicode value is an error, never silently "unset": an ignored
/// `ZOOKEEPR_HOME` would fall back to the real home.
pub fn process_env() -> Result<Env, LayoutError> {
    let mut env = Env::new();
    for &key in ENV_KEYS {
        if let Some(value) = std::env::var_os(key) {
            let value = value.into_string().map_err(|_| LayoutError::NotUnicode(key))?;
            env.insert(key, &value);
        }
    }
    Ok(env)
}

/// The platform this process runs on.
pub fn current_platform() -> Platform {
    Platform::detect(cfg!(windows), std::env::var("WSL_DISTRO_NAME").ok().as_deref())
}

/// Resolves this process's layout from its env, working directory and the real filesystem. Creates nothing.
pub fn resolve_current() -> Result<Layout, LayoutError> {
    let env = process_env()?;
    let cwd = std::env::current_dir()
        .map_err(|e| io_error(".", &e))?
        .into_os_string()
        .into_string()
        .map_err(|_| LayoutError::NotUnicode("PWD"))?;
    resolve(&Inputs {
        platform: current_platform(),
        env: &env,
        cwd: &cwd,
        facts: &RealFacts::new(),
    })
}

/// Creates the run dir (mode 0700 on Unix) when it is missing, then re-checks owner and mode. An existing dir with
/// the wrong owner or mode is an error and is left untouched (never chmodded).
pub fn prepare_run_dir(layout: &Layout) -> Result<(), LayoutError> {
    let run = &layout.run;
    if let Some(parent) = run.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io_error(&parent.to_string_lossy(), &e))?;
    }
    match sys_mkdir_private(run) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(io_error(&run.to_string_lossy(), &e)),
    }
    if layout.platform == Platform::Windows {
        // The user-only DACL is applied and verified by the IPC layer (AC-SEC-04).
        return Ok(());
    }
    let st = sys_stat(run).map_err(|e| io_error(&run.to_string_lossy(), &e))?;
    check_dir(st, sys_euid()).map_err(|reason| LayoutError::UntrustedRunDir {
        path: run.to_string_lossy().into_owned(),
        reason,
    })
}

fn io_error(path: &str, e: &io::Error) -> LayoutError {
    LayoutError::Io {
        path: path.to_owned(),
        error: e.to_string(),
    }
}

#[cfg(unix)]
fn sys_euid() -> u32 {
    rustix::process::geteuid().as_raw()
}

#[cfg(not(unix))]
fn sys_euid() -> u32 {
    0
}

#[cfg(unix)]
fn sys_stat(path: &Path) -> io::Result<DirFacts> {
    let st = rustix::fs::stat(path)?;
    Ok(DirFacts {
        is_dir: rustix::fs::FileType::from_raw_mode(st.st_mode) == rustix::fs::FileType::Directory,
        uid: st.st_uid,
        mode: st.st_mode,
    })
}

#[cfg(not(unix))]
fn sys_stat(path: &Path) -> io::Result<DirFacts> {
    let md = std::fs::metadata(path)?;
    Ok(DirFacts {
        is_dir: md.is_dir(),
        uid: 0,
        mode: 0o700,
    })
}

#[cfg(unix)]
fn sys_fs_magic(path: &Path) -> io::Result<i128> {
    Ok(i128::from(rustix::fs::statfs(path)?.f_type))
}

#[cfg(not(unix))]
fn sys_fs_magic(_path: &Path) -> io::Result<i128> {
    Ok(0)
}

#[cfg(unix)]
fn sys_mkdir_private(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(not(unix))]
fn sys_mkdir_private(path: &Path) -> io::Result<()> {
    std::fs::create_dir(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drvfs_magics_are_9p_and_wsl1_drvfs() {
        // AC-ENV-10: the magics of 9p (WSL2 drvfs) and WSL1 drvfs, nothing else.
        assert!(is_drvfs_magic(0x0102_1997));
        assert!(is_drvfs_magic(0x5346_4846));
        assert!(!is_drvfs_magic(0xef53));
        assert!(!is_drvfs_magic(0x0102_1994));
    }
}
