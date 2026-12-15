//! `Instance` / `TestHome` (testing/E2E.md §2.2, §2.13): one isolated installation under a short `<h>`, its
//! daemons, and its cleanup.
//!
//! `<h>` is `target/zk/<8 hex>`, on the binaries' filesystem so installs are hard links, or `/tmp/zk/<8 hex>` when
//! that socket path would be too long (or a named subdirectory of either, [`InstanceBuilder::home_name`]). A root
//! is removed when its instance drops; roots left by a killed test process are pruned (with whatever still runs
//! for them) when the next instance is built. It holds:
//! - `home/`: the fake `HOME`, with fingerprinted read-only sentinels `.claude`, `.agents`, `.codex`, `.config`,
//!   `.local` (AC-ENV-11) and fixture bash rc files;
//! - `install/`: a mini install dir shaped like the release archive (hard links of the binaries under test; on
//!   Windows also the `ghostty-vt.dll` and `conpty\` sidecars), whose `zookeepr` every CLI call and bridge runs,
//!   so autostart takes the production versioned-copy path;
//! - `fakebin/`: the helper programs, first on the daemon's `PATH`;
//! - `fake/`, `src/`, `providers/`, `autostart/`, `artifacts/`, and `test/` with `bootstrap.toml` (the only way a
//!   daemon-side hook reaches an autostarted daemon) and `clock.json`.
//!
//! The product creates `state/`, `run/` and `core/` itself.
//!
//! Windows: `<h>` is `target\zk\<8 hex>` or `C:\zkt\<8 hex>`; the base environment carries the system variables
//! a Windows process needs (`SystemRoot`, `PATHEXT`, …) with `USERPROFILE`, `HOME`, `APPDATA`, `LOCALAPPDATA`,
//! `TEMP` under `<h>`, and `ZOOKEEPR_ALLOW_ELEVATED=1` (E2E.md §2.12 rule 10).

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use zookeepr_proto::layout::{DirFacts, Env, Facts, Inputs, Layout, Platform, resolve};

use crate::cli::Cli;
use crate::clock::{Clock, VIRTUAL_EPOCH_MS};
use crate::daemon::DaemonHandle;
use crate::procs::{self, ProcInfo};
use crate::{Must, POLL, artifacts, bin_dir, fnv64, journey};

/// The sentinel directories of the fake HOME (AC-ENV-11).
pub const SENTINELS: [&str; 5] = [".claude", ".agents", ".codex", ".config", ".local"];

/// The helper programs linked into `fakebin/` when `just e2e-build` built them.
pub const HELPERS: [&str; 3] = ["zk-test-block", "zk-emit", "zk-fake-harness"];

/// The launcher's daemon `PATH` comes only from the bootstrap; the helpers come first.
#[cfg(unix)]
fn system_path() -> String {
    "/usr/bin:/bin".to_owned()
}

/// `%SystemRoot%`, from the test process (a fixed fact of the machine, not developer configuration).
#[cfg(windows)]
fn system_root() -> String {
    std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned())
}

/// The system directories, then PowerShell 7's directory (the journeys' shell tabs run `pwsh`).
#[cfg(windows)]
fn system_path() -> String {
    let root = system_root();
    let mut dirs = vec![
        format!(r"{root}\System32"),
        root.clone(),
        format!(r"{root}\System32\Wbem"),
        format!(r"{root}\System32\WindowsPowerShell\v1.0"),
    ];
    if let Some(pwsh) = pwsh().parent() {
        dirs.push(pwsh.display().to_string());
    }
    dirs.join(";")
}

/// `PATH`'s list separator.
const PATH_SEP: &str = if cfg!(windows) { ";" } else { ":" };

/// The `git` of the test process's `PATH` (a fact of the machine the suites need, like `pwsh`).
fn real_git() -> Option<PathBuf> {
    let name = format!("git{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(&name))
        .find(|candidate| candidate.is_file())
}

/// PowerShell 7: on the test process's `PATH`, else in its standard install directory.
#[cfg(windows)]
pub fn pwsh() -> PathBuf {
    let on_path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|dir| dir.join("pwsh.exe"))
        .find(|exe| exe.is_file());
    let installed = std::env::var_os("ProgramFiles")
        .map(|pf| Path::new(&pf).join("PowerShell").join("7").join("pwsh.exe"))
        .filter(|exe| exe.is_file());
    on_path
        .or(installed)
        .must("PowerShell 7 (pwsh.exe) is needed by the Windows journeys: winget install Microsoft.PowerShell")
}

