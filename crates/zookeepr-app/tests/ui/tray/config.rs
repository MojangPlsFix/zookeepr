//! A real `config.toml` on disk under the running app (AC-CONFIG-03, 04, 08): what a core gets from a file that is
//! broken at the start, saves that apply while the window has focus, and a change on the settings page.

use std::path::Path;

use super::*;

/// What the core's `core.json` holds of the last `core.settings`.
fn lines(home: &Home) -> Option<u64> {
    home.core_json()["settings"]["scrollback"]["lines"].as_u64()
}

/// AC-CONFIG-03: a file that cannot be used at the app's start sends the core nothing: it keeps the settings of the
/// last app. Fixed, the file applies.
#[test]
fn ac_config_03_a_broken_file_at_start_leaves_the_core_its_settings() {
    let mut home = Home::new();
    let paths = home.config_paths();
    std::fs::create_dir_all(paths.file().parent().expect("config dir")).expect("config dir");
    std::fs::write(
        paths.file(),
        "[terminal]\nscrollback_lines = 1000\n[resume]\nharness_hooks = false\n",
    )
    .expect("write");
    let mut t = Tray::start(&home, true, TrayHost::Present);
    t.connected(&mut home);
    t.wait("the first app's settings", |_| lines(&home) == Some(1000));
    t.tray(TrayCommand::Quit);
    drop(t);

    std::fs::write(paths.file(), "[terminal\nscrollback_lines = 2000\n").expect("break it");
    let mut t = Tray::start(&home, true, TrayHost::Present);
    t.connected(&mut home);
    // The list comes after the settings would have.
    t.wait("the first lists", |t| t.read(|r, _| r.listed()));
    let settings = &home.core_json()["settings"];
    assert_eq!(settings["scrollback"]["lines"], 1000, "{settings}");
    assert_eq!(settings["resume"]["harness_hooks"], false, "{settings}");

    std::fs::write(paths.file(), "[terminal]\nscrollback_lines = 3000\n").expect("fix it");
    t.focus();
    t.wait("the fixed file's settings", |_| lines(&home) == Some(3000));
    assert_eq!(home.core_json()["settings"]["resume"]["harness_hooks"], true);
}

/// AC-CONFIG-08: what the settings page changes is in the file and with the core, like an edit by hand; so is an edit by
/// hand that only shows when the page's own cannot be saved.
#[test]
fn ac_config_08_a_change_on_the_page_reaches_the_core() {
    use zookeepr_app::ui::settings::SettingsEvent;
    let mut home = Home::new();
    let mut t = Tray::start(&home, true, TrayHost::Present);
    t.connected(&mut home);
    t.tray(TrayCommand::Open);
    t.wait("the window", |t| t.window().is_some());
    t.wait("the connect push", |_| lines(&home) == Some(10_000));
    t.run_action("settings.open");
    let page = t.read(|r, _| r.settings().cloned()).expect("the page");
    let set = |t: &mut Tray, lines: i64| {
        t.cx.update(|cx| {
            page.update(cx, |_, cx| {
                cx.emit(SettingsEvent::Set {
                    path: "terminal.scrollback_lines".to_owned(),
                    value: Some(lines.into()),
                })
            })
        })
    };
    set(&mut t, 2000);
    t.wait("the page's setting", |_| lines(&home) == Some(2000));
    let text = std::fs::read_to_string(home.config_paths().file()).expect("read");
    assert_eq!(
        text,
        zookeepr_app::vm::config::TEMPLATE.replace("#scrollback_lines = 10000", "scrollback_lines = 2000")
    );

    // The settle time of the folder's watch does not pass here: only the page's own look can find the edit.
    let by_hand = "terminal = { scrollback_lines = 3000 }\n";
    std::fs::write(home.config_paths().file(), by_hand).expect("write");
    let path = home.config_paths().file().to_path_buf();
    let read_only = |on: bool| {
        let mut permissions = std::fs::metadata(&path).expect("stat").permissions();
        // Back on for the removal of the home on Windows.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(on);
        std::fs::set_permissions(&path, permissions).expect("chmod");
    };
    read_only(true);
    set(&mut t, 4000);
    t.wait("the setting by hand", |_| lines(&home) == Some(3000));
    read_only(false);
    assert_eq!(std::fs::read_to_string(&path).expect("read"), by_hand);
}

