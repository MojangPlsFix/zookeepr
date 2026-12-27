//! Windows' notice of a new network address, posted to the tray's window: a server that waits for its next attempt is
//! then tried at once ([`super::TrayEvent::SystemBack`]). Nothing is polled.

#![allow(unsafe_code)]

use windows_sys::Win32::Foundation::{HANDLE, HWND};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    CancelMibChangeNotify2, MIB_NOTIFICATION_TYPE, MIB_UNICASTIPADDRESS_ROW, MibAddInstance,
    NotifyUnicastIpAddressChange,
};
use windows_sys::Win32::Networking::WinSock::AF_UNSPEC;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Posted to the window for every new address.
pub(super) const WM_NETWORK: u32 = WM_APP + 3;

/// The notice, until it is dropped.
pub(super) struct Watch(HANDLE);

/// Windows calls it on a thread of its own; `context` is the window.
unsafe extern "system" fn address_changed(
    context: *const core::ffi::c_void,
    _row: *const MIB_UNICASTIPADDRESS_ROW,
    kind: MIB_NOTIFICATION_TYPE,
) {
    // A new address alone: the others tell of one that renews or goes.
    if kind == MibAddInstance {
        // SAFETY: posting is allowed from any thread; a window that is gone is an error, which is ignored.
        unsafe { PostMessageW(context as HWND, WM_NETWORK, 0, 0) };
    }
}

impl Watch {
    /// Tells `window` of new addresses; `None`, with a line in the log, where Windows refuses.
    pub(super) fn start(window: HWND) -> Option<Watch> {
        let mut handle = std::ptr::null_mut();
        // SAFETY: the callback uses its context as a window handle only, and `handle` is written before the call returns.
        let failed = unsafe {
            NotifyUnicastIpAddressChange(AF_UNSPEC, Some(address_changed), window.cast(), false, &mut handle)
        };
        if failed != 0 {
            tracing::warn!(error = failed, "a new network address is not noticed");
            return None;
        }
        Some(Watch(handle))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: the handle of a successful registration, cancelled once.
        unsafe { CancelMibChangeNotify2(self.0) };
    }
}
