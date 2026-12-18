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
//!
//! Tray and login (M1.U23, M1.U24): the tray icon is shown before the window (no host: closing quits), the root
//! and its connections are owned by [`TrayApp`], and `app.start_at_login` is reconciled with the login
//! registration at start and whenever a window gains focus after `config.toml` changed. `--background` (the
//! login launch) starts tray-only.
//!
//! Config and discovery (M1.U20, M1.W1): `config.toml` and the WSL distro list live in [`AppConfig`], a gpui
//! [`Global`] for the life of the app; the cores get `core.settings` from it on connect and after every reload.
//!
//! Chrome (M1.U5): the main window takes [`titlebar_options`] (the OS caption hidden on Windows) and asks for
//! [`REQUESTED_DECORATIONS`] (server-side decorations on Linux).

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    App, Bounds, Global, GraphicalEnvironment, SharedString, WindowBackgroundAppearance, WindowBounds, WindowOptions,
    WindowingRequest, point, px, size,
};
use zookeepr_proto::layout::{self, ENV_KEYS, Platform};
use zookeepr_proto::msg::Settings;

use crate::conn::env::EnvSpec;
use crate::conn::instance::{self, Instance};
use crate::conn::{Launch, bin_name, locate_zookeepr, wsl_launch};
use crate::tray_sys;
use crate::ui::fonts;
use crate::ui::root::Toasts;
use crate::ui::titlebar::{self, REQUESTED_DECORATIONS, titlebar_options};
use crate::ui::tray::{self, Mailbox, TrayApp};
use crate::vm::autostart::{self, Location, Os, Step};
use crate::vm::close::TrayHost;
use crate::vm::config::{
    Config, ConfigDiff, ConfigError, ConfigFs, ConfigLoader, ConfigPaths, CoreOs, Reload, Section, Stamp, StdFs,
    Trigger,
};
use crate::vm::keymap::Keymap;
use crate::vm::rail::{Distro, NATIVE_ID, NativeOs, wsl_env_id};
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

