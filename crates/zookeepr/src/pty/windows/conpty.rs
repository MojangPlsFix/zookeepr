//! Loading ConPTY: the bundled `conpty\conpty.dll` beside the executable when its `OpenConsole.exe` is there too,
//! else kernel32's inbox entry points.
//!
//! Derived from herdr-core crates/herdr-core/src/platform/windows_pty.rs, Apache-2.0; modified.

use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};

use super::{ClearPc, ClosePc, ConPty, CreatePc, Export, ResizePc, wide};

/// Test hook (E2E-13 b): `inbox` forces the inbox ConPTY, as when the bundle is missing.
pub const CONPTY_HOOK: &str = "ZOOKEEPR_TEST_CONPTY";

pub(super) fn load() -> Result<ConPty, String> {
    if crate::ipc::daemon::hook(CONPTY_HOOK).as_deref() == Some("inbox") {
        tracing::warn!("test hook: using the inbox ConPTY (conpty_inbox, status degraded)");
        return load_inbox();
    }
    let beside = std::env::current_exe()
        .map_err(|error| format!("no executable path: {error}"))
        .and_then(|exe| {
            exe.parent()
                .map(|dir| dir.join("conpty"))
                .ok_or_else(|| "no executable dir".to_owned())
        });
    let result = beside.and_then(|dir| load_bundled(&dir));
    // Debug builds only: test binaries have no `conpty\` beside them, so they use the fetched bundle (build.rs).
    #[cfg(debug_assertions)]
    let result = match (result, option_env!("ZOOKEEPR_CONPTY_DEV_DIR")) {
        (Err(_), Some(dev)) => load_bundled(Path::new(dev)),
        (result, _) => result,
    };
    result.or_else(|why| {
        tracing::warn!(%why, "bundled ConPTY unavailable; using the inbox ConPTY (conpty_inbox, status degraded)");
        load_inbox()
    })
}

fn load_bundled(dir: &Path) -> Result<ConPty, String> {
    let console = dir.join("x64").join("OpenConsole.exe");
    if !console.is_file() {
        return Err(format!("{} is missing", console.display()));
    }
    let dll = dir.join("conpty.dll");
    // SAFETY: `wide` is a NUL-terminated absolute path that outlives the call; the search flags keep conpty.dll's
    // own imports to its directory and System32. A loaded module stays loaded for the life of the process.
    let module = unsafe {
        LoadLibraryExW(
            wide(dll.as_os_str()).as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    if module.is_null() {
        return Err(format!("cannot load {}: {}", dll.display(), io::Error::last_os_error()));
    }
    entry_points(module, false)
}

fn load_inbox() -> Result<ConPty, String> {
    // SAFETY: the name is a NUL-terminated wide string; kernel32 is loaded in every process and never unloaded.
    let module = unsafe { GetModuleHandleW(wide(OsStr::new("kernel32.dll")).as_ptr()) };
    if module.is_null() {
        return Err(format!("kernel32.dll: {}", io::Error::last_os_error()));
    }
    entry_points(module, true)
}

fn entry_points(module: HMODULE, inbox: bool) -> Result<ConPty, String> {
    let get = |name: &std::ffi::CStr| -> Result<Export, String> {
        // SAFETY: `module` is a loaded module that stays loaded; `name` is a NUL-terminated C string.
        unsafe { GetProcAddress(module, name.as_ptr().cast()) }.ok_or_else(|| format!("no {name:?} export"))
    };
    let (create, resize, close) = (
        get(c"CreatePseudoConsole")?,
        get(c"ResizePseudoConsole")?,
        get(c"ClosePseudoConsole")?,
    );
    // Windows' own console has none.
    let clear = get(c"ConptyClearPseudoConsole").ok();
    // SAFETY: these exports have exactly these signatures (consoleapi.h; the clear: conpty-static.h of the bundled
    // version), in conpty.dll as in kernel32.
    unsafe {
        Ok(ConPty {
            create: std::mem::transmute::<Export, CreatePc>(create),
            resize: std::mem::transmute::<Export, ResizePc>(resize),
            close: std::mem::transmute::<Export, ClosePc>(close),
            clear: clear.map(|clear| std::mem::transmute::<Export, ClearPc>(clear)),
            inbox,
        })
    }
}