/// What the instance root's layout is resolved for.
#[cfg(unix)]
const PLATFORM: Platform = Platform::Linux;
#[cfg(windows)]
const PLATFORM: Platform = Platform::Windows;

/// Graceful-stop and self-exit deadlines of cleanup (E2E.md §2.13 step 1).
const STOP_DEADLINE: Duration = Duration::from_secs(2);

/// `<base>` of every live instance of this process: a descendant that belongs to another instance is that
/// instance's to clean up.
static LIVE: LazyLock<Mutex<Vec<PathBuf>>> = LazyLock::new(|| Mutex::new(Vec::new()));

fn live() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Filesystem facts for layout resolution, read from the real filesystem.
struct FsFacts;

#[cfg(unix)]
impl Facts for FsFacts {
    fn uid(&self) -> u32 {
        rustix::process::geteuid().as_raw()
    }

    fn stat(&self, path: &str) -> Option<DirFacts> {
        let meta = fs::metadata(path).ok()?;
        Some(DirFacts {
            is_dir: meta.is_dir(),
            uid: meta.uid(),
            mode: meta.mode(),
        })
    }

    fn canonicalize(&self, path: &str) -> Option<String> {
        fs::canonicalize(path).ok()?.to_str().map(str::to_owned)
    }

    /// `<h>` is under `/tmp`, never drvfs.
    fn on_drvfs(&self, _path: &str) -> bool {
        false
    }
}

/// Windows layouts never ask for filesystem facts.
#[cfg(windows)]
impl Facts for FsFacts {
    fn uid(&self) -> u32 {
        0
    }

    fn stat(&self, _path: &str) -> Option<DirFacts> {
        None
    }

    fn canonicalize(&self, _path: &str) -> Option<String> {
        None
    }

    fn on_drvfs(&self, _path: &str) -> bool {
        false
    }
}

/// The permission bits a fingerprint covers (Windows: the read-only attribute).
#[cfg(unix)]
fn mode_of(meta: &fs::Metadata) -> u32 {
    meta.mode()
}

#[cfg(windows)]
fn mode_of(meta: &fs::Metadata) -> u32 {
    u32::from(meta.permissions().readonly())
}

/// Sets `path`'s permissions to `mode` (Windows: read-only unless `mode` has an owner write bit).
fn chmod(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    let perms = fs::Permissions::from_mode(mode);
    #[cfg(windows)]
    let perms = {
        let mut perms = fs::metadata(path)?.permissions();
        perms.set_readonly(mode & 0o200 == 0);
        perms
    };
    fs::set_permissions(path, perms)
}

/// `[env]` of `<h>/test/bootstrap.toml`: `KEY = "value"` lines with basic-string escapes.
pub fn render_bootstrap(entries: &[(String, String)]) -> String {
    let mut out =
        String::from("# Written by zookeepr-testkit: passed through to the daemon by test-hooks launchers.\n[env]\n");
    for (key, value) in entries {
        let escaped = value
            .replace('\\', r"\\")
            .replace('"', r#"\""#)
            .replace('\n', r"\n")
            .replace('\t', r"\t");
        out.push_str(&format!("{key} = \"{escaped}\"\n"));
    }
    out
}

/// A fingerprint of everything under `dir`: relative paths, kinds, modes, sizes and contents.
pub fn fingerprint(dir: &Path) -> u64 {
    fn walk(root: &Path, dir: &Path, acc: &mut Vec<u8>) {
        let mut entries: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let rel = path.strip_prefix(root).unwrap_or(&path);
            acc.extend_from_slice(rel.as_os_str().as_encoded_bytes());
            acc.extend_from_slice(&mode_of(&meta).to_le_bytes());
            acc.extend_from_slice(&meta.len().to_le_bytes());
            if meta.is_file() {
                acc.extend_from_slice(&fs::read(&path).unwrap_or_default());
            } else if meta.is_dir() {
                walk(root, &path, acc);
            }
        }
    }
    let mut acc = Vec::new();
    walk(dir, dir, &mut acc);
    fnv64(&acc)
}

struct Home {
    /// `<roots>/<8 hex>`: everything of the instance, removed at the end.
    base: PathBuf,
    /// `<h>`, the `ZOOKEEPR_HOME`.
    root: PathBuf,
    layout: Layout,
    env: Vec<(String, String)>,
    bootstrap: Vec<(String, String)>,
    sentinels: u64,
    counter: AtomicU32,
}

/// One isolated `<h>`; cheap to clone (shared).
#[derive(Clone)]
pub struct TestHome(Arc<Home>);

