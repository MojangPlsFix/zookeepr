//! AC-TERM-39: the system caret of the real app's window, as another process sees it and as Windows places the clipboard
//! history, the emoji panel and voice typing by it. On the desktop the tests run on, which nobody sees; the panels themselves
//! are by hand (MAN-CARET), and so is another scale: `caret_rect` in the vendored platform crate has its pixels. It touches no clipboard: that one is the user's.
#![cfg(windows)]
#![allow(unsafe_code)]

use std::process::{Child, Stdio};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenThread, ResumeThread, SuspendThread, THREAD_SUSPEND_RESUME,
};
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, SetKeyboardState, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LSHIFT, VK_RETURN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GUI_CARETBLINKING, GUITHREADINFO, GetGUIThreadInfo, GetWindowThreadProcessId, PostMessageW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageW, SetWindowPos, WM_ACTIVATE, WM_CHAR, WM_KEYDOWN,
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

/// The app's thread stands still until this is dropped.
struct Frozen(HANDLE);

impl Drop for Frozen {
    fn drop(&mut self) {
        // SAFETY: the handle `freeze` opened, closed once.
        unsafe {
            ResumeThread(self.0);
            CloseHandle(self.0);
        }
    }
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

    /// The app draws nothing and takes nothing for a while, as when the computer is busy; what is typed waits in its queue.
    fn freeze(&self) -> Frozen {
        // SAFETY: the id of the thread that owns the window.
        let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, self.thread) };
        assert!(!thread.is_null(), "its thread");
        // SAFETY: a thread of the app, not of this process; resumed on drop.
        unsafe { SuspendThread(thread) };
        Frozen(thread)
    }

    fn focus(&self, on: bool) {
        let to = if on { self.hwnd } else { null_mut() };
        self.attached(|| {
            // SAFETY: a window of the attached thread, or none.
            unsafe { SetFocus(to) };
        });
    }
}

/// Lines typed amid everything; 600 of them went through with every core busy twice over (2026-12-31).
const ROUNDS: usize = 24;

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

/// AC-TERM-40: whatever comes between two keys, every key arrives, once, in its order and in the terminal it was typed in: the
/// window loses the keyboard and gets it back, another tab notifies, a tab opens behind or wants to the front, the window gets
/// another size or stands still for a second. A program in the tab writes down what it gets.
#[test]
fn ac_term_40_every_key_arrives_whatever_comes_between() {
    // The last to go: it looks for what is left running.
    let inst = Instance::builder().build();
    let mut app = inst.command(zookeepr_testkit::bin("zookeepr-app"));
    app.env("ZOOKEEPR_TEST_DESKTOP", "free");
    let app = App(app
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("zookeepr-app"));
    inst.project();
    let window = Window::of(&app);
    let got = inst.path("got.txt");
    let script = format!(
        "[Console]::Out.Write('ready'); while ($true) {{ $l = [Console]::ReadLine(); [IO.File]::AppendAllText('{}', $l + [char]10) }}",
        got.display()
    );
    let shell = zookeepr_testkit::instance::pwsh();
    let new = |more: &[&str]| {
        let made = inst
            .cli()
            .args(["terminal", "new"])
            .args(more.iter().copied())
            .run()
            .assert_ok()
            .clone();
        made["id"].as_str().expect("terminal id").to_owned()
    };
    let shell = shell.to_string_lossy();
    let mine = new(&["--focus", "--", &shell, "-NoProfile", "-Command", &script]);
    let other = new(&[]);
    let reads = |id: &str| inst.cli().args(["terminal", "read", id]).run().assert_ok().to_string();
    wait_for("the program", PATIENCE, || reads(&mine).contains("ready").then_some(()));
    window.focus(true);
    window.caret_at_rest("the caret of the terminal", |_| true);

    let mut seed = 11_u64;
    let mut random = |below: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % below
    };
    let press = |key: u16| {
        // SAFETY: a key message without pointers to a window of the app.
        let posted = unsafe { PostMessageW(window.hwnd, WM_KEYDOWN, usize::from(key), 1) };
        assert_ne!(posted, 0, "a key");
    };
    let mut typed = String::new();
    let mut frozen: Option<(Frozen, Instant)> = None;
    let mut running: Vec<Child> = Vec::new();
    for round in 0..ROUNDS {
        let line: String = (0..12 + random(20))
            .map(|_| char::from(b'a' + random(26) as u8))
            .collect();
        let line = format!("{round}x{line}");
        let (what, at) = (random(8), random(line.len() as u64) as usize);
        for (n, letter) in line.chars().enumerate() {
            press(letter.to_ascii_uppercase() as u16);
            if n == at {
                if matches!(what, 0 | 1 | 5 | 6) {
                    // These wait for the window.
                    frozen = None;
                }
                match what {
                    0 => {
                        window.focus(false);
                        window.focus(true);
                    }
                    1 => {
                        for active in [0, 1] {
                            // SAFETY: a message without pointers to a window of the app.
                            unsafe { SendMessageW(window.hwnd, WM_ACTIVATE, active, 0) };
                            window.focus(active == 1);
                        }
                    }
                    2 | 3 => {
                        let mut cli = inst.command(inst.zookeepr());
                        let focus: &[&str] = if what == 3 { &["--focus"] } else { &[] };
                        cli.args(["terminal", "new"]).args(focus);
                        running.push(cli.stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("a tab"));
                    }
                    4 => {
                        let mut cli = inst.command(inst.zookeepr());
                        cli.args(["notify", "tests passed"]).env("ZOOKEEPR_TERMINAL_ID", &other);
                        running.push(
                            cli.stdout(Stdio::null())
                                .stderr(Stdio::null())
                                .spawn()
                                .expect("a notification"),
                        );
                    }
                    5 => {
                        let (w, h) = (900 + random(500) as i32, 600 + random(300) as i32);
                        let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
                        // SAFETY: a window of the app and a size.
                        unsafe { SetWindowPos(window.hwnd, null_mut(), 0, 0, w, h, flags) };
                    }
                    6 => frozen = Some((window.freeze(), Instant::now() + Duration::from_millis(1_300))),
                    _ => {}
                }
            }
            if frozen.as_ref().is_some_and(|(_, until)| Instant::now() > *until) {
                frozen = None;
            }
            std::thread::sleep(Duration::from_millis(random(25)));
        }
        press(VK_RETURN);
        typed.push_str(&line);
        typed.push('\n');
    }
    drop(frozen);
    let mut last = (String::new(), Instant::now());
    loop {
        let now = std::fs::read_to_string(&got).unwrap_or_default();
        if now == typed {
            break;
        }
        if now != last.0 {
            last = (now, Instant::now());
        }
        if last.1.elapsed() > PATIENCE {
            let odd: Vec<_> = typed
                .lines()
                .zip(last.0.lines())
                .filter(|(a, b)| a != b)
                .take(5)
                .collect();
            let lists = inst.cli().args(["terminal", "list"]).run().assert_ok().clone();
            for t in lists.as_array().into_iter().flatten() {
                let id = t["id"].as_str().unwrap_or_default();
                eprintln!("== {id} mine {}\n{}", id == mine, reads(id));
            }
            panic!("{} of {} lines, differing: {odd:?}", last.0.lines().count(), ROUNDS);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    for mut child in running {
        let _ = child.wait();
    }
}
