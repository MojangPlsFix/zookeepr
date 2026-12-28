//! The UI test harness of `docs/ui/TEST-PLAN.md` §2: scenarios, the headless renderer, element ids, and the
//! probe/scan/layout/golden/a11y/perf/report methods of §3.

pub mod a11y;
pub mod config;
pub mod contrast;
pub mod fake_core;
pub mod fixture_data;
pub mod fonts;
pub mod git_fixture;
pub mod golden;
pub mod ids;
pub mod input;
pub mod logger;
pub mod mockups;
pub mod perf;
pub mod probe;
pub mod render;
pub mod report;
pub mod scan;
pub mod scenario;
pub mod scenes;
pub mod spec;
pub mod text;
pub mod usage_fixture;

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub use render::Backend;
pub use report::case;
pub use scenario::Scenario;
pub use spec::Spec;

/// The repository root (two levels above this crate).
pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The cargo target directory of this build (`CARGO_TARGET_TMPDIR` is `<target>/tmp`).
pub fn target_dir() -> PathBuf {
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    tmp.parent().map(PathBuf::from).unwrap_or(tmp)
}

/// A program the suite runs (`zookeepr`, `zk-emit`): `$ZOOKEEPR_TEST_BIN_DIR/<name>`, else the one cargo built next
/// to this test. `just ui-test` builds both first.
pub fn test_bin(name: &str) -> PathBuf {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let path = match std::env::var_os("ZOOKEEPR_TEST_BIN_DIR") {
        Some(dir) => PathBuf::from(dir).join(file),
        None => {
            let profile = if cfg!(debug_assertions) { "debug" } else { "release" };
            target_dir().join(profile).join(file)
        }
    };
    assert!(
        path.is_file(),
        "{} is missing: run `just ui-test`, which builds it (or set ZOOKEEPR_TEST_BIN_DIR)",
        path.display()
    );
    path
}

/// The `zookeepr` binary under test. On Unix it lies beside the homes in a folder named after its build, as an installed one
/// does: every core then starts from a second name for it and not from a copy of 20 MB that it reads, writes and syncs.
pub fn zookeepr_bin() -> PathBuf {
    static NAMED: LazyLock<PathBuf> = LazyLock::new(|| {
        let bin = test_bin("zookeepr");
        if cfg!(windows) {
            return bin;
        }
        let said = std::process::Command::new(&bin).arg("--version").output();
        let said = said.unwrap_or_else(|e| panic!("{}: {e}", bin.display()));
        let build = String::from_utf8_lossy(&said.stdout).trim().replace("zookeepr ", "");
        let dir = test_home().join(build.replace('+', "-"));
        let named = dir.join("zookeepr");
        std::fs::create_dir(&dir).unwrap_or_else(|e| panic!("create {}: {e}", dir.display()));
        // By another process, as [`script`].
        let copied = std::process::Command::new("cp").args([&bin, &named]).status();
        assert!(copied.is_ok_and(|status| status.success()), "copy {}", bin.display());
        named
    });
    NAMED.clone()
}

