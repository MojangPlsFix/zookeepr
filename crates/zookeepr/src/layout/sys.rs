//! The IO shell of the layout: real filesystem facts, the process env, and run-dir creation. Decisions live in
//! `zookeepr_proto::layout`; the `sys_*` functions are thin syscall wrappers.

use std::io;
use std::path::{Path, PathBuf};

use zookeepr_proto::layout::{
    DirFacts, ENV_KEYS, Env, Facts, Inputs, Layout, LayoutError, Platform, SOCKET_NAME, SocketSource, check_run_dir,
    owns_state, resolve,
};

use crate::ipc::launch::{caller_env, detach::Login};
use crate::ipc::{holder, platform};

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
        let Some((dir, magic)) = nearest_magic(Path::new(path)) else {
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

/// The nearest existing ancestor of `path` and its `statfs` magic.
fn nearest_magic(path: &Path) -> Option<(&Path, i128)> {
    path.ancestors()
        .find_map(|dir| sys_fs_magic(dir).ok().map(|magic| (dir, magic)))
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
    // The user's own, where an SSH login names another's.
    if env.get("XDG_RUNTIME_DIR").is_some()
        && let Some(own) = caller_env().get("XDG_RUNTIME_DIR")
    {
        env.insert("XDG_RUNTIME_DIR", own);
    }
    Ok(env)
}

/// The platform this process runs on.
pub fn current_platform() -> Platform {
    Platform::detect(cfg!(windows), std::env::var("WSL_DISTRO_NAME").ok().as_deref())
}

/// Whether the file system with `statfs` magic `magic` may be shared with other hosts: NFS, SMB, AFS, Ceph, Lustre, GPFS,
/// BeeGFS, and FUSE, which others use. A socket there is no socket on the next host, or cannot be made at all.
pub fn is_shared_fs(magic: i128) -> bool {
    // The kernel's `f_type` may be sign-extended.
    let magic = magic & 0xffff_ffff;
    [
        0x6969,
        0x517b,
        0xff53_4d42,
        0xfe53_4d42,
        0x5346_414f,
        0x00c3_6400,
        0x0bd0_0bd0,
        0x6573_5546,
    ]
    .contains(&magic)
}

/// `env` without `$XDG_RUNTIME_DIR`: the run dir is in the state dir.
fn without_runtime_dir(env: &Env) -> Env {
    env.without("XDG_RUNTIME_DIR")
}

fn resolve_in(env: &Env) -> Result<Layout, LayoutError> {
    let cwd = std::env::current_dir()
        .map_err(|e| io_error(".", &e))?
        .into_os_string()
        .into_string()
        .map_err(|_| LayoutError::NotUnicode("PWD"))?;
    resolve(&Inputs {
        platform: current_platform(),
        env,
        cwd: &cwd,
        facts: &RealFacts::new(),
    })
}

/// Resolves this process's layout from its env, working directory and the real filesystem, in the run dir the instance
/// runs in ([`in_use`]). Creates nothing; the records of PTY holders that are gone may be forgotten.
pub fn resolve_current() -> Result<Layout, LayoutError> {
    resolve_from(&process_env()?, platform::sys_login(&caller_env()))
}

/// [`resolve_current`] for `env` and `login`. From a login that `$XDG_RUNTIME_DIR` ends with, a new run dir is in the
/// state dir, unless that is shared with other hosts or cannot hold it: then the runtime dir, which stays as long as the
/// core does, in the session it runs in.
fn resolve_from(env: &Env, login: Login) -> Result<Layout, LayoutError> {
    if login.outlasts_manager()
        && let Ok(layout) = resolve_in(&without_runtime_dir(env))
        && !nearest_magic(&layout.run).is_some_and(|(_, magic)| is_shared_fs(magic))
    {
        return Ok(in_use(layout));
    }
    resolve_in(env).map(in_use)
}

/// Every socket this instance may use when `ZOOKEEPR_SOCKET` is ignored: a core may start where its PTY holders still are,
/// and another login of its user may find the other of the two run dirs.
pub fn own_sockets() -> Result<Vec<PathBuf>, LayoutError> {
    let env = process_env()?.without("ZOOKEEPR_SOCKET");
    let first = resolve_in(&env);
    let layouts = [first.clone(), resolve_in(&without_runtime_dir(&env))];
    let sockets: Vec<PathBuf> = layouts
        .into_iter()
        .flatten()
        .flat_map(|layout| [layout.socket.clone(), in_use(layout).socket])
        .collect();
    if sockets.is_empty() {
        first?;
    }
    Ok(sockets)
}

/// `layout` in the run dir its running core or PTY holders use. `$XDG_RUNTIME_DIR` may differ from the one the core was
/// started with (a WSL distro whose user session was not up yet, `su`, a login without one), and the run dir with it:
/// without this the core that runs is unreachable and holds `core.lock` against a second one. A socket the environment
/// names, and an isolated home, are exact.
fn in_use(layout: Layout) -> Layout {
    #[derive(serde::Deserialize)]
    struct Recorded {
        run_dir: Option<PathBuf>,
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

/// Makes the state dir, whose files say what the user's terminals run: his alone, whatever the login's umask, also where
/// an older version made it for more. One that the user names or links himself keeps its mode.
pub fn prepare_state_dir(layout: &Layout) -> io::Result<()> {
    let state = &layout.state;
    let env = process_env().map_err(io::Error::other)?;
    let cwd = std::env::current_dir().unwrap_or_default();
    let own = owns_state(layout.platform, &env, &cwd.to_string_lossy(), state);
    sys_state_dir(state, own)
}

/// Creates the run dir (mode 0700; Windows: a DACL for this user alone) when it is missing, then re-checks owner and
/// mode (Windows: owner and DACL). An existing dir that fails the check is an error and is left untouched.
pub fn prepare_run_dir(layout: &Layout) -> Result<(), LayoutError> {
    let run = &layout.run;
    if run.starts_with(&layout.state) {
        prepare_state_dir(layout).map_err(|e| io_error(&layout.state.to_string_lossy(), &e))?;
    }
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

#[cfg(unix)]
fn sys_state_dir(dir: &Path, own: bool) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let found = std::fs::symlink_metadata(dir)?;
    if own && found.is_dir() && found.permissions().mode() & 0o777 != 0o700 {
        // A file system without modes is no reason not to start.
        if let Err(error) = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)) {
            tracing::warn!(%error, dir = %dir.display(), "others may read the state");
        }
    }
    Ok(())
}

/// `%LOCALAPPDATA%` is the user's alone already.
#[cfg(windows)]
fn sys_state_dir(dir: &Path, _own: bool) -> io::Result<()> {
    std::fs::create_dir_all(dir)
}

#[cfg(windows)]
fn sys_mkdir_private(path: &Path) -> io::Result<()> {
    platform::sys_create_private_dir(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC-SEC-19: the files in it name the user's folders and what he started.
    #[cfg(unix)]
    #[test]
    fn the_state_dir_is_made_the_users_alone_and_his_own_folders_stay() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        let root = std::env::temp_dir().join(format!("zk-state-dir-{}", std::process::id()));
        let chmod = |dir: &Path, mode| std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
        let mode = |dir: &Path| std::fs::metadata(dir).unwrap().permissions().mode() & 0o777;
        let (home, state) = (root.join("user"), root.join("user/zookeepr"));
        std::fs::create_dir_all(&home).unwrap();
        chmod(&home, 0o755);
        sys_state_dir(&state.join("new/zookeepr"), true).unwrap();
        for made in [state.clone(), state.join("new"), state.join("new/zookeepr")] {
            assert_eq!(mode(&made), 0o700, "{}", made.display());
        }
        for old in [0o775, 0o755, 0o500] {
            chmod(&state, old);
            sys_state_dir(&state, true).unwrap();
            assert_eq!((mode(&state), mode(&home)), (0o700, 0o755), "{old:o}");
        }
        // Named by the user, or a link of his.
        chmod(&state, 0o750);
        sys_state_dir(&state, false).unwrap();
        symlink(&state, home.join("link")).unwrap();
        sys_state_dir(&home.join("link"), true).unwrap();
        assert_eq!(mode(&state), 0o750);
        std::fs::remove_dir_all(&root).unwrap();
    }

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

    #[test]
    fn a_shared_file_system_is_known_by_its_magic() {
        // NFS, and SMB2 as a 32-bit and as a sign-extended 64-bit `f_type`; ext4, tmpfs, btrfs and ZFS are local.
        for magic in [0x6969, 0xfe53_4d42, i128::from(0xfe53_4d42_u32.cast_signed())] {
            assert!(is_shared_fs(magic), "{magic:x}");
        }
        for magic in [0xef53, 0x0102_1994, 0x9123_683e, 0x2fc1_2fc1] {
            assert!(!is_shared_fs(magic), "{magic:x}");
        }
    }

    /// From an SSH login that takes the runtime dir with it, a new run dir is in the state dir; the core that already runs
    /// in the runtime dir is found there, and a state dir too deep for a socket leaves it there too.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_ssh_login_without_linger_puts_the_run_dir_in_the_state_dir() {
        let root = std::env::temp_dir().join(format!("zkrl{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let path = |name: &str| root.join(name).to_str().unwrap().to_owned();
        std::fs::create_dir_all(root.join("s/zookeepr")).unwrap();
        sys_mkdir_private(&root.join("rt")).unwrap();
        sys_mkdir_private(&root.join("rt/zookeepr")).unwrap();
        let env = Env::new()
            .with("HOME", &path("home"))
            .with("XDG_STATE_HOME", &path("s"))
            .with("XDG_RUNTIME_DIR", &path("rt"));
        let ssh = Login {
            ssh: true,
            ..Login::default()
        };
        let run = |env: &Env, login| resolve_from(env, login).unwrap().run.to_str().unwrap().to_owned();
        let (state, runtime) = (path("s/zookeepr/run"), path("rt/zookeepr"));
        assert_eq!(run(&env, ssh), state);
        for other in [
            Login::default(),
            Login { linger: true, ..ssh },
            Login { in_unit: true, ..ssh },
        ] {
            assert_eq!(run(&env, other), runtime, "{other:?}");
        }
        let deep = env.clone().with("XDG_STATE_HOME", &path(&"d".repeat(100)));
        assert_eq!(run(&deep, ssh), runtime, "a socket path over the limit");

        std::fs::write(
            root.join("s/zookeepr/core.json"),
            format!(r#"{{"run_dir":"{runtime}"}}"#),
        )
        .unwrap();
        assert_eq!(run(&env, ssh), state, "nothing runs there any more");
        let core = platform::sys_bind_owner_only(&root.join("rt/zookeepr/core.sock")).unwrap();
        assert_eq!(run(&env, ssh), runtime, "the core started without SSH");
        drop(core);
        std::fs::remove_dir_all(&root).unwrap();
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
