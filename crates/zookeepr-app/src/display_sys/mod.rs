//! Asks the system for its displays, the window in front and the pointer (AC-NOTIF-27), also from the tray, where the app has no
//! connection to the display. Which display follows from that is `vm/display.rs`.

use crate::vm::display::Desktop;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

/// Stands in for the pointer, with no window in front: a file with `x y` (testing/E2E.md §2.10). A hidden desktop of Windows has
/// neither.
#[cfg(feature = "test-hooks")]
const TEST_POINTER: &str = "ZOOKEEPR_TEST_POINTER";

/// None where the system does not say, as on Wayland. Blocking: call it off the UI thread.
pub fn desktop() -> Option<Desktop> {
    let desktop = platform::desktop()?;
    #[cfg(feature = "test-hooks")]
    if let Some(file) = std::env::var_os(TEST_POINTER) {
        let at = std::fs::read_to_string(file).ok()?;
        let (x, y) = at.trim().split_once(' ')?;
        return Some(Desktop {
            front: None,
            pointer: Some((x.parse().ok()?, y.parse().ok()?)),
            ..desktop
        });
    }
    Some(desktop)
}