/// Installs `from` at `to` without copying: a hard link (the install dir shaped like the release archive), else a
/// symlink when the roots are on another filesystem than the binaries. Never a copy on Linux: the debug app alone
/// is ~850 MB per instance. Windows symlinks need a privilege, so there the fallback is a copy.
fn link(from: &Path, to: &Path) {
    if fs::hard_link(from, to).is_err() {
        #[cfg(unix)]
        std::os::unix::fs::symlink(from, to).must(format!("link {} to {}", to.display(), from.display()));
        #[cfg(windows)]
        fs::copy(from, to).must(format!("copy {} to {}", from.display(), to.display()));
    }
}

/// [`link`] for every file under the directory `from` (the `conpty\` sidecar).
#[cfg(windows)]
fn link_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).must(format!("create {}", to.display()));
    for entry in fs::read_dir(from).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            link_tree(&path, &to.join(entry.file_name()));
        } else {
            link(&path, &to.join(entry.file_name()));
        }
    }
}

/// Where instance roots live, preferably on the binaries' filesystem (`target/zk/`, so installs are hard links).
pub const TARGET_ROOTS: &str = "zk";

/// The fallback parent when `target/zk/<8 hex>/<name>/run/core.sock` would exceed the socket limit (AC-ENV-08).
#[cfg(unix)]
pub const TMP_ROOTS: &str = "/tmp/zk";
#[cfg(windows)]
pub const TMP_ROOTS: &str = r"C:\zkt";

/// `<parent>/<8 hex>[/<name>]/run/core.sock`, as long as it gets.
pub fn socket_len(parent: &Path, name: Option<&str>) -> usize {
    parent.as_os_str().len() + "/12345678".len() + name.map_or(0, |n| n.len() + 1) + "/run/core.sock".len()
}

/// The parent of a new instance root: `target/zk/` when the socket path fits, else `/tmp/zk/`.
pub fn roots_parent(target: &Path, name: Option<&str>) -> PathBuf {
    let preferred = target.join(TARGET_ROOTS);
    if socket_len(&preferred, name) <= zookeepr_proto::layout::SOCKET_MAX_BYTES {
        preferred
    } else {
        PathBuf::from(TMP_ROOTS)
    }
}

/// `<base>/.owner`: the pid and start time of the test process that owns a root.
const OWNER: &str = ".owner";

/// How old a root without an owner record must be before it is taken for an abandoned one (its creator writes
/// the record right after `mkdir`).
const UNOWNED_GRACE: Duration = Duration::from_secs(60);

/// `pid start` of an owner record.
fn parse_owner(text: &str) -> Option<(u32, u64)> {
    let mut fields = text.split_whitespace();
    Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
}

/// Whether the root `base` belongs to no live test process (a test killed before its `Drop` ran). A root without
/// a readable record is someone's being created unless it is older than [`UNOWNED_GRACE`].
fn abandoned(base: &Path) -> bool {
    match fs::read_to_string(base.join(OWNER))
        .ok()
        .as_deref()
        .and_then(parse_owner)
    {
        Some((pid, start)) => !procs::alive(pid, start),
        None => fs::metadata(base)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().unwrap_or_default() > UNOWNED_GRACE),
    }
}

/// Removes the roots under `parent` whose test process is gone, after killing whatever still runs for them (a
/// daemon with live terminals never idle-exits). Matching is on the root path only.
pub fn prune_abandoned(parent: &Path) {
    for entry in fs::read_dir(parent).into_iter().flatten().flatten() {
        let base = entry.path();
        if !entry.file_type().is_ok_and(|t| t.is_dir()) || !abandoned(&base) {
            continue;
        }
        for p in procs::scan(&base, false) {
            procs::kill9(p.pid, p.stat.start);
        }
        remove_tree(&base);
    }
}

fn unique_base(name: Option<&str>) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    static PRUNE: std::sync::Once = std::sync::Once::new();
    PRUNE.call_once(|| {
        prune_abandoned(&crate::workspace_target().join(TARGET_ROOTS));
        prune_abandoned(Path::new(TMP_ROOTS));
    });
    let parent = roots_parent(&crate::workspace_target(), name);
    fs::create_dir_all(&parent).must(format!("create {}", parent.display()));
    #[cfg(unix)]
    if parent == Path::new(TMP_ROOTS) {
        let _ = fs::set_permissions(&parent, fs::Permissions::from_mode(0o1777));
    }
    let me = std::process::id();
    let owner = format!("{me} {}\n", procs::start_time(me).unwrap_or_default());
    loop {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let salt = format!("{me}-{}-{nanos}", N.fetch_add(1, Ordering::Relaxed));
        let base = parent.join(format!("{:08x}", fnv64(salt.as_bytes()) as u32));
        match fs::create_dir(&base) {
            Ok(()) => {
                // Renamed into place, so a concurrent prune never reads a half-written record.
                let tmp = base.join(format!("{OWNER}.tmp"));
                fs::write(&tmp, &owner).must("write the root's owner");
                fs::rename(&tmp, base.join(OWNER)).must("record the root's owner");
                return base;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => panic!("create {}: {err}", base.display()),
        }
    }
}

