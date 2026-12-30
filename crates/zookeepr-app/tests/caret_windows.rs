//! AC-TERM-39: the system caret of the real app's window, as another process sees it and as Windows places the clipboard
//! history, the emoji panel and voice typing by it. On the desktop the tests run on, which nobody sees; the panels themselves
//! are by hand (MAN-CARET), and so is another scale: `caret_rect` in the vendored platform crate has its pixels. It touches no clipboard: that one is the user's.
#![cfg(windows)]
#![allow(unsafe_code)]

use std::process::{Child, Stdio};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, SetKeyboardState, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LSHIFT, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GUI_CARETBLINKING, GUITHREADINFO, GetGUIThreadInfo, GetWindowThreadProcessId, PostMessageW, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, WM_CHAR, WM_KEYDOWN,
};
use zookeepr_testkit::sys_windows::top_windows;
use zookeepr_testkit::{Instance, PATIENCE, wait_for};

/// The app, killed on drop.
struct App(Child);

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Window {
    hwnd: HWND,
    thread: u32,
}

/// `[left, top, right, bottom]` in the client area's pixels.
type Rect = [i32; 4];

impl Window {
    fn of(app: &App) -> Window {
        // SAFETY: a predefined context, for this thread alone. Rectangles are then in real pixels.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let pid = app.0.id();
        let hwnd = wait_for("the window", PATIENCE, || {
            top_windows(pid, "Zed::Window").first().copied()
        });
        // SAFETY: a window handle; no process id is asked for.
        let thread = unsafe { GetWindowThreadProcessId(hwnd, null_mut()) };
        Window { hwnd, thread }
    }

    /// Where the system caret of the app stands, if it has one. It is never shown.
    fn caret(&self) -> Option<Rect> {
        // SAFETY: plain data, for which zeros are valid.
        let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
        info.cbSize = size_of::<GUITHREADINFO>() as u32;
        // SAFETY: a thread id and a struct with its size.
        assert_ne!(unsafe { GetGUIThreadInfo(self.thread, &raw mut info) }, 0, "its thread");
        assert_eq!(info.flags & GUI_CARETBLINKING, 0, "it is seen");
        let RECT {
            left,
            top,
            right,
            bottom,
        } = info.rcCaret;
        (!info.hwndCaret.is_null()).then(|| {
            assert_eq!(info.hwndCaret, self.hwnd);
            [left, top, right, bottom]
        })
    }

    fn caret_when(&self, what: &str, there: impl Fn(Rect) -> bool) -> Rect {
        let end = Instant::now() + PATIENCE;
        loop {
            match self.caret() {
                Some(at) if there(at) => return at,
                other if Instant::now() > end => panic!("{what}: it is at {other:?}"),
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }

    /// The same, once it has stood there for a quarter of a second.
    fn caret_at_rest(&self, what: &str, there: impl Fn(Rect) -> bool) -> Rect {
        let mut since = (None, Instant::now());
        wait_for(what, PATIENCE, || {
            let now = self.caret().filter(|at| there(*at));
            if now != since.0 {
                since = (now, Instant::now());
            }
            now.filter(|_| since.1.elapsed() >= Duration::from_millis(250))
        })
    }

    /// `act` with the app's queue of input, as if it were this thread's.
    fn attached(&self, act: impl FnOnce()) {
        // SAFETY: the id of this thread and of the app's.
        let me = unsafe { GetCurrentThreadId() };
        // SAFETY: as above; undone below.
        assert_ne!(unsafe { AttachThreadInput(me, self.thread, 1) }, 0, "attach");
        act();
        // SAFETY: as above.
        unsafe { AttachThreadInput(me, self.thread, 0) };
    }

    /// `key` with the keys `held`, without a scan code, as a program types for the user; they are held until `done`.
    fn press<T>(&self, held: &[u16], key: u16, done: impl FnOnce() -> T) -> T {
        let mut out = None;
        self.attached(|| {
            let mut keys = [0u8; 256];
            for key in held {
                keys[usize::from(*key)] = 0x80;
            }
            // SAFETY: 256 bytes, as it reads.
            assert_ne!(unsafe { SetKeyboardState(keys.as_ptr()) }, 0, "the keys held");
            // SAFETY: a key message without pointers to a window of the app.
            unsafe { PostMessageW(self.hwnd, WM_KEYDOWN, usize::from(key), 1) };
            out = Some(done());
            // SAFETY: as above.
            unsafe { SetKeyboardState([0u8; 256].as_ptr()) };
        });
        out.expect("it was done")
    }

    fn focus(&self, on: bool) {
        let to = if on { self.hwnd } else { null_mut() };
        self.attached(|| {
            // SAFETY: a window of the attached thread, or none.
            unsafe { SetFocus(to) };
        });
    }
}

fn near(a: Rect, b: Rect) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1)
}

