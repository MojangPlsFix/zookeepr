//! The number on the taskbar's button (AC-TRAY-34), Windows: an overlay icon through `ITaskbarList3`. All of it on the
//! window's own thread. What it shows is `vm/tray/count.rs`.

use std::cell::Cell;
use std::sync::OnceLock;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND as Hwnd;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::HICON as Hicon;
use windows::core::HSTRING;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, RegisterWindowMessageW, SM_CXSMICON, WM_NCDESTROY};

use super::windows::{sys_icon, wide};
use crate::vm::tray::count::{badge, description};

/// Tells our hook of the window from others.
const HOOK: usize = 0x5a4b;

thread_local! {
    /// The number shown, and whether the window is hooked.
    static SHOWN: Cell<(u32, bool)> = const { Cell::new((0, false)) };
}

/// The window's button says that `count` agents wait; `None`: the window is gone, and its button with it.
pub fn show(window: Option<&gpui::Window>, count: u32) {
    let handle = window.and_then(|window| HasWindowHandle::window_handle(window).ok());
    let Some(RawWindowHandle::Win32(handle)) = handle.map(|handle| handle.as_raw()) else {
        return;
    };
    let hwnd = handle.hwnd.get() as HWND;
    let (_, hooked) = SHOWN.get();
    if count == 0 && !hooked {
        return;
    }
    // SAFETY: a live window of this thread and a procedure that lives as long as the process; `procedure` takes the hook
    // off again when the window goes.
    let hooked = hooked || unsafe { SetWindowSubclass(hwnd, Some(procedure), HOOK, 0) } != 0;
    SHOWN.set((count, hooked));
    set(hwnd, count);
}

/// The message a window gets once it has a button: after it was made, and again when Explorer was started anew. An
/// icon set before that is lost.
fn button_created() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| {
        let name = wide("TaskbarButtonCreated");
        // SAFETY: a NUL-terminated name that outlives the call.
        unsafe { RegisterWindowMessageW(name.as_ptr()) }
    })
}

/// Follows the window's button for [`show`].
///
/// # Safety
/// Called by Windows alone, for a window hooked by [`show`].
unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    hook: usize,
    _: usize,
) -> LRESULT {
    if message == button_created() {
        set(hwnd, SHOWN.get().0);
    } else if message == WM_NCDESTROY {
        SHOWN.set((0, false));
        // SAFETY: the hook that `show` set on this window, on its thread.
        unsafe { RemoveWindowSubclass(hwnd, Some(procedure), hook) };
    }
    // SAFETY: the arguments as they came; the next procedure of the window answers.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

fn set(hwnd: HWND, count: u32) {
    // SAFETY: any window handle and any DPI.
    let side = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(hwnd)) };
    let badge = badge(count, usize::try_from(side).unwrap_or_default().max(16));
    let icon = badge.map_or(std::ptr::null_mut(), |badge| sys_icon(badge.side, &badge.bgra));
    let text = HSTRING::from(if count == 0 { String::new() } else { description(count) });
    // SAFETY: GPUI's main thread, on which this runs, has COM. The taskbar copies the icon, which is ours to destroy;
    // a null one takes the last away.
    let set = unsafe {
        CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER).and_then(|taskbar| {
            taskbar.HrInit()?;
            taskbar.SetOverlayIcon(Hwnd(hwnd), Hicon(icon), &text)
        })
    };
    if !icon.is_null() {
        // SAFETY: an icon made above, used by nothing else.
        unsafe { DestroyIcon(icon) };
    }
    if let Err(error) = set {
        // Before the window has its button; it is set again then.
        tracing::debug!(%error, "the taskbar takes no number");
    }
}
