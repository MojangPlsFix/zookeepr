//! Window bootstrap (M1.U3): the main window opens black (no white flash) at the bounds saved in `ui.json`, and
//! writes its bounds and panel visibility back (debounced, and on close).
//!
//! No flash: the window background is opaque, GPUI's Windows class brush is black and X11/Wayland windows have no
//! content before the first frame, and the root's first frame paints only `colors.bg` (AC-TOK-16). This file is
//! the IO shell of `vm/ui_state.rs`: the state dir, the real filesystem, and the GPUI window options.
//!
//! Startup (M1.U12, M1.U21): the app takes `app.lock` in its state dir; when another app holds it, this launch
//! sends `app.activate` through the native core and exits without a window. The primary app connects the root
//! view to the native environment through `zookeepr core connect` (the `zookeepr` next to this executable, else
//! on `PATH`).

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    App, AppContext as _, Bounds, SharedString, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowOptions, point, px, size,
};
use zookeepr_proto::layout::{self, ENV_KEYS, Platform};
use zookeepr_proto::msg::Settings;

use crate::conn::env::EnvSpec;
use crate::conn::instance::{self, Instance};
use crate::conn::{Launch, bin_name, locate_zookeepr};
use crate::ui::{fonts, root::RootView};
use crate::vm::rail::NATIVE_ID;
use crate::vm::ui_state::{FaultPoint, Placement, Rect, Source, UiFs, UiState, UiStore, placement};

/// `copy.window_title` (D30).
pub const WINDOW_TITLE: &str = "zookeepr";
/// Desktop entry / WM grouping id (Linux).
const APP_ID: &str = "zookeepr";

/// [`UiFs`] over the real filesystem.
#[derive(Clone, Copy, Debug, Default)]
pub struct StdUiFs;

fn sys_read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn sys_create_new_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn sys_rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    // `hard_link` fails with `AlreadyExists` instead of replacing, on every platform.
    fs::hard_link(from, to)?;
    fs::remove_file(from)
}

fn sys_sync_dir(dir: &Path) -> io::Result<()> {
    match fs::File::open(dir) {
        Ok(handle) => handle.sync_all(),
        // Windows cannot open a directory as a file and has no directory fsync; the rename is flushed by NTFS.
        Err(_) if cfg!(windows) => Ok(()),
        Err(e) => Err(e),
    }
}

impl UiFs for StdUiFs {
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        sys_read(path)
    }

    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)
    }

    fn create_new_synced(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        sys_create_new_synced(path, bytes)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<()> {
        sys_rename_noreplace(from, to)
    }

    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        sys_sync_dir(dir)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }

    fn checkpoint(&self, _point: FaultPoint) -> io::Result<()> {
        Ok(())
    }
}

/// The app state dir of this process (`ui.json`, `app.lock`, `envs/`) from the shared instance layout (D52).
pub fn state_dir() -> Result<PathBuf, String> {
    let mut env = layout::Env::new();
    for &key in ENV_KEYS {
        if let Some(value) = std::env::var_os(key) {
            // A non-Unicode `ZOOKEEPR_HOME` must not silently fall back to the real home.
            let value = value.into_string().map_err(|_| format!("{key} is not valid Unicode"))?;
            env.insert(key, &value);
        }
    }
    let cwd = std::env::current_dir()
        .map_err(|e| format!("no working directory: {e}"))?
        .into_os_string()
        .into_string()
        .map_err(|_| "the working directory is not valid Unicode".to_string())?;
    let platform = Platform::detect(cfg!(windows), std::env::var("WSL_DISTRO_NAME").ok().as_deref());
    layout::state_dir(platform, &env, &cwd).map_err(|e| e.to_string())
}

fn unix_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Opens `ui.json` in `state_dir` and loads it, logging every recovery step.
pub fn load_ui_state(state_dir: &Path) -> (UiState, UiStore, Source) {
    let mut store = UiStore::new(Box::new(StdUiFs), state_dir, std::process::id());
    let loaded = store.load(unix_secs());
    for problem in &loaded.problems {
        eprintln!("zookeepr-app: ERROR {problem}");
    }
    (loaded.state, store, loaded.source)
}