impl TestHome {
    fn create(name: Option<&str>, bootstrap: Vec<(String, String)>, virtual_clock: bool, git_shim: bool) -> TestHome {
        let base = unique_base(name);
        let root = name.map_or_else(|| base.clone(), |n| base.join(n));
        let root_str = root.to_str().must("<h> is UTF-8").to_owned();
        let layout = resolve(&Inputs {
            platform: PLATFORM,
            env: &Env::new().with("ZOOKEEPR_HOME", &root_str),
            cwd: if cfg!(windows) { r"C:\" } else { "/" },
            facts: &FsFacts,
        })
        .must(format!("layout of {root_str}"));
        for dir in [
            "home",
            "install",
            "fakebin",
            "fake",
            "src",
            "providers",
            "autostart",
            "artifacts",
            "test",
            "tmp",
        ] {
            fs::create_dir_all(root.join(dir)).must(format!("create <h>/{dir}"));
        }
        let fake_home = root.join("home");
        fs::write(fake_home.join(".bashrc"), "PS1='$ '\n").must("write .bashrc");
        fs::write(fake_home.join(".bash_profile"), "[ -f ~/.bashrc ] && . ~/.bashrc\n").must("write .bash_profile");
        for sentinel in SENTINELS {
            let dir = fake_home.join(sentinel);
            fs::create_dir(&dir).must(format!("create {sentinel}"));
            let file = dir.join("SENTINEL");
            fs::write(&file, format!("zookeepr-testkit sentinel {sentinel}\n")).must("write sentinel");
            chmod(&file, 0o444).must("chmod sentinel");
            chmod(&dir, 0o555).must("chmod sentinel dir");
        }
        let bins = bin_dir();
        let exe = |name: &str| format!("{name}{}", std::env::consts::EXE_SUFFIX);
        let zookeepr = crate::bin("zookeepr");
        link(&zookeepr, &root.join("install").join(exe("zookeepr")));
        let app = bins.join(exe("zookeepr-app"));
        if app.is_file() {
            link(&app, &root.join("install").join(exe("zookeepr-app")));
        }
        // The sidecars `just e2e-build` put beside the binaries, which the launcher copies into the versioned dir.
        #[cfg(windows)]
        for entry in fs::read_dir(&bins).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll")) {
                link(&path, &root.join("install").join(entry.file_name()));
            } else if entry.file_name() == "conpty" && path.is_dir() {
                link_tree(&path, &root.join("install").join("conpty"));
            }
        }
        for helper in HELPERS {
            let path = bins.join(exe(helper));
            if path.is_file() {
                link(&path, &root.join("fakebin").join(exe(helper)));
            }
        }

        let mut path = format!("{}{PATH_SEP}{}", root.join("fakebin").display(), system_path());
        let mut entries = Vec::new();
        if git_shim {
            let real = real_git().must("git-shim needs a real git on the test's PATH");
            let shim_dir = root.join("gitbin");
            fs::create_dir_all(&shim_dir).must("create <h>/gitbin");
            link(&bins.join(exe("git-shim")), &shim_dir.join(exe("git")));
            path = format!("{}{PATH_SEP}{path}", shim_dir.display());
            entries.push(("ZOOKEEPR_TEST_REAL_GIT".to_owned(), real.display().to_string()));
            // The roots may sit inside the workspace's own checkout (`target/zk/`): git never looks above them.
            let roots = base.parent().must("the roots' parent");
            entries.push(("GIT_CEILING_DIRECTORIES".to_owned(), roots.display().to_string()));
        }
        entries.insert(0, ("PATH".to_owned(), path));
        if cfg!(unix) {
            entries.push(("TZ".to_owned(), "UTC".to_owned()));
        }
        if virtual_clock {
            entries.push(("ZOOKEEPR_TEST_CLOCK".to_owned(), "virtual".to_owned()));
            let clock = format!("{{\"now_ms\":{VIRTUAL_EPOCH_MS}}}\n");
            fs::write(root.join("test").join("clock.json"), clock).must("write clock.json");
        }
        entries.extend(bootstrap);
        fs::write(root.join("test").join("bootstrap.toml"), render_bootstrap(&entries)).must("write bootstrap.toml");

