//! Windows tray (M1.U23) and login registration (M1.U24) IO: a `Shell_NotifyIconW` icon owned by a hidden window
//! on its own message-loop thread, its popup menu, and the `HKCU\…\Run` value. No decisions live here: the menu,
//! icon pixels, variant and registration contents come from `vm/tray.rs` and `vm/autostart.rs`.
//!
//! The window is a hidden top-level one, not a message-only one, because only top-level windows receive the
//! `TaskbarCreated` broadcast (Explorer restarted: the icon is added again) and `WM_SETTINGCHANGE`
//! (`ImmersiveColorSet`: the theme changed, the icon variant and the menu follow, AC-TRAY-10).
//!
//! The thread is per-monitor DPI aware whatever the process is, so the system draws the menu sharp and the icon has the
//! taskbar's own size (AC-TRAY-06). A new [`View`] is only stored; its menu is made when the user opens it.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, GetSystemMetricsForDpi, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_SELECT,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, FindWindowW, GetMessageW, HICON, HMENU, ICONINFO, MF_GRAYED, MF_SEPARATOR,
    MF_STRING, MSG, PBT_APMRESUMEAUTOMATIC, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SM_CXSMICON, SetForegroundWindow, SetMenuDefaultItem, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenuEx, TranslateMessage, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_NULL, WM_POWERBROADCAST, WM_SETTINGCHANGE, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};

use super::net::{self, WM_NETWORK};
use super::{Icon, Sink, TrayEvent, dark_menu};
use crate::vm::autostart::{RUN_KEY, RUN_VALUE};
use crate::vm::close::TrayCommand;
use crate::vm::dev_mark::DevMark;
use crate::vm::tray::TITLE;
use crate::vm::tray::icon::{Variant, raster, variant_for};
use crate::vm::tray::menu::{Kind, Menu, Row, View, literal};

/// `NIN_KEYSELECT` (`NIN_SELECT | NINF_KEY`, shellapi.h), which windows-sys does not export.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
/// The icon's callback message.
const WM_TRAY: u32 = WM_APP + 1;
/// The tooltip or the dot changed.
const WM_NEWS: u32 = WM_APP + 2;
const ICON_ID: u32 = 1;
const CLASS: &str = "zookeepr-tray";
const PERSONALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const LIGHT_THEME_VALUE: &str = "SystemUsesLightTheme";

pub(super) fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// What the icon says, written by the app and read on the tray thread.
#[derive(Clone)]
struct Shared(Arc<Mutex<View>>);

impl Shared {
    fn get(&self) -> MutexGuard<'_, View> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What the icon's pixels depend on.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Look {
    variant: Variant,
    attention: bool,
    /// The width the taskbar shows it at.
    side: usize,
}

impl Look {
    fn now(hwnd: HWND, attention: bool) -> Look {
        Look {
            variant: variant_for(sys_light_theme()),
            attention,
            side: sys_icon_side(hwnd),
        }
    }

