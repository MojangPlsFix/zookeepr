//! The desktop the tests run on (`ci/win-desktop.ps1`: one nobody sees), test-only syscalls as in `tray_windows.rs`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GWL_EXSTYLE, GWL_STYLE, GetGUIThreadInfo, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId,
    HTCLIENT, IsWindow, MA_NOACTIVATE, PostMessageW, SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WS_CAPTION, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_THICKFRAME,
};
use zookeepr_app::vm::display::Display;
use zookeepr_testkit::sys_windows::top_windows;

use crate::Rect;

/// `WM_MOUSELEAVE`, which windows-sys has among the controls.
const WM_MOUSELEAVE: u32 = 0x02A3;
/// GPUI's top-level window class.
const WINDOW_CLASS: &str = "Zed::Window";
const EMPTY: RECT = RECT {
    left: 0,
    top: 0,
    right: 0,
    bottom: 0,
};

pub struct Screen {
    /// Stands in for the pointer, which a hidden desktop does not have.
    pointer: PathBuf,
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.pointer);
    }
}

/// Those of the computer, in an order that stays.
fn displays() -> Vec<Display> {
    zookeepr_app::display_sys::desktop().expect("Windows says it").displays
}

fn rect(of: RECT) -> Rect {
    [of.left, of.top, of.right, of.bottom]
}

fn style(window: HWND, which: i32) -> u32 {
    // SAFETY: a window handle, which may be gone by now, and a defined index.
    unsafe { GetWindowLongW(window, which) }.cast_unsigned()
}

impl Screen {
    pub fn start() -> Result<Screen, String> {
        // SAFETY: a predefined context; it is this thread's alone. Rectangles are then in real pixels.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        static N: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "zk-pointer-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        );
        let screen = Screen {
            pointer: std::env::temp_dir().join(name),
        };
        screen.work_on(0, 0);
        Ok(screen)
    }

    pub fn displays(&self) -> usize {
        displays().len()
    }

    pub fn work_of(&self, display: usize) -> Rect {
        displays()[display].work
    }

    pub fn work_on(&self, display: usize, _: usize) {
        let [left, top, right, bottom] = displays()[display].bounds;
        let at = format!("{} {}", (left + right) / 2, (top + bottom) / 2);
        // Whole at once: the app may read it now.
        let new = self.pointer.with_extension("new");
        std::fs::write(&new, at).expect("the pointer");
        std::fs::rename(&new, &self.pointer).expect("the pointer");
    }

    pub fn env(&self) -> Vec<(String, String)> {
        let file = self.pointer.to_str().expect("UTF-8").to_owned();
        vec![("ZOOKEEPR_TEST_POINTER".to_owned(), file)]
    }

    pub fn notices(&self, pid: u32) -> Option<HWND> {
        top_windows(pid, WINDOW_CLASS)
            .into_iter()
            .find(|window| style(*window, GWL_EXSTYLE) & WS_EX_NOACTIVATE != 0)
    }

    pub fn rect(&self, window: HWND) -> Rect {
        let mut at = EMPTY;
        // SAFETY: a window handle and a writable rectangle.
        unsafe { GetWindowRect(window, &raw mut at) };
        rect(at)
    }

    pub fn work_area(&self, window: HWND) -> Rect {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            rcMonitor: EMPTY,
            rcWork: EMPTY,
            dwFlags: 0,
        };
        // SAFETY: a window handle; the nearest monitor always exists, and the struct has its size.
        let known = unsafe { GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &raw mut info) };
        assert_ne!(known, 0, "its monitor");
        rect(info.rcWork)
    }

    pub fn scale(&self, window: HWND) -> f32 {
        // SAFETY: a window handle.
        unsafe { GetDpiForWindow(window) as f32 / 96.0 }
    }

    /// The window that the app's own windows have active, as only the desktop in front has a foreground window.
    pub fn focus(&self, pid: u32) -> [HWND; 2] {
        let window = top_windows(pid, WINDOW_CLASS)[0];
        // SAFETY: a window handle; no process id is asked for.
        let thread = unsafe { GetWindowThreadProcessId(window, std::ptr::null_mut()) };
        // SAFETY: plain data, for which zeros are valid.
        let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
        info.cbSize = size_of::<GUITHREADINFO>() as u32;
        // SAFETY: a thread id and a struct with its size.
        assert_ne!(unsafe { GetGUIThreadInfo(thread, &raw mut info) }, 0, "its thread");
        [info.hwndActive, info.hwndFocus]
    }

    /// A bare window above the others, which no click activates and the taskbar does not list.
    pub fn assert_passive(&self, window: HWND) {
        let on = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        assert_eq!(style(window, GWL_EXSTYLE) & on, on);
        assert_eq!(style(window, GWL_STYLE) & (WS_CAPTION | WS_THICKFRAME), 0);
        let at = HTCLIENT as isize | (WM_LBUTTONDOWN as isize) << 16;
        // SAFETY: a question to a window of the app, which answers it by itself.
        let answer = unsafe { SendMessageW(window, WM_MOUSEACTIVATE, window as usize, at) };
        assert_eq!(answer, MA_NOACTIVATE as isize);
    }

    pub fn click(&self, window: HWND, x: i32, y: i32) {
        let at = (y as isize) << 16 | x as isize;
        for (message, held) in [(WM_MOUSEMOVE, 0), (WM_LBUTTONDOWN, 1), (WM_LBUTTONUP, 0)] {
            // SAFETY: posting a mouse message to a window of the app.
            let posted = unsafe { PostMessageW(window, message, held, at) };
            assert_ne!(posted, 0, "post a click");
        }
    }

    /// The pointer comes to `window` and leaves it before it is drawn again.
    pub fn cross(&self, window: HWND) {
        let at = 20 << 16 | 20;
        for (message, at) in [(WM_MOUSEMOVE, at), (WM_MOUSELEAVE, 0)] {
            // SAFETY: posting a mouse message to a window of the app.
            let posted = unsafe { PostMessageW(window, message, 0, at) };
            assert_ne!(posted, 0, "post a move");
        }
    }

    pub fn assert_gone(&self, window: HWND) {
        // Destroyed a moment after it was hidden.
        zookeepr_testkit::wait_for("its end", zookeepr_testkit::PATIENCE, || {
            // SAFETY: any value may be asked about.
            (unsafe { IsWindow(window) } == 0).then_some(())
        });
    }
}
