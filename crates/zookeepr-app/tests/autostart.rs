//! Start at login on the real filesystem (M1.U24, D12): `app.start_at_login` writes and removes the XDG autostart
//! entry under a temp `HOME` (AC-PKG-18, AC-TRAY-24), and an isolated `ZOOKEEPR_HOME` registers only under
//! `<h>/autostart/`, never in the (fake) real home (AC-PKG-19). The decisions are unit-tested in
//! `vm/autostart.rs`; this drives them through the app's own store, [`LoginStore`].

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use zookeepr_app::ui::window::LoginStore;
use zookeepr_app::vm::autostart::{self, Facts, Location, MARKER, Os, Step};

const EXE: &str = "/opt/zookeepr/zookeepr-app";

/// A temp directory, removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "zkautostart-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every file under `dir` with its contents, sorted.
fn fingerprint(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push((path.clone(), std::fs::read(&path).unwrap_or_default()));
            }
        }
    }
    out.sort();
    out
}

/// AC-PKG-18, AC-TRAY-24: on writes `~/.config/autostart/zookeepr.desktop` launching `--background`; off deletes
/// it; a user's own file there is left alone.
#[test]
fn toggle_creates_and_removes_file() {
    let home = Temp::new();
    let at = autostart::location(
        Os::Linux,
        &Facts {
            home: Some(&home.0),
            ..Facts::default()
        },
    )
    .expect("location");
    let file = home.0.join(".config/autostart/zookeepr.desktop");
    assert_eq!(at, Location::File(file.clone()));

    let step = autostart::reconcile(&mut LoginStore, Os::Linux, &at, true, EXE).expect("on");
    assert_eq!(step, Step::Write);
    let text = std::fs::read_to_string(&file).expect("desktop file");
    assert!(text.lines().any(|l| l == format!("Exec={EXE} --background")), "{text}");
    assert!(text.lines().any(|l| l == MARKER));
    assert_eq!(
        autostart::reconcile(&mut LoginStore, Os::Linux, &at, true, EXE).expect("again"),
        Step::Keep
    );

    assert_eq!(
        autostart::reconcile(&mut LoginStore, Os::Linux, &at, false, EXE).expect("off"),
        Step::Remove
    );
    assert!(!file.exists());
    assert_eq!(
        autostart::reconcile(&mut LoginStore, Os::Linux, &at, false, EXE).expect("off"),
        Step::Keep
    );

    std::fs::write(&file, "[Desktop Entry]\nExec=mine\n").expect("user file");
    for want in [true, false] {
        assert_eq!(
            autostart::reconcile(&mut LoginStore, Os::Linux, &at, want, EXE).expect("own"),
            Step::Foreign
        );
    }
    assert_eq!(
        std::fs::read_to_string(&file).expect("kept"),
        "[Desktop Entry]\nExec=mine\n"
    );
}

/// The re-executed half: this process's own config is loaded and followed, as the app does at its start.
#[test]
fn child_follows_config() {
    if std::env::var_os("ZK_FOLLOW_CHILD").is_none() {
        // not-a-skip: this is the re-executed child's half
        return;
    }
    zookeepr_app::ui::window::AppConfig::load(Vec::new()).follow();
}

/// AC-CONFIG-03: a `config.toml` that cannot be used at the app's start leaves the login registration as it is; the
/// defaults standing in for it would take the user's registration away. A usable one is followed.
#[test]
fn a_broken_config_leaves_start_at_login_alone() {
    let h = Temp::new();
    std::fs::create_dir_all(h.0.join("config")).expect("config dir");
    let start = |config: &str| {
        std::fs::write(h.0.join("config/config.toml"), config).expect("config.toml");
        let out = std::process::Command::new(std::env::current_exe().expect("exe"))
            .args(["--exact", "child_follows_config"])
            .env("ZK_FOLLOW_CHILD", "1")
            .env("ZOOKEEPR_HOME", &h.0)
            .env("HOME", &h.0)
            .output()
            .expect("child");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        fingerprint(&h.0.join("autostart")).len()
    };
    assert_eq!(start("[app\nstart_at_login = false\n"), 0, "nothing registered");
    assert_eq!(start("[app]\nstart_at_login = true\n"), 1);
    assert_eq!(start("[app\n"), 1, "nothing removed");
    assert_eq!(start("[app]\nstart_at_login = false\n"), 0);
}

/// AC-PKG-19: with `ZOOKEEPR_HOME=<h>`, toggling registers only under `<h>/autostart/`; the real home's
/// `~/.config/autostart` (here a fake one with a user entry) is unchanged.
#[test]
fn isolated_home_never_registers_real_autostart() {
    let h = Temp::new();
    let real = Temp::new();
    let real_autostart = real.0.join(".config/autostart");
    std::fs::create_dir_all(&real_autostart).expect("real autostart");
    std::fs::write(real_autostart.join("other.desktop"), "[Desktop Entry]\n").expect("other entry");
    let before = fingerprint(&real.0);
    for os in [Os::Linux, Os::Windows] {
        let at = autostart::location(
            os,
            &Facts {
                zookeepr_home: Some(&h.0),
                xdg_config_home: None,
                home: Some(&real.0),
            },
        )
        .expect("location");
        let Location::File(file) = &at else {
            panic!("{os:?}: isolated registration must be a file, got {at:?}")
        };
        assert!(file.starts_with(h.0.join("autostart")), "{file:?}");
        for want in [true, false, true, false] {
            autostart::reconcile(&mut LoginStore, os, &at, want, EXE).expect("toggle");
            assert_eq!(file.exists(), want, "{os:?} want {want}");
        }
    }
    assert_eq!(fingerprint(&real.0), before);
}
