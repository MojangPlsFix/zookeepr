//! X11: the monitors of RandR, `_NET_WORKAREA`, `_NET_ACTIVE_WINDOW` and the pointer, over a connection of its own that ends with
//! the answer. A Wayland compositor tells none of it, and puts the notification where it says he works.

use x11rb::connection::Connection as _;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _, Window};
use x11rb::rust_connection::RustConnection;

use crate::vm::display::{Desktop, Display, Front, Rect};

pub fn desktop() -> Option<Desktop> {
    // As GPUI chooses: X11 is then the one of XWayland.
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty()) {
        return None;
    }
    let (x, screen) = x11rb::connect(None).ok()?;
    let screen = &x.setup().roots[screen];
    let root = screen.root;
    let work = numbers(&x, root, "_NET_WORKAREA", AtomEnum::CARDINAL.into(), 4);
    let work = work.and_then(|work| <[u32; 4]>::try_from(work).ok()).map(|work| {
        let [left, top, width, height] = work.map(|n| n as i32);
        [left, top, left + width, top + height]
    });
    let monitors = x.randr_get_monitors(root, true).ok()?.reply().ok()?.monitors;
    let displays = monitors.into_iter().map(|monitor| {
        let (left, top) = (i32::from(monitor.x), i32::from(monitor.y));
        let bounds = [
            left,
            top,
            left + i32::from(monitor.width),
            top + i32::from(monitor.height),
        ];
        Display {
            id: monitor.name.into(),
            bounds,
            // One rectangle around all monitors.
            work: work.and_then(|work| both(bounds, work)).unwrap_or(bounds),
            primary: monitor.primary,
            whole: screen.width_in_pixels.into(),
        }
    });
    let pointer = x.query_pointer(root).ok().and_then(|asked| asked.reply().ok());
    Some(Desktop {
        displays: displays.collect(),
        front: front(&x, root),
        pointer: pointer.map(|at| (at.root_x.into(), at.root_y.into())),
    })
}

/// What two rectangles have in common.
fn both(a: Rect, b: Rect) -> Option<Rect> {
    let common = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (common[0] < common[2] && common[1] < common[3]).then_some(common)
}

fn atom(x: &RustConnection, name: &str) -> Option<Atom> {
    Some(x.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom)
}

/// The first `count` numbers of the property `name`.
fn numbers(x: &RustConnection, window: Window, name: &str, kind: Atom, count: u32) -> Option<Vec<u32>> {
    let asked = x.get_property(false, window, atom(x, name)?, kind, 0, count);
    Some(asked.ok()?.reply().ok()?.value32()?.collect())
}

/// The active window, unless it is the desktop or a panel.
fn front(x: &RustConnection, root: Window) -> Option<Front> {
    let active = numbers(x, root, "_NET_ACTIVE_WINDOW", AtomEnum::WINDOW.into(), 1)?;
    let window = *active.first()?;
    let kinds = numbers(x, window, "_NET_WM_WINDOW_TYPE", AtomEnum::ATOM.into(), 8).unwrap_or_default();
    for shell in ["_NET_WM_WINDOW_TYPE_DESKTOP", "_NET_WM_WINDOW_TYPE_DOCK"] {
        if kinds.contains(&atom(x, shell)?) {
            return None;
        }
    }
    let size = x.get_geometry(window).ok()?.reply().ok()?;
    let at = x.translate_coordinates(window, root, 0, 0).ok()?.reply().ok()?;
    let (left, top) = (i32::from(at.dst_x), i32::from(at.dst_y));
    Some(Front {
        class: String::new(),
        bounds: [left, top, left + i32::from(size.width), top + i32::from(size.height)],
    })
}
