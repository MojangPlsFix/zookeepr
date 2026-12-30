//! Windows: its monitors, `GetForegroundWindow` and `GetCursorPos`.

#![allow(unsafe_code)]

use windows_sys::Win32::Foundation::{LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowRect, MONITORINFOF_PRIMARY,
};

use crate::vm::display::{Desktop, Display, Front, Rect};

const EMPTY: RECT = RECT {
    left: 0,
    top: 0,
    right: 0,
    bottom: 0,
};

fn rect(of: RECT) -> Rect {
    [of.left, of.top, of.right, of.bottom]
}

pub fn desktop() -> Option<Desktop> {
    // Real pixels, as the windows have them, whatever the thread had before.
    // SAFETY: a predefined context, for this thread alone, which gets its own back below.
    let before = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut monitors: Vec<HMONITOR> = Vec::new();
    // SAFETY: `each` only touches `monitors`, which outlives the call.
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(each),
            (&raw mut monitors) as LPARAM,
        )
    };
    let desktop = Desktop {
        displays: monitors.into_iter().filter_map(display).collect(),
        front: front(),
        pointer: pointer(),
    };
    // SAFETY: the context this thread had, or null, which changes nothing.
    unsafe { SetThreadDpiAwarenessContext(before) };
    Some(desktop)
}

unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, monitors: LPARAM) -> i32 {
    // SAFETY: the `Vec` of `desktop`, alive and used by nothing else during the call.
    unsafe { &mut *(monitors as *mut Vec<HMONITOR>) }.push(monitor);
    1
}

/// None for one that went meanwhile.
fn display(monitor: HMONITOR) -> Option<Display> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        rcMonitor: EMPTY,
        rcWork: EMPTY,
        dwFlags: 0,
    };
    // SAFETY: a struct with its size set; a handle that is no longer valid makes the call fail.
    if unsafe { GetMonitorInfoW(monitor, &raw mut info) } == 0 {
        return None;
    }
    Some(Display {
        // GPUI names its display by it too.
        id: monitor as u64,
        bounds: rect(info.rcMonitor),
        work: rect(info.rcWork),
        primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
        whole: info.rcMonitor.right - info.rcMonitor.left,
    })
}

fn front() -> Option<Front> {
    let mut at = EMPTY;
    let mut class = [0u16; 256];
    // SAFETY: a window handle, a null or stale one makes the others fail; valid out pointers with their length.
    let (known, len) = unsafe {
        let window = GetForegroundWindow();
        (
            GetWindowRect(window, &raw mut at),
            GetClassNameW(window, class.as_mut_ptr(), class.len() as i32),
        )
    };
    (known != 0).then(|| Front {
        class: String::from_utf16_lossy(&class[..usize::try_from(len).unwrap_or(0)]),
        bounds: rect(at),
    })
}

fn pointer() -> Option<(i32, i32)> {
    let mut at = POINT { x: 0, y: 0 };
    // SAFETY: a valid out pointer. It fails while another desktop has the input, as a locked screen.
    let known = unsafe { GetCursorPos(&raw mut at) };
    (known != 0).then_some((at.x, at.y))
}