/// Window options for the main window: the restored placement, an opaque background before the first paint.
pub fn window_options(ui: &UiState, cx: &App) -> WindowOptions {
    let displays: Vec<Rect> = cx
        .displays()
        .iter()
        .map(|display| {
            let b = display.visible_bounds();
            Rect {
                x: f32::from(b.origin.x),
                y: f32::from(b.origin.y),
                w: f32::from(b.size.width),
                h: f32::from(b.size.height),
            }
        })
        .collect();
    let window_bounds = match placement(ui.window.as_ref(), &displays) {
        Placement::Centered { w, h } => WindowBounds::Windowed(Bounds::centered(None, size(px(w), px(h)), cx)),
        Placement::At { bounds, maximized } => {
            let bounds = Bounds::new(point(px(bounds.x), px(bounds.y)), size(px(bounds.w), px(bounds.h)));
            if maximized {
                WindowBounds::Maximized(bounds)
            } else {
                WindowBounds::Windowed(bounds)
            }
        }
    };
    WindowOptions {
        window_bounds: Some(window_bounds),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::new_static(WINDOW_TITLE)),
            ..Default::default()
        }),
        window_background: WindowBackgroundAppearance::Opaque,
        app_id: Some(APP_ID.to_string()),
        ..Default::default()
    }
}

/// The native environment's `core connect` launch: the `zookeepr` beside this executable, else on `PATH`. When
/// neither exists, the bare name is spawned and fails like an absent core (the banner says "Core not running").
pub fn native_launch() -> Launch {
    let exe = std::env::current_exe().ok();
    let zookeepr = locate_zookeepr(exe.as_deref(), std::env::var_os("PATH"));
    Launch::native(zookeepr.unwrap_or_else(|| PathBuf::from(bin_name())))
}

/// The environments the app connects to. WSL distros join once their core is deployed (M1.W2); the native one is
/// always first.
pub fn environments() -> Vec<EnvSpec> {
    vec![EnvSpec {
        id: NATIVE_ID.to_owned(),
        name: if cfg!(windows) { "Windows" } else { "Linux" }.to_owned(),
        launch: Some(native_launch()),
    }]
}

/// Opens the main window with the root view connected to `envs`. A missing `ui.json` (first run) is written right
/// away, so it exists after one start (AC-PERSIST-01); later changes are written debounced and on close.
pub fn open_main_window(cx: &mut App, ui: UiState, store: Option<UiStore>, first_run: bool, envs: Vec<EnvSpec>) {
    let options = window_options(&ui, cx);
    let opened = cx.open_window(options, move |window, cx| {
        let root = cx.new(|cx| {
            let mut root = RootView::new(ui, store, window, cx);
            root.record_bounds(window, cx);
            if first_run {
                root.flush();
            }
            root
        });
        let weak = root.downgrade();
        // The first frame is the all-bg one; the connected layout follows on the next.
        let first = weak.clone();
        window.on_next_frame(move |window, cx| {
            let _ = first.update(cx, |root, cx| root.connect(envs, Settings::default(), window, cx));
        });
        window.on_window_should_close(cx, move |_, cx| {
            // The view may already be gone; nothing is left to write then.
            let _ = weak.update(cx, |root, _| root.flush());
            true
        });
        root
    });
    cx.spawn(async move |cx| {
        if let Err(e) = opened.await {
            eprintln!("zookeepr-app: cannot open the window: {e:#}");
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

/// Runs the app: resolves the state dir, takes `app.lock` (or activates the running app and exits), loads
/// `ui.json`, opens the main window connected to the environments, quits when it closes.
pub fn run() {
    let dir = state_dir();
    let lock = match &dir {
        Ok(dir) => match instance::acquire(dir) {
            Ok(Instance::Primary(lock)) => Some(lock),
            Ok(Instance::Secondary) => second_launch(),
            Err(e) => {
                eprintln!(
                    "zookeepr-app: ERROR {}: {e}; running without the single-instance lock",
                    dir.display()
                );
                None
            }
        },
        Err(_) => None,
    };
    let loaded = match &dir {
        Ok(dir) => Some(load_ui_state(dir)),
        Err(e) => {
            eprintln!("zookeepr-app: ERROR no state dir, window state is not persisted: {e}");
            None
        }
    };
    let envs = environments();
    gpui_platform::application().run(move |cx: &mut App| {
        if let Err(e) = fonts::register(cx.text_system()) {
            eprintln!("zookeepr-app: ERROR embedded fonts: {e:#}");
        }
        let (ui, store, first_run) = match loaded {
            Some((ui, store, source)) => (ui, Some(store), source == Source::Empty),
            None => (UiState::default(), None, false),
        };
        open_main_window(cx, ui, store, first_run, envs);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });
    // Held until the app exits.
    drop(lock);
}

/// Another app holds `app.lock`: ask it to show itself through the native core, then exit (D9, AC-CORE-38).
fn second_launch() -> ! {
    match instance::activate(&native_launch(), instance::ACTIVATE_TIMEOUT) {
        Ok(_) => std::process::exit(0),
        Err(e) => {
            eprintln!("zookeepr-app: ERROR another zookeepr-app is running and could not be activated: {e}");
            std::process::exit(1)
        }
    }
}
