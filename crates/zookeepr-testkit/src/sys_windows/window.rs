//! Window focus as Windows sees it (M5.X5's unfocused-window rows).

/// The process owning the foreground window (the one with keyboard focus), if any.
pub fn foreground_pid() -> Option<u32> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // SAFETY: no arguments; returns a window handle or null.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: a window handle GetForegroundWindow returned and a writable pid word.
    unsafe { GetWindowThreadProcessId(hwnd, &raw mut pid) };
    (pid != 0).then_some(pid)
}