        let home_str = fake_home.to_str().must("UTF-8").to_owned();
        let mut env = vec![
            ("ZOOKEEPR_HOME".to_owned(), root_str),
            ("PATH".to_owned(), system_path()),
            ("LANG".to_owned(), "C.UTF-8".to_owned()),
        ];
        #[cfg(unix)]
        {
            env.push(("TZ".to_owned(), "UTC".to_owned()));
            env.push(("SHELL".to_owned(), "/bin/bash".to_owned()));
            if let Ok(user) = std::env::var("USER") {
                env.push(("USER".to_owned(), user));
            }
        }
        #[cfg(windows)]
        {
            let sys = system_root();
            let tmp = root.join("tmp").display().to_string();
            env.extend(
                [
                    ("SystemRoot", sys.clone()),
                    ("windir", sys.clone()),
                    ("SystemDrive", sys.get(..2).unwrap_or("C:").to_owned()),
                    ("ComSpec", format!(r"{sys}\System32\cmd.exe")),
                    ("PATHEXT", ".COM;.EXE;.BAT;.CMD".to_owned()),
                    ("USERPROFILE", home_str.clone()),
                    ("APPDATA", format!(r"{home_str}\AppData\Roaming")),
                    ("LOCALAPPDATA", format!(r"{home_str}\AppData\Local")),
                    ("TEMP", tmp.clone()),
                    ("TMP", tmp),
                    ("ZOOKEEPR_ALLOW_ELEVATED", "1".to_owned()),
                ]
                .map(|(k, v)| (k.to_owned(), v)),
            );
            for key in [
                "USERNAME",
                "USERDOMAIN",
                "NUMBER_OF_PROCESSORS",
                "PROCESSOR_ARCHITECTURE",
            ] {
                if let Ok(value) = std::env::var(key) {
                    env.push((key.to_owned(), value));
                }
            }
        }
        env.push(("HOME".to_owned(), home_str));
        let sentinels = fingerprint(&fake_home);
        live().push(base.clone());
        TestHome(Arc::new(Home {
            base,
            root,
            layout,
            env,
            bootstrap: entries,
            sentinels,
            counter: AtomicU32::new(0),
        }))
    }

    /// `<h>`.
    pub fn root(&self) -> &Path {
        &self.0.root
    }

    /// `<roots>/<8 hex>` (equal to `<h>` unless the home is named).
    pub fn base(&self) -> &Path {
        &self.0.base
    }

    /// `<h>/<rel>`.
    pub fn path(&self, rel: &str) -> PathBuf {
        self.0.root.join(rel)
    }

    /// The instance layout, resolved exactly as the product resolves it.
    pub fn layout(&self) -> &Layout {
        &self.0.layout
    }

    pub fn socket(&self) -> &Path {
        &self.0.layout.socket
    }

    pub fn state(&self) -> &Path {
        &self.0.layout.state
    }

    /// The installed `zookeepr` every CLI call and bridge runs.
    pub fn zookeepr(&self) -> PathBuf {
        self.path("install")
            .join(format!("zookeepr{}", std::env::consts::EXE_SUFFIX))
    }

    /// A helper program in `fakebin/` (`name` without the `.exe`).
    #[track_caller]
    pub fn helper(&self, name: &str) -> PathBuf {
        let path = self
            .path("fakebin")
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        assert!(path.is_file(), "{} is missing: run `just e2e-build`", path.display());
        path
    }

    /// The base environment of every process the kit starts for this home (E2E.md §2.12 rule 4).
    pub fn env(&self) -> &[(String, String)] {
        &self.0.env
    }

    /// The bootstrap `[env]` entries an autostarted daemon receives.
    pub fn bootstrap(&self) -> &[(String, String)] {
        &self.0.bootstrap
    }

    /// `program` with a cleared environment set to [`TestHome::env`], run in `<h>`, stdin closed.
    pub fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut cmd = Command::new(program);
        cmd.env_clear()
            .envs(self.0.env.iter().map(|(k, v)| (k, v)))
            .current_dir(&self.0.root)
            .stdin(Stdio::null());
        cmd
    }

    /// A number unique within this home (artefact and scratch file names).
    pub fn next_id(&self) -> u32 {
        self.0.counter.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// The fake HOME's sentinels are exactly as created.
    #[track_caller]
    pub fn assert_sentinels_untouched(&self) {
        assert_eq!(
            fingerprint(&self.path("home")),
            self.0.sentinels,
            "something under the fake HOME {} changed",
            self.path("home").display()
        );
    }

    fn json(&self, name: &str) -> Option<Value> {
        serde_json::from_str(&fs::read_to_string(self.state().join(name)).ok()?).ok()
    }

    /// `<state>/core.json`.
    pub fn core_json(&self) -> Option<Value> {
        self.json("core.json")
    }

    /// `<state>/workspace.json`.
    pub fn workspace_json(&self) -> Option<Value> {
        self.json("workspace.json")
    }

    /// The `git-shim.log` lines, one JSON object per git invocation of a [`InstanceBuilder::git_shim`] daemon. A
    /// last line still being written (a background refresh's git) is not a line yet.
    pub fn git_shim_log(&self) -> Vec<Value> {
        fs::read_to_string(self.path("git-shim.log"))
            .unwrap_or_default()
            .split_inclusive('\n')
            .filter_map(|line| line.strip_suffix('\n'))
            .map(|line| serde_json::from_str(line.trim_end_matches('\r')).must(format!("git-shim.log line {line:?}")))
            .collect()
    }

    /// `<state>/core.log`.
    pub fn core_log(&self) -> String {
        fs::read_to_string(self.0.layout.core_log()).unwrap_or_default()
    }

    /// Whether some process holds `<state>/core.lock` (a daemon runs or is exiting).
    pub fn daemon_lock_held(&self) -> bool {
        let Ok(file) = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(self.0.layout.core_lock())
        else {
            return false;
        };
        matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock))
    }

    /// The `core serve` processes of this home: the ones running an executable under `<h>`.
    pub fn serve_processes(&self) -> Vec<ProcInfo> {
        procs::scan(&self.0.base, false)
            .into_iter()
            .filter(|p| p.why == "exe" && procs::alive(p.pid, p.stat.start) && p.cmdline.ends_with(" core serve"))
            .collect()
    }
}