/// `rename(2)`; on Windows a superseding rename retried while another process's handle blocks it (D53,
/// `zookeepr_proto::atomic`, the same publication as the core's store).
fn sys_rename(from: &Path, to: &Path) -> io::Result<()> {
    if cfg!(windows) {
        zookeepr_proto::atomic::rename_retrying(|| fs::rename(from, to), std::thread::sleep)
    } else {
        fs::rename(from, to)
    }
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
        sys_rename(from, to)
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

/// The layout inputs of this process: its platform, the layout's environment variables and the working directory.
fn layout_inputs() -> Result<(Platform, layout::Env, String), String> {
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
    Ok((platform, env, cwd))
}

/// The app state dir of this process (`ui.json`, `app.lock`, `envs/`) from the shared instance layout (D52).
pub fn state_dir() -> Result<PathBuf, String> {
    let (platform, env, cwd) = layout_inputs()?;
    layout::state_dir(platform, &env, &cwd).map_err(|e| e.to_string())
}

/// `config.toml` and the logs folder of this process (D52).
pub fn config_paths() -> Result<ConfigPaths, String> {
    let (platform, env, cwd) = layout_inputs()?;
    let config = layout::config_dir(platform, &env, &cwd).map_err(|e| e.to_string())?;
    let state = layout::state_dir(platform, &env, &cwd).map_err(|e| e.to_string())?;
    Ok(ConfigPaths::new(&config, &state))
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

// Start at login (M1.U24).

const OS: Os = if cfg!(windows) { Os::Windows } else { Os::Linux };

/// The login registration over the real filesystem and (Windows) the `HKCU\…\Run` value.
pub struct LoginStore;

impl autostart::Store for LoginStore {
    fn read(&self, at: &Location) -> io::Result<Option<String>> {
        match at {
            Location::File(path) => match fs::read_to_string(path) {
                Ok(text) => Ok(Some(text)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
            },
            #[cfg(windows)]
            Location::RunValue => tray_sys::windows::run_value(),
            #[cfg(not(windows))]
            Location::RunValue => Err(io::Error::from(io::ErrorKind::Unsupported)),
        }
    }

    fn write(&mut self, at: &Location, contents: &str) -> io::Result<()> {
        match at {
            Location::File(path) => {
                if let Some(dir) = path.parent() {
                    fs::create_dir_all(dir)?;
                }
                fs::write(path, contents)
            }
            #[cfg(windows)]
            Location::RunValue => tray_sys::windows::set_run_value(contents),
            #[cfg(not(windows))]
            Location::RunValue => Err(io::Error::from(io::ErrorKind::Unsupported)),
        }
    }

    fn remove(&mut self, at: &Location) -> io::Result<()> {
        match at {
            Location::File(path) => fs::remove_file(path),
            #[cfg(windows)]
            Location::RunValue => tray_sys::windows::delete_run_value(),
            #[cfg(not(windows))]
            Location::RunValue => Err(io::Error::from(io::ErrorKind::Unsupported)),
        }
    }
}

/// Where this process registers its login launch: `<ZOOKEEPR_HOME>/autostart/` when isolated (AC-PKG-19).
pub fn login_location() -> Option<Location> {
    let cwd = std::env::current_dir().ok();
    let path = |key: &str| {
        std::env::var_os(key).filter(|v| !v.is_empty()).map(|v| {
            let p = PathBuf::from(v);
            match &cwd {
                Some(cwd) if key == "ZOOKEEPR_HOME" => cwd.join(p),
                _ => p,
            }
        })
    };
    let (home, xdg, user) = (path("ZOOKEEPR_HOME"), path("XDG_CONFIG_HOME"), path("HOME"));
    autostart::location(
        OS,
        &autostart::Facts {
            zookeepr_home: home.as_deref(),
            xdg_config_home: xdg.as_deref(),
            home: user.as_deref(),
        },
    )
}

/// Makes the login registration follow `want` for the running executable; problems are logged.
pub fn reconcile_login(want: bool) {
    let Some(at) = login_location() else {
        eprintln!("zookeepr-app: ERROR start at login: no HOME to place the autostart entry in");
        return;
    };
    let exe = match std::env::current_exe().map(|p| p.into_os_string().into_string()) {
        Ok(Ok(exe)) => exe,
        _ => {
            eprintln!("zookeepr-app: ERROR start at login: the executable path is not valid Unicode");
            return;
        }
    };
    match autostart::reconcile(&mut LoginStore, OS, &at, want, &exe) {
        Ok(Step::Foreign) => {
            eprintln!("zookeepr-app: WARN start at login: {at:?} is not zookeepr's own entry; left unchanged")
        }
        Ok(_) => {}
        Err(e) => eprintln!("zookeepr-app: ERROR start at login ({at:?}): {e}"),
    }
}

// Config and discovery (M1.U20, M1.W1).

/// Runs after every reload that put new settings in force, with them and the sections that changed.
pub type OnApplied = Box<dyn FnMut(&Config, &ConfigDiff)>;

/// `config.toml` and the WSL distros for the life of the app, as a gpui [`Global`] (set by [`TrayApp::start`]
/// from [`tray::Launch::config`], so it exists before the root view is created). The distros come from M1.W1
/// discovery at start, run outside the UI (`wsl::discover_app`, D37): this module never runs `wsl.exe`.
///
/// API for the views (read it with `cx.global::<AppConfig>()` or [`AppConfig::get`]):
/// - [`AppConfig::config`]: the settings in force. They change only through [`AppConfig::reload`].
/// - [`AppConfig::keymap`]: the keymap from `[keys]` over the defaults (`Keymap::from_config`), given the
///   registry's action ids; bad entries are logged and skipped.
/// - [`AppConfig::distros`]: every registered WSL distro discovery reported at start (`docker-desktop*` already
///   removed, `[environments] hidden` NOT applied), with its state (`Connected` when running, else `Stopped`):
///   the `RailInput::distros` input, alongside [`AppConfig::hidden`] for `RailInput::hidden`.
///   [`AppConfig::visible_distros`] applies `hidden`.
/// - [`AppConfig::environments`]: the environments to connect to: native first, then the visible distros
///   (no launch until their core is deployed, M1.W2).
/// - [`AppConfig::settings_for`]: the `core.settings` for one environment id (its `[shell]` entry by OS).
/// - [`AppConfig::config_path`]: the file for `config.open` (recreated from the template when deleted);
///   [`AppConfig::logs_dir`]: the folder for "Open logs folder".
/// - [`AppConfig::reload`]: `config.reload` ([`Trigger::Action`]) and the window-focus check
///   ([`Trigger::Focus`]). Warnings and errors are logged. It returns true when new settings are in force: the
///   caller then pushes `core.settings` once to every core with `RootView::push_settings`. An unusable file keeps
///   the previous settings and returns false.
/// - [`AppConfig::generation`]: bumped by every applied reload. Observers registered with
///   `cx.observe_global::<AppConfig>` also run on reload checks that changed nothing; they compare the
///   generation to rebuild the keymap and the rail only after a real reload.
pub struct AppConfig {
    loader: ConfigLoader<Box<dyn ConfigFs>>,
    /// Discovery's list at start: `docker-desktop*` removed, `hidden` kept so a reload can change it.
    distros: Vec<Distro>,
    generation: u64,
    on_applied: Option<OnApplied>,
}

impl Global for AppConfig {}

impl AppConfig {
    /// Loads `config.toml` (writing the template on first run) through `fs` and keeps the discovered `distros`.
    /// Warnings and a failed load (defaults in force) are logged.
    pub fn new(fs: Box<dyn ConfigFs>, paths: ConfigPaths, distros: Vec<Distro>) -> AppConfig {
        let (loader, reload) = ConfigLoader::start(fs, paths);
        log_reload(&reload);
        AppConfig {
            loader,
            distros,
            generation: 0,
            on_applied: None,
        }
    }

    /// This process's config: the layout's `config.toml` on disk. Without a config dir the defaults are in
    /// force and `config.open` reports why.
    pub fn load(distros: Vec<Distro>) -> AppConfig {
        match config_paths() {
            Ok(paths) => AppConfig::new(Box::new(StdFs), paths, distros),
            Err(e) => {
                tracing::error!("no config dir: {e}; using the default settings");
                AppConfig::new(
                    Box::new(NoConfigDir(e)),
                    ConfigPaths::new(Path::new(""), Path::new("")),
                    distros,
                )
            }
        }
    }

    /// The app's config.
    pub fn get(cx: &App) -> &AppConfig {
        cx.global::<AppConfig>()
    }

    /// Runs `hook` after every applied reload (the login registration follows `[app]`).
    pub fn set_on_applied(&mut self, hook: OnApplied) {
        self.on_applied = Some(hook);
    }

    /// The settings in force.
    pub fn config(&self) -> &Config {
        self.loader.config()
    }

    /// How many reloads have put new settings in force since start.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// `[keys]` over the default bindings; `known` is every action id of the registry.
    pub fn keymap(&self, known: impl IntoIterator<Item = &'static str>) -> Keymap {
        let (keymap, warnings) = Keymap::from_config(&self.config().keys, known);
        for warning in warnings {
            tracing::warn!("config.toml [keys]: {warning:?}");
        }
        keymap
    }

    /// Every registered distro (`docker-desktop*` removed, hidden ones included) with its state at start, or as a
    /// later running-state query found it ([`AppConfig::set_distro_state`]).
    pub fn distros(&self) -> &[Distro] {
        &self.distros
    }

    /// Records that distro `name` was found in `state` (its bridge ended and it no longer runs).
    pub fn set_distro_state(&mut self, name: &str, state: crate::vm::rail::EnvState) {
        if let Some(d) = self.distros.iter_mut().find(|d| d.name == name) {
            d.state = state;
        }
    }

    /// `[environments] hidden`: environment ids (`wsl:Arch`).
    pub fn hidden(&self) -> &[String] {
        &self.config().environments.hidden
    }

    /// The distros shown: [`AppConfig::distros`] without the hidden ones (AC-RAIL-22).
    pub fn visible_distros(&self) -> Vec<Distro> {
        let environments = &self.config().environments;
        self.distros
            .iter()
            .filter(|d| !environments.is_hidden(&wsl_env_id(&d.name)))
            .cloned()
            .collect()
    }

    /// The environments to connect to: `native` (launching its core) first, then the visible distros.
    pub fn environments(&self, native: Launch) -> Vec<EnvSpec> {
        environments(native, &self.visible_distros())
    }

    /// `core.settings` for environment `env_id`: the native core uses this OS's `[shell]` entry, a distro `unix`.
    pub fn settings_for(&self, env_id: &str) -> Settings {
        let os = match NativeOs::CURRENT {
            NativeOs::Windows if env_id == NATIVE_ID => CoreOs::Windows,
            _ => CoreOs::Unix,
        };
        self.config().core_settings(os)
    }

    /// `config.open`: the file to hand to the opener, recreated from the template when it was deleted.
    pub fn config_path(&self) -> Result<PathBuf, ConfigError> {
        self.loader.open_config_path()
    }

    /// "Open logs folder": the folder to hand to the opener.
    pub fn logs_dir(&self) -> &Path {
        self.loader.logs_dir()
    }

    /// Checks `config.toml` for `trigger` (logging warnings and errors); true when new settings are in force,
    /// and the caller pushes `core.settings` once to every core.
    pub fn reload(cx: &mut App, trigger: Trigger) -> bool {
        cx.global_mut::<AppConfig>().check(trigger)
    }

    fn check(&mut self, trigger: Trigger) -> bool {
        let reload = match trigger {
            Trigger::Focus => self.loader.on_focus(),
            Trigger::Action => self.loader.reload(),
        };
        log_reload(&reload);
        let Reload::Applied(applied) = reload else {
            return false;
        };
        self.generation += 1;
        if let Some(hook) = self.on_applied.as_mut() {
            hook(self.loader.config(), &applied.diff);
        }
        true
    }
}

/// Logs a load's warnings, or why the previous settings stay in force.
fn log_reload(reload: &Reload) {
    match reload {
        Reload::Skipped => {}
        Reload::Applied(applied) => {
            for warning in &applied.warnings {
                tracing::warn!("{warning}");
            }
        }
        Reload::Failed(e) => tracing::error!("{e}; the previous settings stay in force"),
    }
}

/// The disk when no config dir could be resolved: no file, and none can be written.
struct NoConfigDir(String);

impl ConfigFs for NoConfigDir {
    fn mtime(&self, _: &Path) -> io::Result<Stamp> {
        Ok(None)
    }

    fn read(&self, _: &Path) -> io::Result<Option<String>> {
        Ok(None)
    }

    fn create_new(&self, _: &Path, _: &str) -> io::Result<()> {
        Err(io::Error::other(format!("no config dir: {}", self.0)))
    }
}

/// Keeps the app's [`TrayApp`] alive for the life of the process.
struct Main(#[allow(dead_code)] gpui::Entity<TrayApp>);

impl Global for Main {}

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
        titlebar: Some(titlebar_options(SharedString::new_static(WINDOW_TITLE))),
        window_decorations: Some(REQUESTED_DECORATIONS),
        window_background: WindowBackgroundAppearance::Opaque,
        app_id: Some(APP_ID.to_string()),
        window_min_size: Some(titlebar::min_size()),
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

/// The environments the app connects to: the native one first (started with `native`), then `distros` in
/// discovery order, each deployed and bridged through [`wsl_launch`].
pub fn environments(native: Launch, distros: &[Distro]) -> Vec<EnvSpec> {
    let native = EnvSpec {
        id: NATIVE_ID.to_owned(),
        name: NativeOs::CURRENT.name().to_owned(),
        launch: Some(native),
    };
    std::iter::once(native)
        .chain(distros.iter().map(|d| EnvSpec {
            id: wsl_env_id(&d.name),
            name: d.name.clone(),
            launch: Some(wsl_launch(&d.name)),
        }))
        .collect()
}

/// Runs the app: resolves the state dir, takes `app.lock` (or activates the running app and exits), loads
/// `ui.json`, reconciles the login registration, shows the tray icon, and opens the main window connected to the
/// environments (tray-only for `background`, the login launch, when a tray host exists). A missing `ui.json`
/// (first run) is written right away, so it exists after one start (AC-PERSIST-01). `discover` lists the WSL
/// distros once the lock is held (M1.W1, `wsl::discover_app`; the UI never runs `wsl.exe` itself, D37).
pub fn run(background: bool, discover: fn() -> Vec<Distro>) {
    let dir = state_dir();
    let lock = match &dir {
        Ok(dir) => match instance::acquire(dir) {
            Ok(Instance::Primary(lock)) => Some(lock),
            // A login launch while the app already runs leaves it as it is (tray-only or not).
            Ok(Instance::Secondary) if background => std::process::exit(0),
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
    // A launch that opens the window creates GPUI first and asks for windowed explicitly: the platform then
    // creates the GPU device on a thread (~250 ms on NVIDIA, D25a) while the app loads its state below.
    let early = (!background).then(|| {
        crate::ui::icons::application().with_windowing(WindowingRequest::Windowed(GraphicalEnvironment::detect()))
    });
    let loaded = match &dir {
        Ok(dir) => Some(load_ui_state(dir)),
        Err(e) => {
            eprintln!("zookeepr-app: ERROR no state dir, window state is not persisted: {e}");
            None
        }
    };
    let mut config = AppConfig::load(discover());
    reconcile_login(config.config().app.start_at_login);
    config.set_on_applied(Box::new(|config, diff| {
        if diff.contains(Section::App) {
            reconcile_login(config.app.start_at_login);
        }
    }));
    let envs = config.environments(native_launch());
    let mailbox = Mailbox::default();
    let icon = match tray_sys::start(mailbox.sink()) {
        Ok(icon) => icon,
        Err(e) => {
            eprintln!("zookeepr-app: ERROR tray icon: {e}; closing the window quits");
            None
        }
    };
    let host = if icon.is_some() {
        TrayHost::Present
    } else {
        TrayHost::Absent
    };
    let toasts = dir.as_ref().ok().and_then(|dir| Toasts::platform(dir, mailbox.sink()));
    // A tray-only start holds no GPU device or display connection until a window opens (AC-BUD-05): GPUI
    // starts headless, and `TrayApp` switches to windowed before its first window. A login launch without a
    // tray host opens the window, with the device created here.
    let application = early.unwrap_or_else(|| {
        let windowing = if crate::vm::tray::Lifecycle::start(background, host).0.window_open() {
            WindowingRequest::Windowed(GraphicalEnvironment::detect())
        } else {
            WindowingRequest::Headless
        };
        crate::ui::icons::application().with_windowing(windowing)
    });
    application.run(move |cx: &mut App| {
        if let Err(e) = fonts::register(cx.text_system()) {
            eprintln!("zookeepr-app: ERROR embedded fonts: {e:#}");
        }
        if let Some(toasts) = toasts {
            Toasts::install_platform(cx, toasts);
        }
        let (ui, store, first_run) = match loaded {
            Some((ui, store, source)) => (ui, Some(store), source == Source::Empty),
            None => (UiState::default(), None, false),
        };
        let app = TrayApp::start(
            cx,
            tray::Launch {
                background,
                host,
                ui,
                store,
                first_run,
                envs,
                options: window_options,
                icon: icon.map(|icon| Box::new(icon) as Box<dyn std::any::Any>),
                config,
            },
        );
        TrayApp::listen(&app, mailbox, cx);
        cx.set_global(Main(app));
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

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::wsl::{self, Lxss, LxssKey, WslHost};

    /// `config.toml` in memory, with a settable mtime.
    #[derive(Clone, Default)]
    struct MemFs(Rc<RefCell<Option<(SystemTime, String)>>>);

    impl MemFs {
        fn put(&self, secs: u64, text: &str) {
            *self.0.borrow_mut() = Some((SystemTime::UNIX_EPOCH + Duration::from_secs(secs), text.to_owned()));
        }
    }

    impl ConfigFs for MemFs {
        fn mtime(&self, _: &Path) -> io::Result<Stamp> {
            Ok(self.0.borrow().as_ref().map(|(m, _)| *m))
        }

        fn read(&self, _: &Path) -> io::Result<Option<String>> {
            Ok(self.0.borrow().as_ref().map(|(_, t)| t.clone()))
        }

        fn create_new(&self, _: &Path, _: &str) -> io::Result<()> {
            Err(io::Error::from(io::ErrorKind::AlreadyExists))
        }
    }

    /// The AC-WSL-20 registry: `Ubuntu` (default), `Debian`, `my-docker-desktop` and Docker Desktop's two.
    struct Registry;

    impl WslHost for Registry {
        fn read_lxss(&self) -> Option<Lxss> {
            let key = |guid: &str, name: &str| LxssKey {
                guid: guid.to_owned(),
                name: Some(name.to_owned()),
                version: Some(2),
            };
            Some(Lxss {
                default_guid: Some("{1}".to_owned()),
                subkeys: vec![
                    key("{1}", "Ubuntu"),
                    key("{2}", "Debian"),
                    key("{3}", "docker-desktop"),
                    key("{4}", "docker-desktop-data"),
                    key("{5}", "my-docker-desktop"),
                ],
            })
        }

        fn service_present(&self) -> bool {
            true
        }

        fn list_quiet(&self) -> Result<Vec<u8>, String> {
            Err("not expected: the registry answered".to_owned())
        }

        fn list_running(&self) -> Result<Vec<u8>, String> {
            Err("not expected: discovery does not query running state".to_owned())
        }
    }

    fn ids(config: &AppConfig) -> Vec<String> {
        config
            .environments(Launch::native(PathBuf::from("zookeepr")))
            .into_iter()
            .map(|spec| spec.id)
            .collect()
    }

    /// AC-WSL-20, AC-RAIL-22: the environments are native then the registry's distros minus `docker-desktop*`
    /// and `[environments] hidden`; a reload that drops the entry brings the distro back without rediscovery.
    #[test]
    fn environments_list_registry_distros_minus_hidden_and_docker_desktop() {
        let fs = MemFs::default();
        fs.put(1, "[environments]\nhidden = [\"wsl:Debian\"]\n");
        let paths = ConfigPaths::new(Path::new("/h/config"), Path::new("/h/state"));
        let discovered = wsl::discover(&Registry, &[]);
        let mut config = AppConfig::new(Box::new(fs.clone()), paths, wsl::rail_distros(&discovered.distros));
        assert_eq!(ids(&config), ["native", "wsl:Ubuntu", "wsl:my-docker-desktop"]);
        let specs = config.environments(Launch::native(PathBuf::from("zookeepr")));
        assert!(specs[0].launch.is_some(), "the native core is launched");
        let deployed: Vec<Option<&str>> = specs[1..]
            .iter()
            .map(|s| {
                s.launch
                    .as_ref()
                    .and_then(|l| l.deploy.as_ref())
                    .map(|d| d.label.as_str())
            })
            .collect();
        assert_eq!(
            deployed,
            [Some("Ubuntu"), Some("my-docker-desktop")],
            "each distro deploys its core, then bridges"
        );
        assert_eq!(specs[1].name, "Ubuntu");
        let registered: Vec<&str> = config.distros().iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            registered,
            ["Ubuntu", "Debian", "my-docker-desktop"],
            "hidden kept for the rail"
        );

        fs.put(2, "[environments]\nhidden = []\n");
        assert!(config.check(Trigger::Focus));
        assert_eq!(config.generation(), 1);
        assert_eq!(
            ids(&config),
            ["native", "wsl:Ubuntu", "wsl:Debian", "wsl:my-docker-desktop"]
        );
        assert!(!config.check(Trigger::Focus), "unchanged mtime: nothing reloaded");
        assert_eq!(config.generation(), 1);
    }

    /// `core.settings` per environment: a distro core always takes `[shell] unix`; the native core this OS's.
    #[test]
    fn settings_follow_the_core_os() {
        let fs = MemFs::default();
        fs.put(
            1,
            "[shell]\nwindows = \"pwsh.exe\"\nunix = \"/bin/fish\"\n[terminal]\nscrollback_lines = 100\n",
        );
        let paths = ConfigPaths::new(Path::new("/h/config"), Path::new("/h/state"));
        let config = AppConfig::new(Box::new(fs), paths, Vec::new());
        let native = if cfg!(windows) { "pwsh.exe" } else { "/bin/fish" };
        assert_eq!(config.settings_for(NATIVE_ID).shell, native);
        assert_eq!(config.settings_for("wsl:Ubuntu").shell, "/bin/fish");
        assert_eq!(config.settings_for(NATIVE_ID).scrollback.lines, 100);
    }

    /// An applied reload runs the hook with the changed sections (the login registration follows `[app]`); a
    /// broken file keeps the previous settings and runs nothing.
    #[test]
    fn applied_reloads_run_the_hook_and_failed_ones_do_not() {
        let fs = MemFs::default();
        fs.put(1, "");
        let paths = ConfigPaths::new(Path::new("/h/config"), Path::new("/h/state"));
        let mut config = AppConfig::new(Box::new(fs.clone()), paths, Vec::new());
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        config.set_on_applied(Box::new(move |c, diff| {
            log.borrow_mut()
                .push((c.app.start_at_login, diff.contains(Section::App)))
        }));
        fs.put(2, "[app]\nstart_at_login = false\n");
        assert!(config.check(Trigger::Focus));
        fs.put(3, "[app\n");
        assert!(!config.check(Trigger::Focus));
        assert!(
            !config.config().app.start_at_login,
            "the previous settings stay in force"
        );
        assert!(!config.check(Trigger::Action), "still broken");
        fs.put(4, "[app]\nstart_at_login = false\n");
        assert!(config.check(Trigger::Action));
        assert_eq!(*seen.borrow(), [(false, true), (false, false)]);
        assert_eq!(config.generation(), 2);
    }
}