    /// The icon that looks so; null when the system refuses it.
    fn icon(self, mark: DevMark) -> HICON {
        raster(mark, self.attention, self.side).map_or(std::ptr::null_mut(), |icon| {
            sys_icon(icon.side, &icon.bgra(self.variant))
        })
    }
}

/// What the window procedure needs, on the tray thread only.
struct State {
    sink: Sink,
    mark: DevMark,
    shown: Shared,
    icon: HICON,
    look: Look,
    taskbar_created: u32,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// The shown tray icon; dropping it removes the icon and ends its thread.
pub struct Tray {
    /// The hidden window, as an integer so the handle can cross threads (it is only posted to).
    hwnd: usize,
    thread: Option<JoinHandle<()>>,
    shown: Shared,
}

impl Icon for Tray {
    fn show(&self, view: &View) {
        let news = {
            let mut shown = self.shown.get();
            if *shown == *view {
                return;
            }
            let news = shown.counts != view.counts || shown.attention != view.attention;
            *shown = view.clone();
            news
        };
        if news {
            // SAFETY: posting to a window handle is safe even when the window is already gone (the call fails).
            unsafe { PostMessageW(self.hwnd as HWND, WM_NEWS, 0, 0) };
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // SAFETY: posting to a window handle is safe even when the window is already gone (the call fails).
        unsafe { PostMessageW(self.hwnd as HWND, WM_CLOSE, 0, 0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// `SystemUsesLightTheme` of the current user, `None` when absent.
pub fn sys_light_theme() -> Option<u32> {
    let key = wide(PERSONALIZE_KEY);
    let name = wide(LIGHT_THEME_VALUE);
    let mut data: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: the strings are NUL-terminated and outlive the call; `data` and `size` are valid out pointers sized
    // for a DWORD, which `RRF_RT_REG_DWORD` guarantees.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut data).cast(),
            &mut size,
        )
    };
    (rc == ERROR_SUCCESS).then_some(data)
}

/// The width of a notification icon on the taskbar, else (no taskbar now) on the monitor of `hwnd`.
fn sys_icon_side(hwnd: HWND) -> usize {
    let class = wide("Shell_TrayWnd");
    // SAFETY: a NUL-terminated class name that outlives the call; both DPI calls take any window handle and any DPI.
    let side = unsafe {
        let taskbar = FindWindowW(class.as_ptr(), std::ptr::null());
        let dpi = match GetDpiForWindow(taskbar) {
            0 => GetDpiForWindow(hwnd),
            dpi => dpi,
        };
        GetSystemMetricsForDpi(SM_CXSMICON, dpi)
    };
    usize::try_from(side).unwrap_or_default()
}

/// The icon of `width` rows of as many BGRA pixels, not premultiplied; null when the system refuses it.
pub(super) fn sys_icon(width: usize, pixels: &[u8]) -> HICON {
    assert_eq!(pixels.len(), width * width * 4);
    let side = width as i32;
    // A 1-bpp AND mask with every bit clear: the colour bitmap's alpha decides transparency. Its rows are word-aligned.
    let mask = vec![0u8; width.div_ceil(16) * 2 * width];
    // SAFETY: both buffers hold exactly the rows the square bitmaps need (32 bpp colour, word-aligned 1 bpp mask)
    // and outlive the calls; `CreateIconIndirect` copies the bitmaps, which are deleted right after.
    unsafe {
        let color = CreateBitmap(side, side, 1, 32, pixels.as_ptr().cast());
        let and = CreateBitmap(side, side, 1, 1, mask.as_ptr().cast());
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: and,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(and);
        icon
    }
}

fn notify_data(hwnd: HWND, icon: HICON, tip: &str) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon,
        ..Default::default()
    };
    for (slot, unit) in data.szTip.iter_mut().zip(tip.encode_utf16().take(127)) {
        *slot = unit;
    }
    data
}

fn sys_add_icon(hwnd: HWND, icon: HICON, tip: &str) -> bool {
    let mut data = notify_data(hwnd, icon, tip);
    // SAFETY: `data` is a fully initialised NOTIFYICONDATAW for a window of this thread.
    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &data) } != 0;
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    // SAFETY: as above; NIM_SETVERSION only reads `uVersion` and the id fields.
    unsafe { Shell_NotifyIconW(NIM_SETVERSION, &data) };
    added
}

/// The menu of `rows`; the caller destroys it. Null when the system refuses it.
fn sys_menu(rows: &[Row]) -> HMENU {
    // SAFETY: the menu is created here and filled with NUL-terminated labels, which `AppendMenuW` copies.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return menu;
        }
        for row in rows {
            // A single `&` underlines the next letter.
            let label = wide(&literal(&row.text, '&'));
            let flags = match row.kind {
                Kind::Item | Kind::Default => MF_STRING,
                Kind::Note => MF_STRING | MF_GRAYED,
                Kind::Separator => MF_SEPARATOR,
            };
            AppendMenuW(menu, flags, row.id as usize, label.as_ptr());
            if row.kind == Kind::Default {
                SetMenuDefaultItem(menu, row.id as u32, 0);
            }
        }
        menu
    }
}

