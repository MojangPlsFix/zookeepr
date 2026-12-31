//! The platform tray icon (M1.U23, D12): Windows `Shell_NotifyIconW` ([`windows`]), Linux StatusNotifierItem over
//! D-Bus ([`linux`]). Both run off the UI thread and report through a [`Sink`]; the menu, icon and every decision
//! come from `vm/tray.rs`.
//!
//! Linux uses `zbus` in blocking mode, already in the tree through GPUI's accesskit, rather than `ksni`: `ksni`'s
//! default feature pulls tokio (banned, deny.toml) and its only other mode adds its own `async-executor` task
//! runtime and `task-local` on top of zbus. Plain zbus adds one parked executor thread for the session connection
//! and two parked threads watching the tray host (watcher owner, host registrations); the `async-io` reactor
//! thread is shared with accesskit's. Windows adds one thread running the icon window's message loop.

use std::sync::Arc;

use crate::vm::close::{TrayCommand, TrayHost};
use crate::vm::dev_mark::DevMark;
use crate::vm::tray::menu::View;

#[cfg(windows)]
mod dark_menu;
#[cfg(target_os = "linux")]
pub mod launcher;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
mod net;
#[cfg(windows)]
#[allow(unsafe_code)]
pub mod taskbar;
#[cfg(windows)]
pub mod windows;

/// What the tray reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// The icon's activation (Open).
    Command(TrayCommand),
    /// A click on the menu row with this id (`vm::tray::menu`).
    Menu(i32),
    /// The tray host appeared or went away.
    Host(TrayHost),
    /// The user clicked the OS notification with this id (`notify_sys`, M3.U9).
    Toast(u64),
    /// The computer woke up or got a network address: a server that waits for its next attempt is tried at once.
    SystemBack,
}

/// Receives [`TrayEvent`]s on the tray's own thread.
pub type Sink = Arc<dyn Fn(TrayEvent) + Send + Sync>;

/// A shown tray icon; dropping it removes the icon. It starts with the menu of an app that knows nothing yet
/// (`Menu::default`).
pub trait Icon {
    /// The icon, its tooltip and its menu say `view` from now on. What `view` leaves as it is costs nothing.
    fn show(&self, view: &View);
}

#[cfg(target_os = "linux")]
pub type Handle = linux::Tray;
#[cfg(windows)]
pub type Handle = windows::Tray;

/// Shows the tray icon, or waits for a tray host to show it in, and whether there is one now: without one (a bare Linux
/// window manager) the app quits on close.
#[cfg(target_os = "linux")]
pub fn start(mark: DevMark, sink: Sink) -> Result<(Handle, TrayHost), String> {
    linux::start(None, mark, sink)
}

/// Shows the tray icon. The Windows notification area always exists.
#[cfg(windows)]
pub fn start(mark: DevMark, sink: Sink) -> Result<(Handle, TrayHost), String> {
    windows::start(mark, sink).map(|tray| (tray, TrayHost::Present))
}
