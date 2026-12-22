//! The IO shell of the layout: real filesystem facts, the process env, and run-dir creation. Decisions live in
//! `zookeepr_proto::layout`; the `sys_*` functions are thin syscall wrappers.

use std::io;
use std::path::Path;

use zookeepr_proto::layout::{
    DirFacts, ENV_KEYS, Env, Facts, Inputs, Layout, LayoutError, Platform, SOCKET_NAME, SocketSource, check_run_dir,
    resolve,
};

use crate::ipc::holder;

#[cfg(windows)]
use crate::ipc::platform;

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
        let Some((dir, magic)) = Path::new(path)
            .ancestors()
            .find_map(|dir| sys_fs_magic(dir).ok().map(|magic| (dir, magic)))
        else {
            return false;
        };
        if magic != WSLFS_MAGIC {
            return is_drvfs(magic, None);
        }
        let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        let mounts = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
        is_drvfs(magic, mount_fstype(&mounts, &dir.to_string_lossy()))
    }
}

/// `statfs` magic of 9p (WSL2 drvfs), which cannot host an `AF_UNIX` socket.
pub const P9_MAGIC: i128 = 0x0102_1997;
/// `statfs` magic WSL1 reports for its root filesystem (`wslfs`/`lxfs`, which hosts sockets) and for drvfs alike.
pub const WSLFS_MAGIC: i128 = 0x5346_4846;

/// Whether a filesystem with `statfs` magic `magic` is drvfs or 9p (AC-ENV-10). Under WSL1's shared magic the mount
/// table's type decides (`fstype`, see [`mount_fstype`]); without one it counts as drvfs, the safe answer.
pub fn is_drvfs(magic: i128, fstype: Option<&str>) -> bool {
    match magic {
        P9_MAGIC => true,
        WSLFS_MAGIC => fstype.is_none_or(|t| t == "drvfs" || t == "9p"),
        _ => false,
    }
}

/// The filesystem type of the mount holding absolute `path`, from `/proc/self/mountinfo` text: the entry with the
/// longest mount point that is `path` or one of its ancestors.
pub fn mount_fstype<'a>(mountinfo: &'a str, path: &str) -> Option<&'a str> {
    let mut best: Option<(usize, &str)> = None;
    for line in mountinfo.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let (Some(point), Some(dash)) = (fields.get(4), fields.iter().position(|f| *f == "-")) else {
            continue;
        };
        let Some(fstype) = fields.get(dash + 1) else { continue };
        let point = point.replace("\\040", " ");
        let inside = point == "/"
            || path == point
            || path
                .strip_prefix(point.as_str())
                .is_some_and(|rest| rest.starts_with('/'));
        if inside && best.is_none_or(|(len, _)| point.len() >= len) {
            best = Some((point.len(), fstype));
        }
    }
    best.map(|(_, fstype)| fstype)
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

/// Resolves this process's layout from its env, working directory and the real filesystem, in the run dir the instance
/// runs in ([`in_use`]). Creates nothing; the records of PTY holders that are gone may be forgotten.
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
    .map(in_use)
}

/// `layout` in the run dir its running core or PTY holders use. `$XDG_RUNTIME_DIR` may differ from the one the core was
/// started with (a WSL distro whose user session was not up yet, `su`, a login without one), and the run dir with it:
/// without this the core that runs is unreachable and holds `core.lock` against a second one. A socket the environment
/// names, and an isolated home, are exact.
fn in_use(layout: Layout) -> Layout {
    #[derive(serde::Deserialize)]
    struct Recorded {
        run_dir: Option<std::path::PathBuf>,
    }
    if !matches!(layout.socket_source, SocketSource::Runtime | SocketSource::StateRun) {
        return layout;
    }
    let recorded = std::fs::read(crate::ipc::daemon::core_json(&layout))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Recorded>(&bytes).ok())
        .and_then(|core| core.run_dir)
        .filter(|run| run.is_absolute() && *run != layout.run);
    let Some(run) = recorded else { return layout };
    let ours = sys_stat(&run).is_ok_and(|st| check_run_dir(layout.platform, st, sys_euid()).is_ok());
    let there = Layout {
        socket: run.join(SOCKET_NAME),
        run,
        ..layout.clone()
    };
    if ours && (holder::listens(&there.socket) || holder::any_live(&there)) {
        there
    } else {
        layout
    }
}