/// Shows the menu of `rows` at screen point `x`, `y` until the user is done with it: the id of the chosen row, 0 for
/// none.
pub(super) fn sys_track(hwnd: HWND, rows: &[Row], x: i32, y: i32) -> i32 {
    let menu = sys_menu(rows);
    if menu.is_null() {
        return 0;
    }
    // SAFETY: a menu made above, shown modally for `hwnd` (a window of this thread) and destroyed before returning.
    unsafe {
        // The menu closes when the user clicks elsewhere only if its owner is the foreground window.
        SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            x,
            y,
            hwnd,
            std::ptr::null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        chosen
    }
}

fn emit(event: TrayEvent) {
    STATE.with(|state| {
        if let Some(state) = state.borrow().as_ref() {
            (state.sink)(event);
        }
    });
}

/// Signed 16-bit halves of a `WPARAM` carrying a screen point (`GET_X_LPARAM` / `GET_Y_LPARAM`).
fn point(wparam: WPARAM) -> (i32, i32) {
    (i32::from(wparam as u16 as i16), i32::from((wparam >> 16) as u16 as i16))
}

/// Why the shown icon may be out of date.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Why {
    /// Explorer restarted: there is none.
    Gone,
    /// What it says changed.
    News,
    /// The taskbar's theme or scale may have.
    Taskbar,
}

/// Brings the shown icon and its tooltip up to date.
fn refresh(hwnd: HWND, why: Why) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let Some(state) = state.as_mut() else { return };
        let (tip, attention) = {
            let view = state.shown.get();
            (view.tooltip(state.mark.tray_title()), view.attention)
        };
        let look = Look::now(hwnd, attention);
        let mut old = std::ptr::null_mut();
        if look != state.look {
            let icon = look.icon(state.mark);
            if !icon.is_null() {
                old = std::mem::replace(&mut state.icon, icon);
                state.look = look;
            }
        }
        if why == Why::Gone {
            sys_add_icon(hwnd, state.icon, &tip);
        } else if why == Why::News || !old.is_null() {
            let data = notify_data(hwnd, state.icon, &tip);
            // SAFETY: `data` is a fully initialised NOTIFYICONDATAW for the icon this window added.
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
        }
        if !old.is_null() {
            // SAFETY: the icon was made by `sys_icon` and is no longer shown.
            unsafe { DestroyIcon(old) };
        }
    });
}

/// The menu's rows now.
fn rows() -> Vec<Row> {
    STATE.with(|state| {
        let state = state.borrow();
        state.as_ref().map_or_else(Vec::new, |s| s.shown.get().rows.clone())
    })
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let taskbar_created = STATE.with(|s| s.borrow().as_ref().map_or(0, |s| s.taskbar_created));
    match msg {
        WM_TRAY => {
            // NOTIFYICON_VERSION_4: the event is the low word of `lparam`, the point is in `wparam`.
            match (lparam & 0xffff) as u32 {
                NIN_SELECT | NIN_KEYSELECT => emit(TrayEvent::Command(TrayCommand::Open)),
                WM_CONTEXTMENU => {
                    let (x, y) = point(wparam);
                    // No borrow of the state is held: the menu's own loop runs this procedure too.
                    match sys_track(hwnd, &rows(), x, y) {
                        0 => {}
                        chosen => emit(TrayEvent::Menu(chosen)),
                    }
                }
                _ => {}
            }
            0
        }
        WM_NEWS => {
            refresh(hwnd, Why::News);
            0
        }
        // Every top-level window hears of a resume; `TRUE` answers it.
        WM_POWERBROADCAST => {
            if wparam == PBT_APMRESUMEAUTOMATIC as usize {
                emit(TrayEvent::SystemBack);
            }
            1
        }
        WM_NETWORK => {
            emit(TrayEvent::SystemBack);
            0
        }
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
            if msg == WM_SETTINGCHANGE {
                dark_menu::follow();
            }
            refresh(hwnd, Why::Taskbar);
            // SAFETY: forwarding the unchanged message to the default procedure.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CLOSE => {
            let data = notify_data(hwnd, std::ptr::null_mut(), "");
            // SAFETY: removes this window's icon; then the window (of this thread) is destroyed.
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &data);
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            STATE.with(|s| {
                if let Some(state) = s.borrow_mut().take() {
                    // SAFETY: the icon was removed from the tray in WM_CLOSE and is not used again.
                    unsafe { DestroyIcon(state.icon) };
                }
            });
            // SAFETY: ends this thread's message loop.
            unsafe { PostQuitMessage(0) };
            0
        }
        _ if msg == taskbar_created && msg != 0 => {
            refresh(hwnd, Why::Gone);
            0
        }
        // SAFETY: every other message goes to the default procedure unchanged.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Creates the hidden window and the icon on a new thread and runs its message loop.
