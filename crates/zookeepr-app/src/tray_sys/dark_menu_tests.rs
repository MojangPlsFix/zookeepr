//! The real tray menu, drawn by Windows in the theme the user has for apps (AC-TRAY-33). With `ZK_MENU_PICTURE=<file>` it is
//! saved there as a PPM picture.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    GdiFlush, SelectObject,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegCloseKey, RegCreateKeyW, RegDeleteTreeW, RegGetValueW,
    RegOverridePredefKey, RegSetValueExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, FindWindowExW, GetWindowRect, GetWindowThreadProcessId, PRF_CHILDREN, PRF_CLIENT,
    PRF_ERASEBKGND, PRF_NONCLIENT, PostMessageW, SendMessageW, WM_CANCELMODE, WM_PRINT, WS_EX_TOOLWINDOW, WS_POPUP,
};

use super::*;
use crate::vm::tray::menu::{Kind, Menu, Row};

const THEME_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const THEME_VALUE: &str = "AppsUseLightTheme";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Whether the user's apps are light; they are where nothing says so.
fn light() -> bool {
    let (key, name) = (wide(THEME_KEY), wide(THEME_VALUE));
    let (mut data, mut size) = (1u32, 4u32);
    // SAFETY: NUL-terminated names and a DWORD with its size to write to.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut data).cast(),
            &raw mut size,
        )
    };
    data != 0
}

/// The open popup menu of this process.
fn popup() -> Option<HWND> {
    let class = wide("#32768");
    let mut after: HWND = std::ptr::null_mut();
    loop {
        // SAFETY: a NUL-terminated class name; `after` is null or a window from the same call.
        after = unsafe { FindWindowExW(std::ptr::null_mut(), after, class.as_ptr(), std::ptr::null()) };
        if after.is_null() {
            return None;
        }
        let mut owner = 0u32;
        // SAFETY: a window handle and a writable pid.
        unsafe { GetWindowThreadProcessId(after, &raw mut owner) };
        if owner == std::process::id() {
            return Some(after);
        }
    }
}

/// The menu window `hwnd` as it draws itself: its width and BGRA pixels.
fn printed(hwnd: HWND) -> (usize, Vec<u8>) {
    let mut rect = RECT::default();
    let mut bits = std::ptr::null_mut();
    // SAFETY: a memory DC of this process with a 32 bpp bitmap of the window's size, read only while it lives; both are
    // freed here. The menu's thread draws into it while this one waits for the message.
    unsafe {
        GetWindowRect(hwnd, &raw mut rect);
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        assert!(w > 0 && h > 0, "{w}x{h}");
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let bitmap = CreateDIBSection(
            dc,
            &raw const info,
            DIB_RGB_COLORS,
            &raw mut bits,
            std::ptr::null_mut(),
            0,
        );
        assert!(!bitmap.is_null());
        let old = SelectObject(dc, bitmap);
        let parts = PRF_CLIENT | PRF_NONCLIENT | PRF_ERASEBKGND | PRF_CHILDREN;
        SendMessageW(hwnd, WM_PRINT, dc as WPARAM, parts as LPARAM);
        GdiFlush();
        let (w, h) = (w as usize, h as usize);
        let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), w * h * 4).to_vec();
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        (w, pixels)
    }
}

/// Shows the tray's menu and closes it again: its picture.
fn shown() -> (usize, Vec<u8>) {
    let mut rows = Menu::default().view().rows.clone();
    let note = |id, text: &str| Row {
        id,
        kind: Kind::Note,
        text: text.into(),
    };
    rows.insert(0, note(90, "2 working · 1 done"));
    let (opened, open) = std::sync::mpsc::channel();
    let menu = std::thread::spawn(move || {
        let class = wide("STATIC");
        // SAFETY: a hidden window of a system class on this thread, which shows the menu modally and then goes.
        unsafe {
            let owner = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!owner.is_null());
            opened.send(owner as usize).expect("the test waits");
            super::super::windows::sys_track(owner, &rows, 40, 40);
            DestroyWindow(owner);
        }
    });
    let owner = open.recv().expect("the owner");
    let start = Instant::now();
    let hwnd = loop {
        if let Some(hwnd) = popup() {
            break hwnd;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "no menu");
        std::thread::sleep(Duration::from_millis(10));
    };
    // It fades in.
    std::thread::sleep(Duration::from_millis(100));
    let picture = printed(hwnd);
    // SAFETY: posting to a window of this process.
    unsafe { PostMessageW(owner as HWND, WM_CANCELMODE, 0, 0) };
    menu.join().expect("the menu");
    picture
}

