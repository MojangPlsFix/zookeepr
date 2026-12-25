//! AC-PKG-16 (M5.B4, INT-15): the app window's identity equals the desktop file id of `dist/zookeepr.desktop`, so
//! docks show the installed icon. Under Xvfb (X11) the window's `WM_CLASS` is that id as instance and class; under
//! weston (Wayland) the `xdg_toplevel` app_id is that id. Each half runs `zookeepr-app --smoke` (one frame of the
//! main window) from the binaries under test; weston runs nested in the Xvfb, since its headless backend offers no
//! `wl_seat`, which GPUI requires. X11 is read with a client that watches the root window, Wayland from the app's
//! own `WAYLAND_DEBUG` trace. Linux only; the `xvfb` and `weston` capabilities (testing/E2E.md §2.7).
//!
//! AC-PKG-31: an app whose window does not open says so with its exit code.
#![cfg(target_os = "linux")]

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, Window};
use x11rb::rust_connection::RustConnection;

const DEADLINE: Duration = Duration::from_secs(90);

/// A display server started by this test, killed on drop.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The isolated home and `XDG_RUNTIME_DIR` (mode 0700, as weston and Wayland clients require).
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("zk-smoke-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("run")).expect("scratch dir");
        std::fs::set_permissions(dir.join("run"), std::fs::Permissions::from_mode(0o700)).expect("chmod");
        Scratch(dir)
    }

    fn run(&self) -> PathBuf {
        self.0.join("run")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The desktop file id the window must carry: the file name of the shipped `.desktop` file without its suffix.
fn desktop_id() -> String {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist/zookeepr.desktop");
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let id = file.file_stem().expect("file name").to_string_lossy().into_owned();
    assert!(
        text.lines().any(|l| l == format!("StartupWMClass={id}")),
        "{} must declare StartupWMClass={id}",
        file.display()
    );
    id
}

/// `zookeepr-app --smoke` in `env`, with nothing of this process's display or home.
fn smoke(scratch: &Scratch, env: &[(&str, &str)]) -> Command {
    let mut cmd = app(scratch, env);
    cmd.arg("--smoke");
    cmd
}

/// `zookeepr-app` in `env`, with nothing of this process's display or home.
fn app(scratch: &Scratch, env: &[(&str, &str)]) -> Command {
    let mut cmd = Command::new(zookeepr_testkit::bin_dir().join("zookeepr-app"));
    zookeepr_testkit::outside_terminal(&mut cmd)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env("ZOOKEEPR_HOME", scratch.0.join("home"))
        .env("XDG_RUNTIME_DIR", scratch.run())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd
}

fn finished(child: Child) -> Output {
    let out = child.wait_with_output().expect("zookeepr-app --smoke");
    assert!(
        out.status.success(),
        "zookeepr-app --smoke failed: {}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

/// Xvfb on a free display (it prints the number on its stdout, `-displayfd 1`); `Err` when it cannot start.
fn xvfb() -> Result<(Server, String), String> {
    let mut child = Command::new("Xvfb")
        .args(["-displayfd", "1", "-screen", "0", "1280x800x24"])
        // On WSLg `/tmp/.X11-unix` is read-only; the abstract socket, which clients try first, needs no file.
        .args(["-nolisten", "tcp", "-nolisten", "unix"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Xvfb cannot start: {e}"))?;
    let mut stdout = child.stdout.take().expect("piped");
    let server = Server(child);
    let mut number = String::new();
    let mut byte = [0u8; 1];
    while stdout.read(&mut byte).expect("Xvfb -displayfd") == 1 && byte[0] != b'\n' {
        number.push(char::from(byte[0]));
    }
    if number.is_empty() {
        return Err("Xvfb exited without a display number".to_owned());
    }
    Ok((server, format!(":{number}")))
}

/// The `WM_CLASS` of `window`, empty when it has none (yet) or is gone.
fn wm_class(conn: &RustConnection, window: Window) -> Vec<u8> {
    conn.get_property(false, window, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.value)
        .unwrap_or_default()
}

/// Every `WM_CLASS` a top-level window of the smoke run carried. A new window's property is read under a server grab
/// right after its CreateNotify, and again on each later change (the window lives until a frame has been drawn).
fn x11_classes(scratch: &Scratch, display: &str) -> Vec<Vec<u8>> {
    let (conn, screen) = x11rb::connect(Some(display)).expect("connect to Xvfb");
    let root = conn.setup().roots[screen].root;
    conn.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY),
    )
    .expect("watch the root window")
    .check()
    .expect("watch the root window");
    let mut child = smoke(scratch, &[("DISPLAY", display)])
        .spawn()
        .expect("spawn zookeepr-app --smoke");
    let mut classes = Vec::new();
    let started = Instant::now();
    loop {
        while let Some(event) = conn.poll_for_event().expect("X11 events") {
            match event {
                Event::CreateNotify(ev) if ev.parent == root => {
                    conn.grab_server().expect("grab");
                    let watch = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
                    let _ = conn.change_window_attributes(ev.window, &watch);
                    classes.push(wm_class(&conn, ev.window));
                    conn.ungrab_server().expect("ungrab");
                    conn.flush().expect("flush");
                }
                Event::PropertyNotify(ev) if ev.atom == u32::from(AtomEnum::WM_CLASS) => {
                    classes.push(wm_class(&conn, ev.window));
                }
                _ => {}
            }
        }
        if child.try_wait().expect("try_wait").is_some() {
            break;
        }
        assert!(
            started.elapsed() < DEADLINE,
            "zookeepr-app --smoke still runs after {DEADLINE:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    finished(child);
    classes.retain(|c| !c.is_empty());
    classes
}

/// weston nested in the Xvfb on a private socket under `scratch`; `Err` when it cannot start.
fn weston(scratch: &Scratch, display: &str) -> Result<Server, String> {
    let spawned = Command::new("weston")
        .args([
            "--backend=x11-backend.so",
            "--use-pixman",
            "--socket=zk-identity",
            "--idle-time=0",
        ])
        .env("DISPLAY", display)
        .env_remove("WAYLAND_DISPLAY")
        .env("XDG_RUNTIME_DIR", scratch.run())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let mut server = Server(spawned.map_err(|e| format!("weston cannot start: {e}"))?);
    let socket = scratch.run().join("zk-identity");
    let started = Instant::now();
    while !socket.exists() {
        assert!(
            server.0.try_wait().expect("try_wait").is_none(),
            "weston exited before it listened"
        );
        assert!(
            started.elapsed() < DEADLINE,
            "weston did not listen within {DEADLINE:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(server)
}

/// Every app_id the app set on an `xdg_toplevel` (from its `WAYLAND_DEBUG=client` trace on stderr).
fn wayland_app_ids(scratch: &Scratch) -> Vec<String> {
    let env = [("WAYLAND_DISPLAY", "zk-identity"), ("WAYLAND_DEBUG", "client")];
    let out = finished(smoke(scratch, &env).spawn().expect("spawn zookeepr-app --smoke"));
    let trace = String::from_utf8_lossy(&out.stderr);
    assert!(
        String::from_utf8_lossy(&out.stdout).contains(", Wayland)"),
        "the smoke did not run on Wayland: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    trace
        .lines()
        .filter_map(|l| l.split_once(".set_app_id(\"").map(|(_, rest)| rest))
        .filter_map(|rest| rest.split_once("\")").map(|(id, _)| id.to_owned()))
        .collect()
}

/// AC-PKG-31: `install.ps1 -Update` keeps a new version that ends with 0. One that found no GPU for its window does not.
#[test]
fn an_app_whose_window_does_not_open_ends_with_an_error() {
    let scratch = Scratch::new("no-window");
    let (_xvfb, display) = match xvfb() {
        Ok(xvfb) => xvfb,
        Err(why) => return zookeepr_testkit::skip_without("xvfb", &why),
    };
    let nothing = "/nonexistent";
    let env = [
        ("DISPLAY", display.as_str()),
        ("VK_ICD_FILENAMES", nothing),
        ("VK_DRIVER_FILES", nothing),
        ("__EGL_VENDOR_LIBRARY_FILENAMES", nothing),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
    ];
    let mut child = app(&scratch, &env).spawn().expect("spawn zookeepr-app");
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            break status;
        }
        if started.elapsed() > DEADLINE {
            let _ = child.kill();
            panic!("zookeepr-app still runs after {DEADLINE:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let log = std::fs::read_to_string(scratch.0.join("home/state/app.log")).expect("app.log");
    assert!(log.contains("cannot open the window"), "{log}");
    assert_eq!(status.code(), Some(1), "{log}");
}

#[test]
fn wm_class_and_app_id_match_desktop_id() {
    let id = desktop_id();
    let scratch = Scratch::new("identity");
    let (_xvfb, display) = match xvfb() {
        Ok(xvfb) => xvfb,
        Err(why) => return zookeepr_testkit::skip_without("xvfb", &why),
    };

    let classes = x11_classes(&scratch, &display);
    let want = format!("{id}\0{id}\0").into_bytes();
    assert!(
        !classes.is_empty(),
        "no window of zookeepr-app --smoke carried WM_CLASS"
    );
    for class in &classes {
        assert_eq!(
            String::from_utf8_lossy(class),
            String::from_utf8_lossy(&want),
            "WM_CLASS (instance, class)"
        );
    }

    let _weston = match weston(&scratch, &display) {
        Ok(weston) => weston,
        // The X11 half above has run.
        Err(why) => return zookeepr_testkit::skip_without("weston", &why),
    };
    let ids = wayland_app_ids(&scratch);
    assert!(!ids.is_empty(), "zookeepr-app --smoke set no xdg_toplevel app_id");
    assert!(ids.iter().all(|a| *a == id), "app_id {ids:?}, want {id:?}");
}