pub fn start(mark: DevMark, sink: Sink) -> Result<Tray, String> {
    let shown = Shared(Arc::new(Mutex::new(Menu::default().view().clone())));
    let state_view = shown.clone();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<usize, String>>();
    let thread = std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || {
            let class = wide(CLASS);
            let title = wide(TITLE);
            dark_menu::allow();
            // SAFETY: the class and window are created with NUL-terminated names that outlive the calls, on this
            // thread, which then runs the window's message loop until WM_DESTROY posts the quit.
            unsafe {
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
                let instance = GetModuleHandleW(std::ptr::null());
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(wndproc),
                    hInstance: instance,
                    lpszClassName: class.as_ptr(),
                    ..Default::default()
                };
                // A second start in the same process finds the class registered already; that is fine.
                RegisterClassExW(&wc);
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    class.as_ptr(),
                    title.as_ptr(),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    instance,
                    std::ptr::null(),
                );
                if hwnd.is_null() {
                    let _ = ready_tx.send(Err(format!("tray window: {}", io::Error::last_os_error())));
                    return;
                }
                let look = Look::now(hwnd, false);
                let icon = look.icon(mark);
                let taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
                STATE.with(|s| {
                    *s.borrow_mut() = Some(State {
                        sink,
                        mark,
                        shown: state_view,
                        icon,
                        look,
                        taskbar_created,
                    })
                });
                if !sys_add_icon(hwnd, icon, mark.tray_title()) {
                    let _ = ready_tx.send(Err(format!("Shell_NotifyIconW: {}", io::Error::last_os_error())));
                    DestroyWindow(hwnd);
                    return;
                }
                let _ = ready_tx.send(Ok(hwnd as usize));
                // Dropped, and so cancelled, when the loop below ends.
                let _network = net::Watch::start(hwnd);
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        })
        .map_err(|e| format!("tray thread: {e}"))?;
    match ready_rx.recv() {
        Ok(Ok(hwnd)) => Ok(Tray {
            hwnd,
            thread: Some(thread),
            shown,
        }),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            let _ = thread.join();
            Err("the tray thread ended before the icon was shown".into())
        }
    }
}

// The GUI subsystem (D13): no console of its own.

/// Gives this GUI-subsystem process a stdout and stderr for console output (`--version`, usage errors): handles
/// it inherited (pipes, files: the testkit's `--e2e-control stdio`) are kept; otherwise it attaches to the
/// parent's console, when there is one, and writes to it. Without either, output goes nowhere.
pub fn attach_parent_console() {
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE, STD_OUTPUT_HANDLE,
        SetStdHandle,
    };
    let missing = |which: STD_HANDLE| {
        // SAFETY: reads this process's standard handle slot; nothing is closed.
        let handle = unsafe { GetStdHandle(which) };
        handle.is_null() || handle == INVALID_HANDLE_VALUE
    };
    if !missing(STD_OUTPUT_HANDLE) && !missing(STD_ERROR_HANDLE) {
        return;
    }
    // SAFETY: attaches to the parent's console if it has one; fails harmlessly otherwise.
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
        return;
    }
    let conout = wide("CONOUT$");
    for which in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        if missing(which) {
            // SAFETY: opens the attached console's output buffer with a NUL-terminated name; the handle becomes
            // the standard handle for the rest of the process and is never closed.
            unsafe {
                let handle = CreateFileW(
                    conout.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_WRITE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    0,
                    std::ptr::null_mut(),
                );
                if handle != INVALID_HANDLE_VALUE {
                    SetStdHandle(which, handle);
                }
            }
        }
    }
}