/// How an [`Instance`] is set up; nothing runs until a CLI call, a `TestApp` or [`Instance::start_daemon_direct`].
#[derive(Default)]
pub struct InstanceBuilder {
    virtual_clock: bool,
    git_shim: bool,
    bootstrap: Vec<(String, String)>,
    home_name: Option<String>,
    test: Option<String>,
    artifacts: Option<PathBuf>,
}

impl InstanceBuilder {
    /// The daemon runs on the virtual clock (E2E.md §2.8), starting at [`VIRTUAL_EPOCH_MS`].
    pub fn virtual_clock(mut self) -> Self {
        self.virtual_clock = true;
        self
    }

    /// The daemon's `git` is `git-shim` (logging to `<h>/git-shim.log`, then running the real git of the test's
    /// `PATH`), first on its `PATH` in `<h>/gitbin`. Its repository discovery stops at the instance roots, so a
    /// directory of the instance is outside every repository unless the test makes one.
    pub fn git_shim(mut self) -> Self {
        self.git_shim = true;
        self
    }

    /// An extra bootstrap entry for the daemon (a daemon-side hook, never the test's ambient environment).
    pub fn bootstrap_env(mut self, key: &str, value: &str) -> Self {
        self.bootstrap.push((key.to_owned(), value.to_owned()));
        self
    }

    /// `<h>` is `<roots>/<8 hex>/<name>` (spaces, non-ASCII: AC-ENV-16, AC-ENV-09).
    pub fn home_name(mut self, name: &str) -> Self {
        self.home_name = Some(name.to_owned());
        self
    }

    /// The test name used for artefacts outside a journey.
    pub fn test_name(mut self, name: &str) -> Self {
        self.test = Some(name.to_owned());
        self
    }

    /// Where artefacts go on failure (a journey sets this).
    pub fn artifacts_to(mut self, dir: PathBuf) -> Self {
        self.artifacts = Some(dir);
        self
    }

    /// Creates `<h>`; starts nothing.
    pub fn build(self) -> Instance {
        procs::init_subreaper();
        let home = TestHome::create(
            self.home_name.as_deref(),
            self.bootstrap,
            self.virtual_clock,
            self.git_shim,
        );
        let test = self
            .test
            .or_else(|| std::thread::current().name().map(str::to_owned))
            .unwrap_or_else(|| "unnamed".to_owned());
        let artifacts = self.artifacts.unwrap_or_else(|| {
            let dir = journey::artifacts_dir(&test, crate::seed(&test));
            dir.join(home.base().file_name().unwrap_or_default())
        });
        journey::record("instance", serde_json::json!({"home": home.root(), "test": test}));
        Instance {
            home,
            artifacts,
            virtual_clock: self.virtual_clock,
        }
    }
}

