//! Building a [`TestHome`]: the `<h>` tree, its fake `HOME` with sentinels, the install dir of linked binaries,
//! `fakebin/`, the bootstrap and the base environment.

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU32;

use zookeepr_proto::layout::{DirFacts, Env, Facts, Inputs, Platform, resolve};

#[cfg(windows)]
use super::pwsh;
use super::{HELPERS, Home, SENTINELS, TestHome, boot, chmod, home_fingerprint, live, render_bootstrap, unique_base};
use crate::clock::VIRTUAL_EPOCH_MS;
use crate::{Must, bin_dir};

impl TestHome {
    pub(super) fn create(
        name: Option<&str>,
        bootstrap: Vec<(String, String)>,
        virtual_clock: bool,
        git_shim: bool,
        without_git: bool,
        boot_id: Option<&str>,
    ) -> TestHome {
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
        // The user's shell is not the program under test: a bash tab (the default shell of a user whose passwd
        // shell is bash, as in CI) would save `~/.bash_history` into the fingerprinted HOME when a stop or restart
        // hangs it up. zsh without HISTFILE writes none; fish's history is under the read-only `.local`.
        fs::write(fake_home.join(".bashrc"), "PS1='$ '\nunset HISTFILE\n").must("write .bashrc");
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
        // The musl core of `just e2e-build-wsl`, which the app deploys into a distro (`<exe dir>/linux/zookeepr`).
        #[cfg(windows)]
        if bins.join("linux").join("zookeepr").is_file() {
            fs::create_dir_all(root.join("install").join("linux")).must("create <h>/install/linux");
            link(
                &bins.join("linux").join("zookeepr"),
                &root.join("install").join("linux").join("zookeepr"),
            );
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
        if without_git {
            let dir = root.join("gitbin");
            fs::create_dir_all(&dir).must("create <h>/gitbin");
            // Of the system only the shell, which the refresh of a git project runs; on Windows `system_path` has no git.
            #[cfg(unix)]
            std::os::unix::fs::symlink("/bin/sh", dir.join("sh")).must("link sh");
            let system = if cfg!(unix) {
                String::new()
            } else {
                format!("{PATH_SEP}{}", system_path())
            };
            let real = real_git().must("a real git on the test's PATH");
            entries.push(("ZOOKEEPR_TEST_REAL_GIT".to_owned(), real.display().to_string()));
            path = format!("{}{PATH_SEP}{}{system}", dir.display(), root.join("fakebin").display());
            let roots = base.parent().must("the roots' parent");
            entries.push(("GIT_CEILING_DIRECTORIES".to_owned(), roots.display().to_string()));
        }
        // The core runs the git of the login shell, whose `PATH` begins with the system's own.
        if git_shim || without_git {
            let rest = if without_git { "" } else { ":$PATH" };
            let line = format!("PATH='{path}'{rest}\nexport PATH\n");
            let rc = fake_home.join(".bashrc");
            let text = fs::read_to_string(&rc).must("read .bashrc");
            fs::write(rc, line + &text).must("write .bashrc");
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
        if let Some(id) = boot_id {
            let start = if virtual_clock {
                VIRTUAL_EPOCH_MS
            } else {
                boot::wall_ms()
            };
            let booted = start - u64::try_from(boot::FIRST_BOOT_AGO.as_millis()).must("ms");
            let file = root.join(boot::BOOT_ID_FILE);
            fs::write(&file, boot::boot_record(id, booted)).must("write the boot file");
            entries.push((boot::BOOT_ID_HOOK.to_owned(), file.display().to_string()));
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
            // As `TEMP` on Windows: what a process writes there stays with the instance.
            env.push(("TMPDIR".to_owned(), root.join("tmp").display().to_string()));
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
                    ("HOMEDRIVE", home_str.get(..2).unwrap_or("C:").to_owned()),
                    ("HOMEPATH", home_str.get(2..).unwrap_or_default().to_owned()),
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
        let sentinels = home_fingerprint(&fake_home);
        live().push(base.clone());
        TestHome(Arc::new(Home {
            base,
            root,
            layout,
            env,
            bootstrap: entries,
            sentinels,
            counter: AtomicU32::new(0),
            project: std::sync::OnceLock::new(),
        }))
    }
}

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

/// What the instance root's layout is resolved for.
#[cfg(unix)]
const PLATFORM: Platform = Platform::Linux;
#[cfg(windows)]
const PLATFORM: Platform = Platform::Windows;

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