// `REG_SZ` values under `HKCU`: the login registration (`…\CurrentVersion\Run`, AC-PKG-17) and the toast AUMID
// registration (`Software\Classes\AppUserModelId\…`, M3.U9).

fn sys_reg_get(key: &str, name: &str) -> io::Result<Option<String>> {
    let key = wide(key);
    let value = wide(name);
    let mut size: u32 = 0;
    // SAFETY: a size query: no data pointer, `size` is a valid out pointer.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if rc == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if rc != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    // SAFETY: `buf` holds `size` bytes, as the query above reported; the strings outlive the call.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    let len = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    Ok(Some(String::from_utf16_lossy(&buf[..len])))
}

fn sys_reg_set(key: &str, name: &str, data: &str) -> io::Result<()> {
    let key = wide(key);
    let value = wide(name);
    let text = wide(data);
    let bytes = u32::try_from(text.len() * 2).map_err(|_| io::Error::other("registry value too long"))?;
    // SAFETY: `text` is NUL-terminated and `bytes` is its length in bytes, terminator included; the key is
    // created when missing.
    let rc = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            REG_SZ,
            text.as_ptr().cast(),
            bytes,
        )
    };
    if rc == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(rc as i32))
    }
}

fn sys_reg_delete(key: &str, name: &str) -> io::Result<()> {
    let key = wide(key);
    let value = wide(name);
    // SAFETY: NUL-terminated strings that outlive the call.
    let rc = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) };
    if rc == ERROR_SUCCESS || rc == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(rc as i32))
    }
}

/// The app's Run value (`zookeepr`).
pub fn run_value() -> io::Result<Option<String>> {
    sys_reg_get(RUN_KEY, RUN_VALUE)
}

pub fn set_run_value(data: &str) -> io::Result<()> {
    sys_reg_set(RUN_KEY, RUN_VALUE, data)
}

pub fn delete_run_value() -> io::Result<()> {
    sys_reg_delete(RUN_KEY, RUN_VALUE)
}

/// The `REG_SZ` value `name` of `HKCU\<key>`; `None` when absent.
pub fn hkcu_string(key: &str, name: &str) -> io::Result<Option<String>> {
    sys_reg_get(key, name)
}