/// One isolated installation and its cleanup. Derefs to its [`TestHome`].
pub struct Instance {
    home: TestHome,
    artifacts: PathBuf,
    virtual_clock: bool,
}

impl std::ops::Deref for Instance {
    type Target = TestHome;

    fn deref(&self) -> &TestHome {
        &self.home
    }
}

impl Instance {
    pub fn builder() -> InstanceBuilder {
        InstanceBuilder::default()
    }

    pub fn home(&self) -> &TestHome {
        &self.home
    }

    /// The running daemon, from `core status`; panics when none runs.
    #[track_caller]
    pub fn daemon(&self) -> DaemonHandle {
        self.try_daemon()
            .must(format!("no daemon runs for {}", self.root().display()))
    }

    /// The running daemon, if any (`core status` never autostarts).
    pub fn try_daemon(&self) -> Option<DaemonHandle> {
        DaemonHandle::from_status(&self.home)
    }

    /// Runs `zookeepr core serve` directly under the harness, with the bootstrap variables set, and waits until
    /// it serves.
    pub fn start_daemon_direct(&self) -> DaemonHandle {
        DaemonHandle::start_direct(&self.home)
    }

    /// The virtual clock of this instance's daemons.
    #[track_caller]
    pub fn clock(&self) -> Clock {
        assert!(self.virtual_clock, "Instance::clock needs .virtual_clock()");
        Clock::new(&self.home)
    }

    /// An unmanaged CLI call.
    pub fn cli(&self) -> Cli {
        Cli::new(&self.home)
    }

    /// Graceful stop, then the leftovers: waits for them to exit, kills what remains. Returns what was killed.
    fn cleanup(&self) -> Vec<ProcInfo> {
        if self.home.daemon_lock_held() {
            let _ = self.cli().args(["core", "stop"]).deadline(STOP_DEADLINE).try_run();
            let start = Instant::now();
            while self.home.daemon_lock_held() && start.elapsed() < STOP_DEADLINE {
                std::thread::sleep(POLL);
            }
        }
        let tree = procs::one_test_per_process();
        let others: Vec<PathBuf> = live().iter().filter(|b| **b != self.home.0.base).cloned().collect();
        let leftovers = || -> Vec<ProcInfo> {
            procs::reap_orphans();
            procs::scan(&self.home.0.base, tree)
                .into_iter()
                .filter(|p| procs::alive(p.pid, p.stat.start))
                .filter(|p| p.why != "descendant" || !others.iter().any(|o| procs::refers(p.pid, o).is_some()))
                .collect()
        };
        let start = Instant::now();
        let mut left = leftovers();
        while !left.is_empty() && start.elapsed() < STOP_DEADLINE {
            std::thread::sleep(POLL);
            left = leftovers();
        }
        for p in &left {
            procs::kill9(p.pid, p.stat.start);
        }
        let start = Instant::now();
        while !leftovers().is_empty() && start.elapsed() < STOP_DEADLINE {
            std::thread::sleep(POLL);
        }
        left
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        let failing = std::thread::panicking();
        let snapshot = failing.then(|| procs::render(&procs::scan(&self.home.0.base, false)));
        let killed = self.cleanup();
        let leak =
            (!killed.is_empty()).then(|| format!("leaked processes: {}\n{}", killed.len(), procs::render(&killed)));
        for p in &killed {
            journey::record(
                "leak",
                serde_json::json!({"pid": p.pid, "why": p.why, "cmdline": p.cmdline}),
            );
        }
        if failing || leak.is_some() || journey::keep_artifacts() {
            artifacts::collect(&self.home, &self.artifacts, snapshot.as_deref(), leak.as_deref());
        }
        live().retain(|b| *b != self.home.0.base);
        remove_tree(&self.home.0.base);
        if let Some(leak) = leak
            && !failing
        {
            panic!("{leak}artefacts: {}", self.artifacts.display());
        }
    }
}

