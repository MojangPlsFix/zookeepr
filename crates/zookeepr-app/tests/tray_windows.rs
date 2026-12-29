//! Windows close-to-tray on the real platform (M1.U23, D12, D13): the release-shaped `zookeepr-app.exe` (GUI
//! subsystem) under a temp `ZOOKEEPR_HOME` opens its window and its `Shell_NotifyIconW` icon; closing the window
//! (its close button's `WM_CLOSE`) leaves the process running with the icon shown; a click on the icon (Open)
//! shows the window again. AC-TRAY-01, AC-TRAY-03 (Open), AC-CORE-40 (a, b).
//!
//! Skipped (with a note) in a session without a taskbar. The tray window lookup and the icon click are the only
//! syscalls here, test-only like the testkit's `sys_windows`.

#![cfg(windows)]
#![allow(unsafe_code)]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::Shell::{NIN_SELECT, NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_APP,
};
use zookeepr_testkit::sys_windows::{close_windows, top_windows};

/// GPUI's top-level window class.
const WINDOW_CLASS: &str = "Zed::Window";
/// The hidden window that owns the icon (`tray_sys/windows.rs`).
const TRAY_CLASS: &str = "zookeepr-tray";
/// The icon's callback message and id (`tray_sys/windows.rs`).
const WM_TRAY: u32 = WM_APP + 1;
const ICON_ID: u32 = 1;
const PATIENCE: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(10);
/// How long a quit on close would take at most: the close and any quit run in the same message.
const ALIVE_FOR: Duration = Duration::from_millis(300);

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// The app's tray window, by class and owning process.
fn tray_window(pid: u32) -> Option<HWND> {
    let class = wide(TRAY_CLASS);
    let mut after: HWND = std::ptr::null_mut();
    loop {
        // SAFETY: a NUL-terminated class name; `after` is null or a window this loop got from the same call.
        after = unsafe { FindWindowExW(std::ptr::null_mut(), after, class.as_ptr(), std::ptr::null()) };
        if after.is_null() {
            return None;
        }
        let mut owner = 0u32;
        // SAFETY: a window handle from FindWindowExW and a writable pid word.
        unsafe { GetWindowThreadProcessId(after, &raw mut owner) };
        if owner == pid {
            return Some(after);
        }
    }
}

/// Whether the notification area shows the icon of `tray`.
fn icon_shown(tray: HWND) -> bool {
    let id = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: tray,
        uID: ICON_ID,
        guidItem: windows_sys::core::GUID::from_u128(0),
    };
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: a fully initialised identifier and a writable rectangle.
    unsafe { Shell_NotifyIconGetRect(&id, &mut rect) == 0 }
}

/// A left click on the icon as Explorer reports it to a `NOTIFYICON_VERSION_4` icon: `NIN_SELECT`.
fn click_icon(tray: HWND) {
    // SAFETY: posting the icon's callback message to its window.
    let posted = unsafe { PostMessageW(tray, WM_TRAY, 0, NIN_SELECT as isize) };
    assert_ne!(posted, 0, "post NIN_SELECT");
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < PATIENCE, "timed out waiting for {what}");
        std::thread::sleep(POLL);
    }
}

/// The app, killed on drop with its temp home removed.
struct App {
    child: Child,
    home: PathBuf,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Its core outlives it, by design.
        for left in zookeepr_testkit::procs::scan(&self.home, false) {
            zookeepr_testkit::procs::kill_tree(left.pid);
        }
        zookeepr_testkit::remove::remove_left(&self.home);
    }
}

#[test]
fn close_keeps_the_app_in_the_tray_and_open_restores_it() {
    let taskbar = wide("Shell_TrayWnd");
    // SAFETY: a NUL-terminated class name.
    if unsafe { FindWindowW(taskbar.as_ptr(), std::ptr::null()) }.is_null() {
        return zookeepr_testkit::skip_without("taskbar", "no taskbar in this session");
    }
    let home = std::env::temp_dir().join(format!("zktraywin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("home");
    let child = zookeepr_testkit::outside_terminal(&mut Command::new(env!("CARGO_BIN_EXE_zookeepr-app")))
        .env("ZOOKEEPR_HOME", &home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("zookeepr-app");
    let mut app = App { child, home };
    let pid = app.child.id();

    wait("the window", || !top_windows(pid, WINDOW_CLASS).is_empty());
    wait("the tray icon", || tray_window(pid).is_some_and(icon_shown));

    // Close: the window goes, the process and its icon stay.
    assert_eq!(close_windows(pid, WINDOW_CLASS), 1);
    wait("the window to close", || top_windows(pid, WINDOW_CLASS).is_empty());
    let start = Instant::now();
    while start.elapsed() < ALIVE_FOR {
        assert!(
            app.child.try_wait().expect("try_wait").is_none(),
            "the app quit when its window closed"
        );
        std::thread::sleep(POLL);
    }
    let tray = tray_window(pid).expect("the tray window outlives the main window");
    assert!(icon_shown(tray), "the icon stays while tray-only");

    // Open (a click on the icon) shows the window again.
    click_icon(tray);
    wait("the window reopened by Open", || {
        top_windows(pid, WINDOW_CLASS).len() == 1
    });
    assert!(app.child.try_wait().expect("try_wait").is_none());
}
