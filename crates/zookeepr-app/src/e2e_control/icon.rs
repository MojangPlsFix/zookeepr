//! The driven app's tray icon: a record that it is there, and on Linux with a session bus the real StatusNotifierItem.

use std::cell::Cell;
use std::rc::Rc;

use crate::tray_sys::{Handle, Icon};
use crate::ui::tray::Mailbox;
use crate::vm::close::TrayHost;
use crate::vm::tray::menu::View;

/// Dropped when the app exits through the tray lifecycle.
pub(super) struct Driven {
    real: Option<Handle>,
    exited: Rc<Cell<bool>>,
}

impl Icon for Driven {
    fn show(&self, view: &View) {
        if let Some(real) = &self.real {
            real.show(view);
        }
    }
}

impl Drop for Driven {
    fn drop(&mut self) {
        self.exited.set(true);
    }
}

/// The real tray when a session bus is given (Linux): `None` for the recorded one.
#[cfg(target_os = "linux")]
fn real(mailbox: &Mailbox) -> Option<Result<Option<Handle>, String>> {
    std::env::var_os("DBUS_SESSION_BUS_ADDRESS")
        .filter(|v| !v.is_empty())
        .map(|_| crate::tray_sys::start(crate::vm::dev_mark::DevMark::default(), mailbox.sink()))
}

#[cfg(not(target_os = "linux"))]
fn real(_: &Mailbox) -> Option<Result<Option<Handle>, String>> {
    None
}

/// The tray host, the kind of the icon as a query names it, and the icon.
pub(super) fn start(mailbox: &Mailbox, exited: Rc<Cell<bool>>) -> (TrayHost, &'static str, Driven) {
    let (host, kind, real) = match real(mailbox) {
        Some(Ok(Some(handle))) => (TrayHost::Present, "sni", Some(handle)),
        Some(Ok(None)) => (TrayHost::Absent, "sni", None),
        Some(Err(e)) => {
            tracing::error!(error = e, "no tray icon, closing the window quits");
            (TrayHost::Absent, "sni", None)
        }
        None => (TrayHost::Present, "recorded", None),
    };
    (host, kind, Driven { real, exited })
}