/// Removes `dir`, first making every directory under it writable (sentinels, mode-000 test dirs; Windows: every
/// read-only file).
pub fn remove_tree(dir: &Path) {
    fn open_up(dir: &Path) {
        let _ = chmod(dir, 0o700);
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                open_up(&entry.path());
            } else if cfg!(windows) {
                let _ = chmod(&entry.path(), 0o600);
            }
        }
    }
    open_up(dir);
    let _ = fs::remove_dir_all(dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_renders_basic_strings() {
        let entries = vec![
            ("PATH".to_owned(), "/tmp/zk/ab/fakebin:/usr/bin".to_owned()),
            ("ZOOKEEPR_TEST_CLOCK".to_owned(), "virtual".to_owned()),
            ("X".to_owned(), "a\"b\\c\nd\te".to_owned()),
        ];
        let text = render_bootstrap(&entries);
        assert!(text.starts_with("# "));
        let body: Vec<&str> = text.lines().skip(1).collect();
        assert_eq!(
            body,
            vec![
                "[env]",
                "PATH = \"/tmp/zk/ab/fakebin:/usr/bin\"",
                "ZOOKEEPR_TEST_CLOCK = \"virtual\"",
                r#"X = "a\"b\\c\nd\te""#,
            ]
        );
        let parsed: toml::Table = text.parse().unwrap();
        assert_eq!(parsed["env"]["X"].as_str(), Some("a\"b\\c\nd\te"));
    }

    #[test]
    fn fingerprint_sees_content_mode_and_names() {
        let dir = std::env::temp_dir().join(format!("zk-fp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a")).unwrap();
        fs::write(dir.join("a/f"), "one").unwrap();
        let first = fingerprint(&dir);
        assert_eq!(fingerprint(&dir), first);
        fs::write(dir.join("a/f"), "two").unwrap();
        let content = fingerprint(&dir);
        assert_ne!(content, first);
        chmod(&dir.join("a/f"), 0o400).unwrap();
        let mode = fingerprint(&dir);
        assert_ne!(mode, content);
        fs::write(dir.join("g"), "").unwrap();
        assert_ne!(fingerprint(&dir), mode);
        remove_tree(&dir);
        assert!(!dir.exists());
    }

    #[test]
    fn roots_prefer_the_target_dir_while_the_socket_fits() {
        let short = Path::new("/w/target");
        assert_eq!(
            socket_len(&short.join("zk"), None),
            "/w/target/zk/12345678/run/core.sock".len()
        );
        assert_eq!(
            socket_len(Path::new("/p"), Some("a b")),
            "/p/12345678/a b/run/core.sock".len()
        );
        assert_eq!(roots_parent(short, None), short.join("zk"));
        assert_eq!(roots_parent(short, Some("zk home/тест-🦒")), short.join("zk"));
        // The limit itself still fits; one byte more falls back to /tmp/zk.
        let room = zookeepr_proto::layout::SOCKET_MAX_BYTES - socket_len(Path::new(""), None) - "/zk".len();
        let exact = PathBuf::from(format!("/{}", "t".repeat(room - 1)));
        assert_eq!(roots_parent(&exact, None), exact.join("zk"));
        let over = PathBuf::from(format!("/{}", "t".repeat(room)));
        assert_eq!(roots_parent(&over, None), PathBuf::from(TMP_ROOTS));
    }

    #[test]
    fn abandoned_roots_are_pruned_live_ones_kept() {
        let parent = std::env::temp_dir().join(format!("zk-prune-{}", std::process::id()));
        let _ = fs::remove_dir_all(&parent);
        let me = std::process::id();
        let start = procs::start_time(me).unwrap();
        let root = |name: &str, owner: Option<String>| {
            let dir = parent.join(name);
            fs::create_dir_all(dir.join("home/.claude")).unwrap();
            chmod(&dir.join("home/.claude"), 0o555).unwrap();
            if let Some(owner) = owner {
                fs::write(dir.join(OWNER), owner).unwrap();
            }
            dir
        };
        let live = root("live", Some(format!("{me} {start}\n")));
        let dead = root("dead", Some(format!("{me} {}\n", start + 1)));
        let half_written = root("half", Some(String::new()));
        let fresh = root("fresh", None);
        prune_abandoned(&parent);
        assert!(
            live.exists() && fresh.exists() && half_written.exists(),
            "a live owner, or a root being created, is kept"
        );
        assert!(!dead.exists(), "an owner that is gone is pruned");
        assert_eq!(parse_owner("12 345\n"), Some((12, 345)));
        assert_eq!(parse_owner("12"), None);
        assert_eq!(parse_owner("x 1"), None);
        remove_tree(&parent);
    }

    #[test]
    fn remove_tree_opens_locked_dirs() {
        let dir = std::env::temp_dir().join(format!("zk-rm-{}", std::process::id()));
        fs::create_dir_all(dir.join("locked/inner")).unwrap();
        fs::write(dir.join("locked/ro"), "x").unwrap();
        chmod(&dir.join("locked/ro"), 0o444).unwrap();
        chmod(&dir.join("locked/inner"), 0o000).unwrap();
        chmod(&dir.join("locked"), 0o555).unwrap();
        remove_tree(&dir);
        assert!(!dir.exists());
    }
}