/// AC-RAIL-24: after a failed check the window's focus asks again, and nothing else does: a save in the config folder
/// is no focus.
#[test]
fn ac_rail_24_only_a_focus_repeats_a_failed_update_check() {
    use zookeepr_app::ui::root::UpdateJobs;
    use zookeepr_app::vm::update::{RETRY_MS, Unanswered};
    let mut home = Home::new();
    let file = home.config_paths().file().to_path_buf();
    let mut t = Tray::start(&home, true, TrayHost::Present);
    t.connected(&mut home);
    t.tray(TrayCommand::Open);
    t.wait("the window", |t| t.window().is_some());
    let checks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = checks.clone();
    let jobs = UpdateJobs {
        check: Arc::new(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            Err(Unanswered {
                why: zookeepr_proto::release::CheckFailure::Unreachable,
                detail: "offline".into(),
            })
        }),
        fetch: Arc::new(|_| Err("not in this test".into())),
        install: Arc::new(|()| Err("not in this test".into())),
    };
    let running = zookeepr_proto::release::Version::parse("0.1.0-alpha.3").expect("a version");
    let root = t.root();
    t.cx.update(|cx| root.update(cx, |r, cx| r.start_updates(running, true, None, jobs, cx)));
    // Due at some time: the check under way is over.
    let failed = |t: &mut Tray| t.read(|r, _| r.updates().is_some_and(|u| u.due(u64::MAX)));
    t.wait("the failed check", failed);
    t.cx.advance_clock(Duration::from_millis(RETRY_MS));
    std::fs::write(&file, "[terminal]\nscrollback_lines = 2000\n").expect("write");
    t.wait("the save", |t| {
        t.cx.advance_clock(zookeepr_app::ui::config_watch::SETTLE);
        lines(&home) == Some(2000)
    });
    assert!(
        failed(&mut t) && checks.load(Ordering::SeqCst) == 1,
        "a save asked again"
    );
    t.focus();
    t.wait("the focus's check", |_| checks.load(Ordering::SeqCst) == 2);
}

/// A `config.toml` that sets `lines`, as long as no other of a test. The app tells two states of the file apart by
/// time and size, and the kernel's file times tick every few ms: two saves of a test can fall into one tick.
fn with_lines(lines: usize) -> String {
    format!("[terminal]\nscrollback_lines = {lines}\n{}\n", "#".repeat(lines / 1000))
}

/// Saves as an editor does that writes a new file beside `path` and renames it over.
fn save_by_rename(path: &Path, text: &str) {
    let new = path.with_file_name(".config.toml.swp");
    std::fs::write(&new, text).expect("write beside");
    std::fs::rename(&new, path).expect("rename over");
}

/// AC-CONFIG-04: with the window open and no focus change, a save reaches the core: by rename, in two halves (the
/// first of them no TOML), and behind a link. Closed, the window's watch is gone.
#[test]
fn ac_config_04_a_save_applies_without_a_focus_change() {
    let mut home = Home::new();
    let paths = home.config_paths();
    let file = paths.file().to_path_buf();
    std::fs::create_dir_all(file.parent().expect("config dir")).expect("config dir");
    std::fs::write(&file, with_lines(1000)).expect("write");
    let mut t = Tray::start(&home, true, TrayHost::Present);
    t.connected(&mut home);
    t.tray(TrayCommand::Open);
    t.wait("the window", |t| t.window().is_some());
    t.wait("the connect push", |_| lines(&home) == Some(1000));
    // The clock moves while the test waits, as it does for a user: the folder's rest is over.
    let applied = |t: &mut Tray, home: &Home, want: u64| {
        t.wait(&format!("{want} lines"), |t| {
            t.cx.advance_clock(zookeepr_app::ui::config_watch::SETTLE);
            lines(home) == Some(want)
        });
    };

    save_by_rename(&file, &with_lines(2000));
    applied(&mut t, &home, 2000);

    // Half a file: it must not count, whatever it says.
    std::fs::write(&file, "[terminal]\nscrollback_lines = 9000\n[resu").expect("first half");
    t.cx.run_until_parked();
    std::fs::write(&file, "[terminal]\nscrollback_lines = 3000\n[resume]\nenabled = true\n").expect("whole");
    applied(&mut t, &home, 3000);
    assert_eq!(t.read(|r, cx| r.config_problem(cx)), None);

    // A broken file shows while the window has focus, and the message goes with the fix.
    save_by_rename(&file, "[terminal\n");
    t.wait("the banner", |t| {
        t.cx.advance_clock(zookeepr_app::ui::config_watch::SETTLE);
        t.read(|r, cx| r.config_problem(cx))
            .is_some_and(|p| p.starts_with("config.toml, line 1: "))
    });
    save_by_rename(&file, &with_lines(4000));
    applied(&mut t, &home, 4000);
    assert_eq!(t.read(|r, cx| r.config_problem(cx)), None);

    #[cfg(unix)]
    {
        // The file becomes a link into another folder, whose saves count from then on.
        let dotfiles = home.root.join("dotfiles");
        std::fs::create_dir_all(&dotfiles).expect("folder");
        let real = dotfiles.join("zk.toml");
        std::fs::write(&real, with_lines(5000)).expect("write");
        std::fs::remove_file(&file).expect("remove");
        std::os::unix::fs::symlink(&real, &file).expect("link");
        applied(&mut t, &home, 5000);
        save_by_rename(&real, &with_lines(6000));
        applied(&mut t, &home, 6000);
    }

    t.close_window();
    save_by_rename(&file, &with_lines(7000));
    for _ in 0..20 {
        t.cx.advance_clock(zookeepr_app::ui::config_watch::SETTLE);
        t.cx.run_until_parked();
        std::thread::sleep(POLL);
    }
    assert_ne!(lines(&home), Some(7000), "tray-only nothing is watched");
    t.tray(TrayCommand::Open);
    t.wait("the window again", |t| t.window().is_some());
    applied(&mut t, &home, 7000);
}