/// The program `path` with `text`, for a test that starts it. Another process writes it: a file this one has open for
/// writing goes on to every program another case starts at that moment, and Linux starts no file that is open so (`Text file
/// busy`).
#[cfg(unix)]
pub fn script(path: &Path, text: &str) {
    use std::io::Write as _;
    let mut shell = std::process::Command::new("/bin/sh")
        .args(["-c", r#"cat >"$0" && chmod 755 "$0""#])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
    let written = shell.stdin.take().map(|mut stdin| stdin.write_all(text.as_bytes()));
    let ended = shell.wait();
    assert!(
        written.is_some_and(|written| written.is_ok()) && ended.is_ok_and(|status| status.success()),
        "write {}",
        path.display()
    );
}

/// A new home for a real core: one of the testkit's instance roots, owned by this process. The first call prunes
/// the roots of test processes that died before cleaning up, with whatever still runs there. They lie under `/tmp/zk`
/// (`C:\zkt`): outside this checkout, where a plain folder would resolve to the workspace's own repository, and mostly
/// in memory, where the many synced writes of a core cost nothing.
pub fn test_home() -> PathBuf {
    zookeepr_testkit::instance::unique_base_in(std::path::Path::new(zookeepr_testkit::instance::TMP_ROOTS))
}

/// Removes a home after its cores were killed: on Windows a killed core still holds its files for a moment, so
/// the removal is retried for a few seconds (whatever stays is pruned by the next run).
pub fn remove_home(home: &Path) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        zookeepr_testkit::instance::remove_tree(home);
        if !home.exists() || std::time::Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// The whole environment of a real core under `home` (its `ZOOKEEPR_HOME`) with the fake user home `user_home`:
/// nothing of the developer's environment leaks in. On Linux the core starts detached with `setsid` (no systemd
/// user manager); on Windows it gets what a Windows process needs, the fake home as its profile, and `git`'s
/// directory (git projects).
pub fn core_env(home: &Path, user_home: &Path) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> =
        vec![("ZOOKEEPR_HOME".into(), home.into()), ("HOME".into(), user_home.into())];
    #[cfg(unix)]
    env.extend([
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("SHELL".into(), "/bin/sh".into()),
        ("TERM".into(), "xterm-256color".into()),
    ]);
    #[cfg(windows)]
    {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
        let tmp = home.join("tmp");
        std::fs::create_dir_all(&tmp).unwrap_or_else(|e| panic!("create {}: {e}", tmp.display()));
        let mut path = vec![
            PathBuf::from(format!(r"{root}\System32")),
            PathBuf::from(&root),
            PathBuf::from(format!(r"{root}\System32\Wbem")),
            PathBuf::from(format!(r"{root}\System32\WindowsPowerShell\v1.0")),
        ];
        let git =
            std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).find(|dir| dir.join("git.exe").is_file()));
        path.extend(git);
        let path = std::env::join_paths(path).unwrap_or_else(|e| panic!("core PATH: {e}"));
        env.extend([
            ("PATH".into(), path),
            ("SystemRoot".into(), root.clone().into()),
            ("windir".into(), root.clone().into()),
            ("SystemDrive".into(), root.get(..2).unwrap_or("C:").into()),
            ("ComSpec".into(), format!(r"{root}\System32\cmd.exe").into()),
            ("PATHEXT".into(), ".COM;.EXE;.BAT;.CMD".into()),
            ("USERPROFILE".into(), user_home.into()),
            (
                "HOMEDRIVE".into(),
                user_home.to_string_lossy().get(..2).unwrap_or("C:").into(),
            ),
            (
                "HOMEPATH".into(),
                user_home.to_string_lossy().get(2..).unwrap_or_default().into(),
            ),
            ("APPDATA".into(), user_home.join(r"AppData\Roaming").into()),
            ("LOCALAPPDATA".into(), user_home.join(r"AppData\Local").into()),
            ("TEMP".into(), tmp.clone().into()),
            ("TMP".into(), tmp.into()),
            // An elevated developer shell is not the case the suite tests.
            ("ZOOKEEPR_ALLOW_ELEVATED".into(), "1".into()),
            // Nor is what the suite was started from: a kill-on-close job puts a banner above the terminal.
            ("ZOOKEEPR_TEST_OUTER_JOB".into(), "none".into()),
        ]);
        for key in [
            "USERNAME",
            "USERDOMAIN",
            "NUMBER_OF_PROCESSORS",
            "PROCESSOR_ARCHITECTURE",
        ] {
            env.extend(std::env::var_os(key).map(|v| (key.into(), v)));
        }
    }
    env
}

/// `env` with `<home>/fakebin`, where [`fake_harnesses`] puts them, first on its `PATH`.
pub fn with_fakebin(mut env: Vec<(OsString, OsString)>, home: &Path) -> Vec<(OsString, OsString)> {
    if let Some((_, path)) = env.iter_mut().find(|(key, _)| key == "PATH") {
        let dirs = std::iter::once(home.join("fakebin")).chain(std::env::split_paths(path).collect::<Vec<_>>());
        *path = std::env::join_paths(dirs).unwrap_or_else(|e| panic!("core PATH: {e}"));
    }
    env
}

/// Installs the testkit's fake harness as each of `names` into `<home>/fakebin`, before the core starts: it finds
/// them on its `PATH` ([`with_fakebin`]), on Unix the login shell's, whose `.profile` in `user_home` puts it first.
pub fn fake_harnesses(home: &Path, user_home: &Path, names: &[&str]) -> zookeepr_testkit::FakeHarness {
    #[cfg(unix)]
    std::fs::write(
        user_home.join(".profile"),
        format!("PATH=\"{}:$PATH\"\nexport PATH\n", home.join("fakebin").display()),
    )
    .unwrap_or_else(|e| panic!("write .profile: {e}"));
    #[cfg(not(unix))]
    let _ = user_home;
    zookeepr_testkit::FakeHarness::install_at(home, &test_bin("zk-fake-harness"), names)
}

/// Kills process `pid` (and, on Windows, its tree) by id, never by pattern; a process already gone is fine.
pub fn kill_pid(pid: u32) {
    #[cfg(windows)]
    zookeepr_testkit::procs::kill_tree(pid);
    #[cfg(not(windows))]
    let _ = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// `tests/ui/` of this crate.
pub fn ui_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/ui")
}

/// Golden platform directory name (TEST-PLAN §2.1 `golden/<platform>/`).
pub fn platform() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

/// A `ZOOKEEPR_TEST_UI_*` variable, unset or empty as `None`.
pub fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}