/// AC-TERM-39: it stands on the cell of the terminal's cursor, also of a hidden one, and in the palette's field; it follows
/// to another tab, along a typed text and to another display, and is gone while the keyboard is elsewhere.
#[test]
fn ac_term_39_the_system_caret_stands_where_the_text_cursor_does() {
    // The last to go: it looks for what is left running.
    let inst = Instance::builder().build();
    let mut app = inst.command(zookeepr_testkit::bin("zookeepr-app"));
    let app = App(app
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("zookeepr-app"));
    inst.project();
    let window = Window::of(&app);
    let tab = |name: &str, cursor: &str| {
        let screen = inst.path(&format!("{name}.screen"));
        // Its cursor is hidden, as agents have it.
        std::fs::write(&screen, format!("\x1b[2J\x1b[Htext\x1b[?25l\x1b[{cursor}H")).expect("the screen");
        let emit = inst.helper("zk-emit");
        let argv = [
            emit.to_str().expect("UTF-8"),
            "--screen",
            screen.to_str().expect("UTF-8"),
        ];
        inst.cli()
            .args(["terminal", "new", "--focus", "--"])
            .args(argv)
            .run()
            .assert_ok();
    };

    tab("home", "1;1");
    window.focus(true);
    // Before the program has cleared the screen it may be elsewhere.
    let home = window.caret_at_rest("the caret of the terminal", |_| true);
    let [left, top, right, bottom] = home;
    assert!(right - left > 4 && bottom - top > right - left, "a cell: {home:?}");
    tab("far", "11;41");
    let far = window.caret_when("the caret of the second tab", |at| at[1] > top + 9 * (bottom - top));
    // Of the same cell, but for the rounding.
    let half = [0, 1, 2, 3].map(|edge| {
        let start = if edge % 2 == 0 { home[edge % 2] } else { home[1] };
        let size = if edge < 2 { 0 } else { home[edge] - home[edge - 2] };
        start + (far[edge % 2] - start) / 2 + size
    });
    tab("half", "6;21");
    window.caret_when("the caret of the third tab", |at| near(at, half));

    let field = window.press(&[VK_CONTROL, VK_LCONTROL, VK_SHIFT, VK_LSHIFT], u16::from(b'P'), || {
        // It slides in.
        window.caret_at_rest("the caret of the palette", |at| !near(at, half))
    });
    for letter in "wide".chars() {
        // SAFETY: a character for a window of the app.
        unsafe { PostMessageW(window.hwnd, WM_CHAR, letter as usize, 1) };
    }
    window.caret_when("the caret behind the text", |at| {
        at[0] > field[0] + 8 && at[1] == field[1]
    });
    let back = window.press(&[], VK_ESCAPE, || {
        window.caret_when("the terminal's caret again", |at| near(at, half))
    });

    window.focus(false);
    wait_for("no caret without the keyboard", PATIENCE, || {
        window.caret().is_none().then_some(())
    });
    window.focus(true);
    window.caret_when("the caret with the keyboard", |at| at == back);

    let displays = zookeepr_app::display_sys::desktop().expect("Windows says it").displays;
    let [left, top, right, bottom] = displays.last().expect("a display").bounds;
    let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    // SAFETY: a window of the app and a place.
    unsafe { SetWindowPos(window.hwnd, null_mut(), left + 40, top + 40, 0, 0, flags) };
    window.caret_when("the caret on the last display", |at| {
        let mut screen = POINT { x: at[0], y: at[1] };
        // SAFETY: a window handle and a writable point.
        unsafe { ClientToScreen(window.hwnd, &raw mut screen) };
        near(at, back) && (left..right).contains(&screen.x) && (top..bottom).contains(&screen.y)
    });
}