/// Sets the `REG_SZ` value `name` of `HKCU\<key>`, creating the key when missing.
pub fn set_hkcu_string(key: &str, name: &str, data: &str) -> io::Result<()> {
    sys_reg_set(key, name, data)
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, GdiFlush,
        SelectObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DI_NORMAL, DrawIconEx, GetMenuDefaultItem, GetMenuItemCount, GetMenuItemID, GetMenuState, GetMenuStringW,
        MF_BYPOSITION, SendMessageW,
    };

    use super::*;

    /// `icon` as the system draws it at `side` px on a `background` grey: BGRA pixels.
    fn drawn(icon: HICON, side: usize, background: u8) -> Vec<u8> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: side as i32,
                biHeight: -(side as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY: a memory DC with a 32 bpp bitmap of `side * side` pixels, whose bits are written and read only while it
        // lives; both are freed here and the icon is only read.
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            assert!(!bitmap.is_null());
            let old = SelectObject(dc, bitmap);
            std::ptr::write_bytes(bits.cast::<u8>(), background, side * side * 4);
            let size = side as i32;
            assert_ne!(
                DrawIconEx(dc, 0, 0, icon, size, size, 0, std::ptr::null_mut(), DI_NORMAL),
                0
            );
            GdiFlush();
            let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), side * side * 4).to_vec();
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
            pixels
        }
    }

    /// AC-TRAY-06, AC-TRAY-29: at the size of every scale the system draws exactly the raster, blended over the taskbar.
    #[test]
    fn the_system_draws_the_raster_at_every_scale() {
        for side in [16, 20, 24, 32] {
            for (variant, taskbar) in [(Variant::White, 0x20), (Variant::Black, 0xe0)] {
                let raster = raster(DevMark(false), true, side).expect("raster");
                let icon = sys_icon(raster.side, &raster.bgra(variant));
                assert!(!icon.is_null());
                let got = drawn(icon, side, taskbar);
                for (at, (got, want)) in got.chunks(4).zip(raster.bgra(variant).chunks(4)).enumerate() {
                    let alpha = f32::from(want[3]) / 255.0;
                    for (channel, ink) in got[..3].iter().zip(want) {
                        let blended = alpha * f32::from(*ink) + (1.0 - alpha) * f32::from(taskbar);
                        let off = (f32::from(*channel) - blended).abs();
                        assert!(off <= 2.0, "{side} px, pixel {at}: {got:?}, want {want:?}");
                    }
                }
                // SAFETY: made above and used by nothing else.
                unsafe { DestroyIcon(icon) };
            }
        }
    }

    /// AC-TRAY-02: the native menu has the model's rows: ids, literal texts, disabled notes, the default item.
    #[test]
    fn the_native_menu_is_the_model() {
        let row = |id, kind, text: &str| Row {
            id,
            kind,
            text: text.into(),
        };
        let rows = [
            row(100, Kind::Item, "Claude Code · R&D › main"),
            row(2, Kind::Note, "3 working"),
            row(4, Kind::Separator, ""),
            row(5, Kind::Default, "Open zookeepr"),
        ];
        let menu = sys_menu(&rows);
        assert!(!menu.is_null());
        // SAFETY: a menu made above; the text buffer's length is given.
        unsafe {
            assert_eq!(GetMenuItemCount(menu), 4);
            assert_eq!(GetMenuDefaultItem(menu, 0, 0), 5);
            for (at, row) in rows.iter().enumerate() {
                let at = at as u32;
                let state = GetMenuState(menu, at, MF_BYPOSITION);
                assert_eq!(state & MF_SEPARATOR != 0, row.kind == Kind::Separator, "{row:?}");
                if row.kind == Kind::Separator {
                    continue;
                }
                assert_eq!(GetMenuItemID(menu, at as i32), row.id as u32);
                assert_eq!(state & MF_GRAYED != 0, row.kind == Kind::Note, "{row:?}");
                let mut text = [0u16; 128];
                let len = GetMenuStringW(menu, at, text.as_mut_ptr(), 128, MF_BYPOSITION);
                let text = String::from_utf16_lossy(&text[..len as usize]);
                assert_eq!(text, row.text.replace('&', "&&"));
            }
            DestroyMenu(menu);
        }
    }

    /// The icon is added to the notification area, takes news and is removed again.
    #[test]
    fn notify_icon_added_and_removed() {
        let shell = wide("Shell_TrayWnd");
        // SAFETY: a NUL-terminated class name that outlives the call.
        if unsafe { FindWindowW(shell.as_ptr(), std::ptr::null()) }.is_null() {
            return zookeepr_testkit::skip_without("taskbar", "no taskbar in this session");
        }
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let tray = start(
            DevMark::default(),
            Arc::new(move |e| seen.lock().unwrap_or_else(|p| p.into_inner()).push(e)),
        )
        .expect("tray");
        assert_ne!(tray.hwnd, 0);
        let mut view = Menu::default().view().clone();
        view.counts = "1 blocked".into();
        view.attention = true;
        tray.show(&view);
        assert!(*tray.shown.get() == view);
        // SAFETY: the tray's own window; sent, so the news is on the icon when it returns.
        unsafe { SendMessageW(tray.hwnd as HWND, WM_SETTINGCHANGE, 0, 0) };
        drop(tray);
        assert!(events.lock().unwrap_or_else(|p| p.into_inner()).is_empty());
    }

    /// The registry value IO round-trips under a test-only key, never the real Run key.
    #[test]
    fn run_value_round_trip() {
        let key = "Software\\zookeepr-test";
        let name = format!("run-{}", std::process::id());
        let data = "\"C:\\zk\\zookeepr-app.exe\" --background";
        assert_eq!(sys_reg_get(key, &name).expect("absent"), None);
        sys_reg_set(key, &name, data).expect("set");
        assert_eq!(sys_reg_get(key, &name).expect("get").as_deref(), Some(data));
        sys_reg_delete(key, &name).expect("delete");
        assert_eq!(sys_reg_get(key, &name).expect("gone"), None);
        sys_reg_delete(key, &name).expect("deleting again is fine");
    }
}
