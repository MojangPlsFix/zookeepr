//! Window bootstrap (M1.U3): the main window opens black (no white flash) at the bounds saved in `ui.json`, and
//! writes its bounds and panel visibility back (debounced, and on close).
//!
//! No flash: the window background is opaque, GPUI's Windows class brush is black and X11/Wayland windows have no
//! content before the first frame, and the root's first frame paints only `colors.bg` (AC-TOK-16). This file is
//! the IO shell of `vm/ui_state.rs`: the state dir, the real filesystem, and the GPUI window options.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    App, AppContext as _, Bounds, SharedString, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowOptions, point, px, size,
};
use zookeepr_proto::layout::{self, ENV_KEYS, Platform};

use crate::ui::{fonts, root::RootView};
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

/// Opens the main window with the root view. A missing `ui.json` (first run) is written right away, so it
/// exists after one start (AC-PERSIST-01); later changes are written debounced and on close.
pub fn open_main_window(cx: &mut App, ui: UiState, store: Option<UiStore>, first_run: bool) {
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
        // No transport yet: the layout appears right after the black first frame. The native environment's first
        // snapshot takes over this trigger with the attach manager (M1.U12).
        let first = weak.clone();
        window.on_next_frame(move |_, cx| {
            let _ = first.update(cx, |root, cx| root.show_layout(cx));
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

/// Runs the app: resolves the state dir, loads `ui.json`, opens the main window, quits when it closes.
pub fn run() {
    let loaded = match state_dir() {
        Ok(dir) => Some(load_ui_state(&dir)),
        Err(e) => {
            eprintln!("zookeepr-app: ERROR no state dir, window state is not persisted: {e}");
            None
        }
    };
    gpui_platform::application().run(move |cx: &mut App| {
        if let Err(e) = fonts::register(cx.text_system()) {
            eprintln!("zookeepr-app: ERROR embedded fonts: {e:#}");
        }
        let (ui, store, first_run) = match loaded {
            Some((ui, store, source)) => (ui, Some(store), source == Source::Empty),
            None => (UiState::default(), None, false),
        };
        open_main_window(cx, ui, store, first_run);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });
}
