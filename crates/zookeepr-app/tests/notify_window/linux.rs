//! An X11 screen of its own with two monitors side by side, a panel at its lower edge, and a session bus with a notification server.

use std::io::Read as _;
use std::process::{Child, Command, Stdio};

use x11rb::connection::Connection as _;
use x11rb::protocol::randr::{ConnectionExt as _, MonitorInfo, Rotation, SetConfig};
use x11rb::protocol::xproto::{
    AtomEnum, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ConnectionExt as _, CreateWindowAux, MOTION_NOTIFY_EVENT,
    MapState, PropMode, Window, WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use zookeepr_testkit::bus::FakeSessionBus;

use crate::Rect;

/// The monitors, and what the panel leaves of the screen.
pub const MONITORS: [Rect; 2] = [[0, 0, 1_280, 800], [1_280, 0, 2_560, 800]];
const WORK: Rect = [0, 0, 2_560, 760];

pub struct Screen {
    pub x: RustConnection,
    pub root: Window,
    bus: FakeSessionBus,
    pub display: String,
    _server: Server,
}

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Screen {
    pub fn start() -> Result<Screen, String> {
        Screen::with(&MONITORS)
    }

    /// With the first of [`MONITORS`] alone, or both.
    pub fn with(monitors: &[Rect]) -> Result<Screen, String> {
        Screen::on(&["-displayfd", "1"], monitors)
    }

    /// Both, on this number.
    pub fn at(display: &str) -> Result<Screen, String> {
        Screen::on(&[display, "-displayfd", "1"], &MONITORS)
    }

    fn on(number: &[&str], monitors: &[Rect]) -> Result<Screen, String> {
        let wide = monitors.iter().map(|monitor| monitor[2]).max().expect("a monitor");
        // As in `smoke_identity.rs`: the display's number comes on stdout.
        let started = Command::new("Xvfb")
            .args(number)
            .args(["-screen", "0", &format!("{wide}x800x24")])
            .args(["-nolisten", "tcp", "-nolisten", "unix"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut child = started.map_err(|e| format!("Xvfb cannot start: {e}"))?;
        let mut stdout = child.stdout.take().expect("piped");
        let server = Server(child);
        let (mut number, mut byte) = (String::new(), [0u8; 1]);
        while stdout.read(&mut byte).expect("Xvfb -displayfd") == 1 && byte[0] != b'\n' {
            number.push(char::from(byte[0]));
        }
        let display = format!(":{number}");
        let (x, screen) = x11rb::connect(Some(&display)).expect("connect to Xvfb");
        let root = x.setup().roots[screen].root;
        let screen = Screen {
            x,
            root,
            bus: FakeSessionBus::start().expect("dbus-daemon"),
            display,
            _server: server,
        };
        let area = WORK.map(|v| v.cast_unsigned());
        let name = screen.atom("_NET_WORKAREA");
        screen
            .x
            .change_property32(PropMode::REPLACE, root, name, AtomEnum::CARDINAL, &area)
            .expect("the work area")
            .check()
            .expect("the work area");
        // The first takes the output, as `xrandr --setmonitor` splits a wide screen: else the server keeps one for the whole.
        let asked = screen.x.randr_get_screen_resources(root).expect("ask");
        let output = asked.reply().expect("the outputs").outputs;
        for (monitor, name) in monitors.iter().zip(["zk-left", "zk-right"]) {
            let monitor = MonitorInfo {
                name: screen.atom(name),
                primary: monitor[0] == 0,
                automatic: false,
                x: monitor[0] as i16,
                y: 0,
                width: 1_280,
                height: 800,
                width_in_millimeters: 338,
                height_in_millimeters: 211,
                outputs: if monitor[0] == 0 { output.clone() } else { Vec::new() },
            };
            let set = screen.x.randr_set_monitor(root, monitor).expect("a monitor");
            set.check().expect("a monitor");
        }
        Ok(screen)
    }

    pub fn displays(&self) -> usize {
        MONITORS.len()
    }

    pub fn work_of(&self, display: usize) -> Rect {
        let [left, top, right, _] = MONITORS[display];
        [left, top, right, WORK[3]]
    }

    /// He types into a window there with the pointer on the other monitor, or, the last time, only the pointer is there.
    pub fn work_on(&self, display: usize, time: usize) {
        let name = self.atom("_NET_ACTIVE_WINDOW");
        let pointer = if time == 2 {
            self.x
                .delete_property(self.root, name)
                .expect("no window")
                .check()
                .expect("no window");
            display
        } else {
            let window = self.x.generate_id().expect("an id");
            let (left, class) = (MONITORS[display][0] as i16 + 100, WindowClass::INPUT_OUTPUT);
            let new = CreateWindowAux::new();
            let made = self
                .x
                .create_window(0, window, self.root, left, 100, 400, 300, 0, class, 0, &new);
            made.expect("a window").check().expect("a window");
            let (mode, kind) = (PropMode::REPLACE, AtomEnum::WINDOW);
            let set = self.x.change_property32(mode, self.root, name, kind, &[window]);
            set.expect("the active window").check().expect("the active window");
            1 - display
        };
        let (x, y) = (MONITORS[pointer][0] as i16 + 640, 300);
        let moved = self.x.warp_pointer(x11rb::NONE, self.root, 0, 0, 0, 0, x, y);
        moved.expect("the pointer").check().expect("the pointer");
    }

    pub fn atom(&self, name: &str) -> u32 {
        let asked = self.x.intern_atom(false, name.as_bytes()).expect("an atom");
        asked.reply().expect("an atom").atom
    }

    /// The second monitor is unplugged, as a desktop tells X11 of it: the screen is as large as what is left.
    pub fn unplug(&self) {
        let name = self.atom("zk-right");
        let gone = self.x.randr_delete_monitor(self.root, name).expect("a monitor");
        gone.check().expect("a monitor");
        let work = [0, 0, MONITORS[0][2], WORK[3]].map(|v| v.cast_unsigned());
        let (mode, name, kind) = (PropMode::REPLACE, self.atom("_NET_WORKAREA"), AtomEnum::CARDINAL);
        let set = self.x.change_property32(mode, self.root, name, kind, &work);
        set.expect("the work area").check().expect("the work area");
        let all = self
            .x
            .randr_get_screen_resources(self.root)
            .expect("ask")
            .reply()
            .expect("the screen");
        // A screen gets smaller only while no monitor of the server's own reaches beyond.
        let (crtc, time) = (all.crtcs[0], x11rb::CURRENT_TIME);
        let off = self
            .x
            .randr_set_crtc_config(crtc, time, time, 0, 0, 0, Rotation::ROTATE0, &[]);
        let off = off.expect("the monitor").reply().expect("the monitor");
        assert_eq!(off.status, SetConfig::SUCCESS);
        let sized = self.x.randr_set_screen_size(self.root, 1_280, 800, 338, 211);
        sized.expect("the screen").check().expect("the screen");
    }

    /// The app's own window, larger than those GPUI has for itself.
    pub fn shown(&self) -> Option<Window> {
        let tree = self.x.query_tree(self.root).expect("ask").reply().expect("the tree");
        tree.children.into_iter().find(|window| {
            let is = self.x.get_window_attributes(*window).expect("ask").reply();
            let [left, _, right, _] = self.rect(*window);
            right - left > 400 && is.is_ok_and(|is| !is.override_redirect && is.map_state == MapState::VIEWABLE)
        })
    }

    pub fn env(&self) -> Vec<(String, String)> {
        vec![("DISPLAY".to_owned(), self.display.clone()), self.bus.env()]
    }

    /// The window no window manager has a say in, which only this one is.
    pub fn notices(&self, _pid: u32) -> Option<Window> {
        let tree = self
            .x
            .query_tree(self.root)
            .expect("the tree")
            .reply()
            .expect("the tree");
        tree.children.into_iter().find(|window| {
            let asked = self.x.get_window_attributes(*window).expect("ask");
            asked
                .reply()
                .is_ok_and(|is| is.override_redirect && is.map_state == MapState::VIEWABLE)
        })
    }

    /// Empty once it is gone.
    pub fn rect(&self, window: Window) -> Rect {
        let Ok(at) = self.x.get_geometry(window).expect("ask").reply() else {
            return [0; 4];
        };
        let (x, y) = (i32::from(at.x), i32::from(at.y));
        [x, y, x + i32::from(at.width), y + i32::from(at.height)]
    }

    pub fn work_area(&self, window: Window) -> Rect {
        self.work_of(usize::from(self.rect(window)[0] >= MONITORS[1][0]))
    }

    pub fn scale(&self, _: Window) -> f32 {
        1.0
    }

    pub fn focus(&self, _pid: u32) -> Window {
        self.x.get_input_focus().expect("ask").reply().expect("the focus").focus
    }

    /// The desktop was told of none.
    pub fn assert_passive(&self, _: Window) {
        assert_eq!(self.bus.notify_calls(), []);
    }

    pub fn click(&self, window: Window, x: i32, y: i32) {
        let [left, top, ..] = self.rect(window);
        let (x, y) = ((left + x) as i16, (top + y) as i16);
        for (event, detail) in [
            (MOTION_NOTIFY_EVENT, 0),
            (BUTTON_PRESS_EVENT, 1),
            (BUTTON_RELEASE_EVENT, 1),
        ] {
            self.x
                .xtest_fake_input(event, detail, 0, self.root, x, y, 0)
                .expect("a click")
                .check()
                .expect("a click");
        }
    }

    pub fn assert_gone(&self, window: Window) {
        zookeepr_testkit::wait_for("its end", zookeepr_testkit::PATIENCE, || {
            self.x.get_geometry(window).expect("ask").reply().is_err().then_some(())
        });
        assert_eq!(self.bus.notify_calls(), []);
    }
}