/// Whether most of the menu is dark.
fn is_dark((_, pixels): &(usize, Vec<u8>)) -> bool {
    let dark = pixels.chunks(4).filter(|p| p[..3].iter().all(|c| *c < 0x60)).count();
    dark * 8 > pixels.len()
}

fn save((width, pixels): &(usize, Vec<u8>), name: &str) {
    let Some(dir) = std::env::var_os("ZK_MENU_PICTURE") else {
        return;
    };
    let mut ppm = format!("P6 {width} {} 255\n", pixels.len() / 4 / width).into_bytes();
    ppm.extend(pixels.chunks(4).flat_map(|p| [p[2], p[1], p[0]]));
    std::fs::write(std::path::Path::new(&dir).join(name), ppm).expect("save the picture");
}

/// Gives this process, and nobody else, another `HKEY_CURRENT_USER` in which the theme for apps is `light`.
struct OwnTheme(HKEY, String);

impl OwnTheme {
    fn new() -> OwnTheme {
        let path = format!(r"Software\zookeepr-test\theme-{}", std::process::id());
        let mut root: HKEY = std::ptr::null_mut();
        // SAFETY: NUL-terminated names; the key is made under the test's own folder and then stands in for this process's
        // `HKEY_CURRENT_USER`.
        unsafe {
            assert_eq!(RegCreateKeyW(HKEY_CURRENT_USER, wide(&path).as_ptr(), &raw mut root), 0);
            assert_eq!(RegOverridePredefKey(HKEY_CURRENT_USER, root), 0);
        }
        OwnTheme(root, path)
    }

    fn set(&self, light: bool) {
        let mut key: HKEY = std::ptr::null_mut();
        let data = u32::from(light).to_le_bytes();
        // SAFETY: NUL-terminated names and four bytes for a DWORD; the key is closed once.
        unsafe {
            assert_eq!(RegCreateKeyW(self.0, wide(THEME_KEY).as_ptr(), &raw mut key), 0);
            let set = RegSetValueExW(key, wide(THEME_VALUE).as_ptr(), 0, REG_DWORD, data.as_ptr(), 4);
            assert_eq!(set, 0);
            RegCloseKey(key);
        }
    }
}

impl Drop for OwnTheme {
    fn drop(&mut self) {
        // SAFETY: gives the process its own `HKEY_CURRENT_USER` back, then removes the test's key.
        unsafe {
            RegOverridePredefKey(HKEY_CURRENT_USER, std::ptr::null_mut());
            RegCloseKey(self.0);
            RegDeleteTreeW(HKEY_CURRENT_USER, wide(&self.1).as_ptr());
        }
    }
}

/// AC-TRAY-33: the menu has the theme the user has for apps, and after he switches it the next one has the new one.
#[test]
fn the_menu_follows_the_theme_for_apps() {
    allow();
    let menu = shown();
    save(&menu, "tray-menu.ppm");
    assert_eq!(is_dark(&menu), !light(), "the user's own theme");

    let theme = OwnTheme::new();
    for light in [true, false, true] {
        theme.set(light);
        follow();
        let menu = shown();
        save(
            &menu,
            if light {
                "tray-menu-light.ppm"
            } else {
                "tray-menu-dark.ppm"
            },
        );
        assert_eq!(is_dark(&menu), !light, "light {light}");
    }
}
