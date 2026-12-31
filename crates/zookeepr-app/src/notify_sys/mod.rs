//! OS notifications IO (M3.U9, D30): Windows toasts under the app's AppUserModelID ([`windows`]), Linux
//! `org.freedesktop.Notifications` over D-Bus ([`linux`]). Each works on a thread of its own and reports a click
//! as [`TrayEvent::Toast`] through the tray's [`Sink`], which wakes the UI thread. No decisions live here: payloads,
//! the route and click targets are `vm/attention.rs`, the encodings and the Huddle image `vm/toast.rs`.
//!
//! Neither platform adds a dependency to the tree: Linux uses the tray's blocking `zbus`; Windows uses the `windows`
//! crate's WinRT projection with the version and features GPUI's Windows platform already builds.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use crate::tray_sys::{Sink, TrayEvent};
use crate::vm::attention::{Order, Route};
use crate::vm::toast::HUDDLE_PNG;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub mod windows;

/// Called with a toast's id when the user clicks it, on a platform thread.
pub type Clicks = std::sync::Arc<dyn Fn(u64) + Send + Sync>;

/// The Huddle image's file name, in the app state dir.
pub const ICON_FILE: &str = "zookeepr-toast.png";

/// Writes the embedded Huddle image into `dir` (unless it already holds exactly that) and returns its path.
pub fn write_icon(dir: &Path) -> io::Result<PathBuf> {
    let png = HUDDLE_PNG;
    let path = dir.join(ICON_FILE);
    if std::fs::read(&path).is_ok_and(|old| old == png) {
        return Ok(path);
    }
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{ICON_FILE}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, png)?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

/// How long an app that goes waits for its toasts to go: a desktop that does not answer holds nobody up.
const LAST_WAIT: Duration = Duration::from_millis(500);

/// The platform's notifications: orders for its thread, which parks for the life of the app.
pub struct Handle {
    orders: mpsc::Sender<Task>,
    route: Route,
}

/// An order, and who is told when it is done.
type Task = (Order, Option<mpsc::Sender<()>>);

impl Handle {
    pub fn route(&self) -> Route {
        self.route
    }

    /// Queues `order`; the last one ([`Order::WithdrawAll`]) is waited for.
    pub fn carry_out(&self, order: Order) {
        let last = order == Order::WithdrawAll;
        let (told, done) = mpsc::channel();
        // The thread only ends with what it needs to show anything, which it logged.
        if self.orders.send((order, last.then_some(told))).is_ok() && last {
            let _ = done.recv_timeout(LAST_WAIT);
        }
    }
}

/// Starts the platform's notifications with the Huddle image written into `state_dir`. A click on toast `id`
/// reaches `sink` as `TrayEvent::Toast(id)`.
#[cfg(target_os = "linux")]
pub fn start(state_dir: &Path, sink: Sink) -> Result<Handle, String> {
    let icon = write_icon(state_dir).map_err(|e| format!("{}: {e}", state_dir.join(ICON_FILE).display()))?;
    let uri = crate::vm::toast::file_uri(&icon.to_string_lossy());
    linux::start(None, uri, clicks(sink))
}

/// Starts the platform's notifications: the release's `icons\zookeepr-toast.png` beside the executable when
/// present, else the Huddle image written into `state_dir`. A click on toast `id` reaches `sink` as
/// `TrayEvent::Toast(id)`.
#[cfg(windows)]
pub fn start(state_dir: &Path, sink: Sink) -> Result<Handle, String> {
    let shipped = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("icons").join(ICON_FILE)))
        .filter(|p| p.is_file());
    let icon = match shipped {
        Some(icon) => icon,
        None => write_icon(state_dir).map_err(|e| format!("{}: {e}", state_dir.join(ICON_FILE).display()))?,
    };
    let own_home = std::env::var_os("ZOOKEEPR_HOME").is_some_and(|home| !home.is_empty());
    let group = crate::vm::toast::group(&state_dir.to_string_lossy());
    windows::start(&icon, own_home, &group, clicks(sink))
}

/// The click callback the platform threads call with a toast id.
fn clicks(sink: Sink) -> Clicks {
    std::sync::Arc::new(move |id| sink(TrayEvent::Toast(id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The image lands in the state dir once; a second start with the same image leaves the file alone.
    #[test]
    fn write_icon_writes_once() {
        let dir = std::env::temp_dir().join(format!("zk-toast-icon-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = write_icon(&dir).expect("write");
        assert_eq!(path, dir.join(ICON_FILE));
        let png = std::fs::read(&path).expect("read");
        assert_eq!(&png[..4], b"\x89PNG");
        // An old time, which a rewrite could not keep (two writes in one test can share a coarse timestamp).
        let before = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1);
        let file = std::fs::File::options().write(true).open(&path).expect("open");
        file.set_modified(before).expect("set mtime");
        drop(file);
        std::fs::write(dir.join("marker"), b"").expect("marker");
        assert_eq!(write_icon(&dir).expect("again"), path);
        assert_eq!(
            std::fs::metadata(&path).and_then(|m| m.modified()).expect("mtime"),
            before
        );
        let names: Vec<_> = std::fs::read_dir(&dir)
            .expect("dir")
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names.len(), 2, "no temp file left: {names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
