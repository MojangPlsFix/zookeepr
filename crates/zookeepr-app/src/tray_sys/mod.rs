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

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub mod windows;

/// What the tray reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// A menu item, or the icon's activation (Open).
    Command(TrayCommand),
    /// The tray host appeared or went away.
    Host(TrayHost),
    /// The user clicked the OS notification with this id (`notify_sys`, M3.U9).
    Toast(u64),
}

/// Receives [`TrayEvent`]s on the tray's own thread.
pub type Sink = Arc<dyn Fn(TrayEvent) + Send + Sync>;

/// A shown tray icon; dropping it removes the icon.
#[cfg(target_os = "linux")]
pub type Handle = linux::Tray;
#[cfg(windows)]
pub type Handle = windows::Tray;

/// Shows the tray icon. `Ok(None)`: no tray host (a bare Linux window manager); the app then quits on close.
#[cfg(target_os = "linux")]
pub fn start(mark: DevMark, sink: Sink) -> Result<Option<Handle>, String> {
    use crate::vm::tray::{Variant, argb, icon_grid};
    let grid = icon_grid(mark)?;
    // SNI hosts draw on the panel, which GNOME, KDE and most bars keep dark.
    linux::start(None, argb(&grid, Variant::White), mark.tray_title(), sink)
}

/// Shows the tray icon. The Windows notification area always exists.
#[cfg(windows)]
pub fn start(mark: DevMark, sink: Sink) -> Result<Option<Handle>, String> {
    windows::start(mark, sink).map(Some)
}
