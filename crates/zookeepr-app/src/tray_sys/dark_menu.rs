//! Menus that follow the light or dark theme of Windows (user, 2026-12-26). Win32 draws them light until the process allows
//! dark ones, for which there is only an unnamed function of `uxtheme.dll`, found by its ordinal. Chromium does the same
//! (`base/win/dark_mode_support.cc`). It counts for every menu of the process: the tray's and the window's own
//! (`Alt+Space`); nothing else asks for it.

#![allow(unsafe_code)]

use std::sync::OnceLock;

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};

use crate::vm::tray::knows_dark_menus;

/// `SetPreferredAppMode(mode) -> previous mode`.
const SET_PREFERRED_APP_MODE: usize = 135;
/// `FlushMenuThemes()`.
const FLUSH_MENU_THEMES: usize = 136;
/// `PreferredAppMode::AllowDark`: dark while the user's theme for apps is.
const ALLOW_DARK: i32 = 1;

struct Menus {
    prefer: unsafe extern "system" fn(i32) -> i32,
    flush: unsafe extern "system" fn(),
}

/// `None` where this Windows is not known to have them: its menus stay light.
fn menus() -> Option<&'static Menus> {
    static MENUS: OnceLock<Option<Menus>> = OnceLock::new();
    let find = || {
        if !knows_dark_menus(crate::wsl_sys::windows_build().as_deref()) {
            return None;
        }
        let name: Vec<u16> = "uxtheme.dll\0".encode_utf16().collect();
        // SAFETY: a NUL-terminated name, loaded from the system's folder only and never unloaded. `GetProcAddress` takes
        // an ordinal in place of a name. On the builds checked above these two ordinals are the functions with these
        // signatures.
        unsafe {
            let library = LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if library.is_null() {
                return None;
            }
            let prefer = GetProcAddress(library, SET_PREFERRED_APP_MODE as *const u8)?;
            let flush = GetProcAddress(library, FLUSH_MENU_THEMES as *const u8)?;
            Some(Menus {
                prefer: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    unsafe extern "system" fn(i32) -> i32,
                >(prefer),
                flush: std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "system" fn()>(flush),
            })
        }
    };
    MENUS.get_or_init(find).as_ref()
}

/// Every menu of this process is dark from now on while the theme for apps is.
pub fn allow() {
    if let Some(menus) = menus() {
        // SAFETY: as looked up; the call takes any of its modes.
        unsafe { (menus.prefer)(ALLOW_DARK) };
        follow();
    }
}

/// The theme may have changed: the next menu is drawn in the one of now.
pub fn follow() {
    if let Some(menus) = menus() {
        // SAFETY: as looked up; it takes nothing.
        unsafe { (menus.flush)() };
    }
}

#[cfg(test)]
#[path = "dark_menu_tests.rs"]
mod tests;
