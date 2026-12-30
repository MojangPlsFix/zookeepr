//! An X11 screen of its own, with a panel at its lower edge, and a session bus with a notification server.

use std::io::Read as _;
use std::process::{Child, Command, Stdio};

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    AtomEnum, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ConnectionExt as _, MOTION_NOTIFY_EVENT, MapState, PropMode,
    Window,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use zookeepr_testkit::bus::FakeSessionBus;

use crate::Rect;

/// What the panel leaves.
const WORK: Rect = [0, 0, 1280, 760];

pub struct Screen {
    x: RustConnection,
    root: Window,
    bus: FakeSessionBus,
    display: String,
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
        // As in `smoke_identity.rs`: the display's number comes on stdout.
        let started = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", "1280x800x24"])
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
        Ok(screen)
    }

    fn atom(&self, name: &str) -> u32 {
        let asked = self.x.intern_atom(false, name.as_bytes()).expect("an atom");
        asked.reply().expect("an atom").atom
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

    pub fn work_area(&self, _: Window) -> Rect {
        WORK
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
        assert!(self.x.get_geometry(window).expect("ask").reply().is_err());
        assert_eq!(self.bus.notify_calls(), []);
    }
}