/// Creates the run dir (mode 0700; Windows: a DACL for this user alone) when it is missing, then re-checks owner and
/// mode (Windows: owner and DACL). An existing dir that fails the check is an error and is left untouched.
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
    let st = sys_stat(run).map_err(|e| io_error(&run.to_string_lossy(), &e))?;
    check_run_dir(layout.platform, st, sys_euid()).map_err(|reason| LayoutError::UntrustedRunDir {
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
    use std::os::unix::fs::MetadataExt;
    let md = std::fs::metadata(path)?;
    Ok(DirFacts {
        is_dir: md.is_dir(),
        uid: md.uid(),
        mode: md.mode(),
    })
}

/// Windows has no uid or mode: 0700 stands for "owned by this user, and the DACL allows no one else", which a
/// directory whose security cannot be read is not.
#[cfg(windows)]
fn sys_stat(path: &Path) -> io::Result<DirFacts> {
    let md = std::fs::metadata(path)?;
    let private = platform::sys_open_nofollow(path).and_then(|dir| platform::sys_owner_only(&dir));
    Ok(DirFacts {
        is_dir: md.is_dir(),
        uid: 0,
        mode: if private.unwrap_or(false) { 0o700 } else { 0o755 },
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

#[cfg(windows)]
fn sys_mkdir_private(path: &Path) -> io::Result<()> {
    platform::sys_create_private_dir(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drvfs_is_9p_and_wsl1_drvfs_not_the_wsl1_root() {
        // AC-ENV-10: 9p always; WSL1's shared magic by mount type (its root `wslfs`/`lxfs` hosts sockets).
        assert!(is_drvfs(P9_MAGIC, None));
        assert!(is_drvfs(WSLFS_MAGIC, Some("drvfs")));
        assert!(is_drvfs(WSLFS_MAGIC, None));
        assert!(!is_drvfs(WSLFS_MAGIC, Some("wslfs")));
        assert!(!is_drvfs(WSLFS_MAGIC, Some("lxfs")));
        assert!(!is_drvfs(0xef53, None));
        assert!(!is_drvfs(0x0102_1994, Some("drvfs")));
    }

    /// A WSL1 `/proc/self/mountinfo` (Windows 11 26100).
    const WSL1_MOUNTS: &str = "2 2 0:2 / / rw,noatime - wslfs rootfs rw\n\
        7 2 0:7 / /run rw,nosuid,nodev shared:5 - tmpfs none rw,mode=755\n\
        15 2 0:14 / /mnt/c rw,noatime - drvfs C:\\134 rw,uid=0,gid=0,case=off\n\
        16 2 0:15 / /mnt/my\\040disk rw,noatime - drvfs D:\\134 rw\n";

    #[test]
    fn mount_fstype_takes_the_longest_mount_point() {
        assert_eq!(
            mount_fstype(WSL1_MOUNTS, "/home/zk/.zookeepr-home/ab12cd34/run"),
            Some("wslfs")
        );
        assert_eq!(mount_fstype(WSL1_MOUNTS, "/"), Some("wslfs"));
        assert_eq!(mount_fstype(WSL1_MOUNTS, "/mnt/c"), Some("drvfs"));
        assert_eq!(mount_fstype(WSL1_MOUNTS, "/mnt/c/Users/x/run"), Some("drvfs"));
        assert_eq!(mount_fstype(WSL1_MOUNTS, "/mnt/cdrom"), Some("wslfs"));
        assert_eq!(mount_fstype(WSL1_MOUNTS, "/run/zk"), Some("tmpfs"));
        assert_eq!(mount_fstype(WSL1_MOUNTS, "/mnt/my disk/x"), Some("drvfs"));
        assert_eq!(mount_fstype("garbage line\n", "/x"), None);
        // A later mount over the same point hides the earlier one.
        let over = format!("{WSL1_MOUNTS}17 15 0:16 / /mnt/c rw - tmpfs none rw\n");
        assert_eq!(mount_fstype(&over, "/mnt/c/x"), Some("tmpfs"));
    }
}
