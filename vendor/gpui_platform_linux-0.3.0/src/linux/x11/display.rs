use anyhow::Context as _;
use uuid::Uuid;
use x11rb::{
    connection::Connection as _,
    protocol::{
        randr::{self, ConnectionExt as _},
        xproto::{self, ConnectionExt as _},
    },
    xcb_ffi::XCBConnection,
};

use gpui::{Bounds, DisplayId, Pixels, PlatformDisplay, Point, Size, point, px, size};

#[derive(Debug)]
pub(crate) struct X11Display {
    x_screen_index: usize,
    bounds: Bounds<Pixels>,
    uuid: Uuid,
    /// zookeepr patch: the whole screen, or the work area of one of its monitors ([`X11Display::at`]).
    visible_bounds: Bounds<Pixels>,
}

impl X11Display {
    pub(crate) fn new(
        xcb: &XCBConnection,
        scale_factor: f32,
        x_screen_index: usize,
    ) -> anyhow::Result<Self> {
        let screen = xcb
            .setup()
            .roots
            .get(x_screen_index)
            .with_context(|| format!("No screen found with index {x_screen_index}"))?;
        let bounds = Bounds {
            origin: Default::default(),
            size: Size {
                width: px(screen.width_in_pixels as f32 / scale_factor),
                height: px(screen.height_in_pixels as f32 / scale_factor),
            },
        };
        Ok(Self {
            x_screen_index,
            bounds,
            uuid: Uuid::from_bytes([0; 16]),
            visible_bounds: bounds,
        })
    }

    /// zookeepr patch: the display with the work area of the monitor at `at`, else of the primary one.
    pub(crate) fn at(
        mut self,
        xcb: &XCBConnection,
        at: Option<Point<Pixels>>,
        scale_factor: f32,
    ) -> Self {
        let screen = xcb.setup().roots.get(self.x_screen_index);
        let area = screen.and_then(|screen| work_area(xcb, screen.root, scale_factor, at));
        self.visible_bounds = area.unwrap_or(self.visible_bounds);
        self
    }
}

/// zookeepr patch: what panels leave free (`_NET_WORKAREA`, one rectangle around all monitors) of the monitor at
/// `at`, else of the primary one.
fn work_area(
    xcb: &XCBConnection,
    root: xproto::Window,
    scale_factor: f32,
    at: Option<Point<Pixels>>,
) -> Option<Bounds<Pixels>> {
    let area = |x: i32, y: i32, width: i32, height: i32| Bounds {
        origin: point(px(x as f32 / scale_factor), px(y as f32 / scale_factor)),
        size: size(
            px(width as f32 / scale_factor),
            px(height as f32 / scale_factor),
        ),
    };
    let monitors = xcb.randr_get_monitors(root, true).ok()?.reply().ok()?.monitors;
    let place = |monitor: &randr::MonitorInfo| {
        area(
            monitor.x.into(),
            monitor.y.into(),
            monitor.width.into(),
            monitor.height.into(),
        )
    };
    let under = at.and_then(|at| monitors.iter().find(|monitor| place(monitor).contains(&at)));
    let monitor = under
        .or_else(|| monitors.iter().find(|monitor| monitor.primary))
        .or_else(|| monitors.first())
        .map(place)?;
    let free = (|| {
        let name = xcb.intern_atom(true, b"_NET_WORKAREA").ok()?.reply().ok()?.atom;
        let reply = xcb
            .get_property(false, root, name, xproto::AtomEnum::CARDINAL, 0, 4)
            .ok()?;
        let area: Vec<i32> = reply.reply().ok()?.value32()?.map(|n| n as i32).collect();
        <[i32; 4]>::try_from(area).ok()
    })();
    Some(match free {
        Some([x, y, width, height]) => monitor.intersect(&area(x, y, width, height)),
        None => monitor,
    })
}

impl PlatformDisplay for X11Display {
    // An X screen spans every monitor, so it has no single refresh rate.
    fn refresh_interval(&self) -> Option<std::time::Duration> {
        None
    }

    fn id(&self) -> DisplayId {
        DisplayId::new(self.x_screen_index as u64)
    }

    fn uuid(&self) -> anyhow::Result<Uuid> {
        Ok(self.uuid)
    }

    fn bounds(&self) -> Bounds<Pixels> {
        self.bounds
    }

    // zookeepr patch.
    fn visible_bounds(&self) -> Bounds<Pixels> {
        self.visible_bounds
    }
}
