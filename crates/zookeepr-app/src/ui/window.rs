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
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    App, Bounds, Global, GraphicalEnvironment, WindowBackgroundAppearance, WindowBounds, WindowOptions,
    WindowingRequest, point, px, size,
};
use zookeepr_proto::layout::{self, ENV_KEYS, Platform};
use zookeepr_proto::model::EnvId;
use zookeepr_proto::msg::Settings;

use crate::conn::env::EnvSpec;
use crate::conn::instance::{self, Instance};
use crate::conn::{self, Launch, bin_name, locate_zookeepr, wsl_launch};
use crate::tray_sys;
use crate::ui::fonts;
use crate::ui::root::Toasts;
use crate::ui::titlebar::{self, REQUESTED_DECORATIONS, titlebar_options};
use crate::ui::tray::{self, Mailbox, TrayApp};
use crate::vm::autostart::{self, Location, Os, Step};
use crate::vm::close::TrayHost;
use crate::vm::config::servers::{Listed, Step as ServerStep};
use crate::vm::config::{
    ChangeError, Config, ConfigDiff, ConfigFs, ConfigLoader, ConfigPaths, CoreOs, Edit, Problem, Reload, Section,
    Stamp, StdFs, Trigger,
};
use crate::vm::dev_mark::DevMark;
use crate::vm::distro_list::{Changes, DistroList, Registered};
use crate::vm::keymap::Keymap;
use crate::vm::rail::{Distro, NATIVE_ID, NativeOs, wsl_env_id};
use crate::vm::server::Server;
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

/// Starts keeping this process's errors beside its log in `state`.
pub fn keep_errors(state: &Path) -> crate::errors::KeepLayer {
    let config = config_paths().ok();
    let config = config.as_ref().and_then(|paths| paths.file().parent());
    crate::errors::start(state, config.unwrap_or(Path::new("")), || Box::new(StdUiFs))
}

fn unix_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Opens `ui.json` in `state_dir` and loads it, logging every recovery step.
pub fn load_ui_state(state_dir: &Path) -> (UiState, UiStore, Source) {
    let mut store = UiStore::new(Box::new(StdUiFs), state_dir, std::process::id());
    let loaded = store.load(unix_secs());
    for problem in &loaded.problems {
        tracing::error!(problem, "the window state was not loaded whole");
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
        tracing::error!("start at login: no HOME to place the autostart entry in");
        return;
    };
    let exe = match std::env::current_exe().map(|p| p.into_os_string().into_string()) {
        Ok(Ok(exe)) => exe,
        _ => {
            tracing::error!("start at login: the executable path is not valid Unicode");
            return;
        }
    };
    match autostart::reconcile(&mut LoginStore, OS, &at, want, &exe) {
        Ok(Step::Foreign) => {
            tracing::warn!("start at login: {at:?} is not zookeepr's own entry; left unchanged")
        }
        Ok(_) => {}
        Err(error) => tracing::error!(%error, ?at, "start at login could not be set"),
    }
}

// Config and discovery (M1.U20, M1.W1).

/// Runs after every reload that put new settings in force, with them and the sections that changed.
pub type OnApplied = Box<dyn FnMut(&Config, &ConfigDiff)>;

/// `config.toml` and the WSL distros for the life of the app, as a gpui [`Global`] (set by [`TrayApp::start`]
/// from [`tray::Launch::config`], so it exists before the root view is created). The distros come from M1.W1
/// discovery at start (`wsl::discover_app`, D37) and from the registry readings while the app runs
/// (`wsl::watch_app`): this module never runs `wsl.exe`.
///
/// API for the views (read it with `cx.global::<AppConfig>()` or [`AppConfig::get`]):
/// - [`AppConfig::config`]: the settings in force. They change only through [`AppConfig::reload`].
/// - [`AppConfig::problems`]: what is wrong with the file, for the banner; also logged.
/// - [`AppConfig::keymap`]: the keymap from `[keys]` over the defaults (`Keymap::from_config`), given the
///   registry's action ids.
/// - [`AppConfig::distros`]: every registered WSL distro (`docker-desktop*` already removed,
///   `[environments] hidden` NOT applied), with its state (`Connected` when running, else `Stopped`): the
///   `RailInput::distros` input, alongside [`AppConfig::hidden`] for `RailInput::hidden`.
///   [`AppConfig::visible_distros`] applies `hidden`.
/// - [`AppConfig::environments`]: the environments to connect to: native first, then the visible distros
///   (no launch until their core is deployed, M1.W2).
/// - [`AppConfig::settings_for`]: the `core.settings` for one environment id (its `[shell]` entry by OS); none
///   while the file was unusable since the app's start, so the cores keep theirs.
/// - [`AppConfig::config_path`]: the file for `config.open` (recreated from the template when deleted);
///   [`AppConfig::logs_dir`]: the folder for "Open logs folder".
/// - [`AppConfig::reload`]: `config.reload` ([`Trigger::Action`]), the window-focus check ([`Trigger::Focus`]) and
///   a change in the file's folder ([`Trigger::Change`]). It returns true when new settings are in force: the
///   caller then pushes `core.settings` once to every core with `RootView::push_settings`. An unusable file keeps
///   the previous settings and returns false.
/// - [`AppConfig::generation`]: bumped by every applied reload. Observers registered with
///   `cx.observe_global::<AppConfig>` also run on reload checks that changed nothing; they compare the
///   generation to rebuild the keymap and the rail only after a real reload.
pub struct AppConfig {
    loader: ConfigLoader<Box<dyn ConfigFs>>,
    /// `docker-desktop*` removed, `hidden` kept so a reload can change it.
    distros: DistroList,
    generation: u64,
    on_applied: Option<OnApplied>,
    /// How a distro's core is launched ([`wsl_launch`]; a test names its stand-in).
    distro_launch: Box<dyn Fn(&str) -> Launch>,
    /// Whether a distro runs now ([`conn::distro_running`]; a test answers itself).
    distro_query: DistroQuery,
    /// How a server is connected; true: `ssh` may ask ([`Launch::server`], a test names its stand-in).
    server_launch: Box<dyn Fn(&Server, bool) -> Launch>,
    /// Reads the host names of `~/.ssh/config` ([`crate::ssh_hosts`]).
    ssh_hosts: SshHosts,
}

/// The host names a new server may have. Read off the UI thread.
pub type SshHosts = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

/// Whether the named distro runs now, `None` when that cannot be told. Asked off the UI thread.
pub type DistroQuery = Arc<dyn Fn(&str) -> Option<bool> + Send + Sync>;

impl Global for AppConfig {}

impl AppConfig {
    /// Loads `config.toml` (writing the template on first run) through `fs` and keeps the discovered `distros`.
    pub fn new(fs: Box<dyn ConfigFs>, paths: ConfigPaths, distros: impl Into<DistroList>) -> AppConfig {
        let (loader, _, template_error) = ConfigLoader::start(fs, paths, crate::ui::actions::ids().collect());
        if let Some(e) = template_error {
            tracing::warn!("config.toml: could not write the default template: {e}");
        }
        log_problems(loader.problems());
        AppConfig {
            loader,
            distros: distros.into(),
            generation: 0,
            on_applied: None,
            distro_launch: Box::new(wsl_launch),
            distro_query: Arc::new(conn::distro_running),
            server_launch: Box::new(Launch::server),
            ssh_hosts: Arc::new(crate::ssh_hosts::read),
        }
    }

    /// This process's config: the layout's `config.toml` on disk. Without a config dir the defaults are in
    /// force and `config.open` reports why.
    pub fn load(distros: impl Into<DistroList>) -> AppConfig {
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

    /// The launch of distro `name`'s core.
    pub fn distro_launch(&self, name: &str) -> Launch {
        (self.distro_launch)(name)
    }

    /// Replaces the launch a distro shown after a reload gets.
    #[cfg(feature = "ui-test")]
    pub fn set_distro_launch(&mut self, launch: Box<dyn Fn(&str) -> Launch>) {
        self.distro_launch = launch;
    }

    /// The launch of `server`'s connection; `asking`: `ssh` may ask, which only a click of the user allows.
    pub fn server_launch(&self, server: &Server, asking: bool) -> Launch {
        (self.server_launch)(server, asking)
    }

    /// Replaces how a server is connected.
    #[cfg(feature = "ui-test")]
    pub fn set_server_launch(&mut self, launch: Box<dyn Fn(&Server, bool) -> Launch>) {
        self.server_launch = launch;
    }

    pub fn ssh_hosts(&self) -> SshHosts {
        self.ssh_hosts.clone()
    }

    /// Replaces the names a new server is offered (tests never read the user's own).
    #[cfg(feature = "ui-test")]
    pub fn set_ssh_hosts(&mut self, hosts: SshHosts) {
        self.ssh_hosts = hosts;
    }

    /// The running-state query for one distro.
    pub fn distro_query(&self) -> DistroQuery {
        self.distro_query.clone()
    }

    /// Replaces the running-state query (tests answer for their stand-in distros).
    pub fn set_distro_query(&mut self, query: DistroQuery) {
        self.distro_query = query;
    }

    /// The settings in force.
    pub fn config(&self) -> &Config {
        self.loader.config()
    }

    /// What is wrong with the file as last read, in file order.
    pub fn problems(&self) -> &[Problem] {
        self.loader.problems()
    }

    /// The config file and the logs folder.
    pub fn paths(&self) -> &ConfigPaths {
        self.loader.paths()
    }

    /// How many reloads have put new settings in force since start.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// `[keys]` over the default bindings; `known` is every action id of the registry.
    pub fn keymap(&self, known: impl IntoIterator<Item = &'static str>) -> Keymap {
        // What it warns about is among the problems of the load.
        Keymap::from_config(&self.config().keys, known).0
    }

    /// Every registered distro (`docker-desktop*` removed, hidden ones included) with its state at start, or as a
    /// later running-state query found it ([`AppConfig::set_distro_state`]).
    pub fn distros(&self) -> &[Distro] {
        self.distros.distros()
    }

    /// Records that distro `name` was found in `state` (its bridge ended and it no longer runs).
    pub fn set_distro_state(&mut self, name: &str, state: crate::vm::rail::EnvState) {
        self.distros.set_state(name, state);
    }

    /// Takes over the registrations as the watcher read them ([`DistroList::register`]).
    pub fn register_distros(&mut self, now: &[Registered]) -> Changes {
        self.distros.register(now)
    }

    /// Whether distro `name` is in its first-run setup, when it is neither asked whether it runs nor connected.
    pub fn setting_up(&self, name: &str) -> bool {
        self.distros.setting_up(name)
    }

    /// `[environments] hidden`: environment ids (`wsl:Arch`).
    pub fn hidden(&self) -> &[String] {
        &self.config().environments.hidden
    }

    /// The distros shown: [`AppConfig::distros`] without the hidden ones (AC-RAIL-22).
    pub fn visible_distros(&self) -> Vec<Distro> {
        let environments = &self.config().environments;
        self.distros()
            .iter()
            .filter(|d| !environments.is_hidden(&wsl_env_id(&d.name)))
            .cloned()
            .collect()
    }

    /// The environments to connect to: `native` (launching its core) first, then the visible distros and servers.
    pub fn environments(&self, native: Launch) -> Vec<EnvSpec> {
        let mut environments = environments(native, &self.visible_distros());
        let config = self.config();
        let servers = config.servers().into_iter().map(|server| EnvSpec {
            id: server.env_id().to_string(),
            name: server.name().to_owned(),
            launch: Some(self.server_launch(&server, false)),
        });
        environments.extend(servers.filter(|spec| !config.environments.is_hidden(&spec.id)));
        environments
    }

    /// `core.settings` for environment `env_id`: the native core uses this OS's `[shell]` entry, a distro `unix`, a
    /// server neither.
    /// `None` from a start with an unusable file until it is fixed (AC-CONFIG-03).
    pub fn settings_for(&self, env_id: &str) -> Option<Settings> {
        let os = match (env_id.parse(), NativeOs::CURRENT) {
            (Ok(EnvId::Native), NativeOs::Windows) => CoreOs::Windows,
            (Ok(EnvId::Native), NativeOs::Linux) | (Ok(EnvId::Wsl(_)), _) => CoreOs::Unix,
            (Ok(EnvId::Ssh(_)) | Err(_), _) => CoreOs::Server,
        };
        self.loader.usable().then(|| self.config().core_settings(os))
    }

    /// `config.open`: the file to hand to the opener, recreated from the template when it was deleted.
    pub fn config_path(&self) -> Result<PathBuf, String> {
        self.loader.open_config_path()
    }

    /// "Open logs folder": the folder to hand to the opener.
    pub fn logs_dir(&self) -> &Path {
        self.loader.paths().logs_dir()
    }

    /// Checks `config.toml` for `trigger` (logging its problems); true when new settings are in force,
    /// and the caller pushes `core.settings` once to every core.
    pub fn reload(cx: &mut App, trigger: Trigger) -> bool {
        cx.global_mut::<AppConfig>().check(trigger)
    }

    /// The settings page's change of the key at `path` ([`ConfigLoader::change`]), in force at once like an edit by
    /// hand. True when new settings are in force, as from [`AppConfig::reload`]: also when nothing was written, since
    /// what stopped it may be an edit from outside.
    pub fn change(
        cx: &mut App,
        path: &str,
        edit: impl Fn(&Config) -> Result<Edit, String>,
    ) -> (bool, Result<(), ChangeError>) {
        Self::changed(cx, |loader| loader.change(path, edit))
    }

    /// [`AppConfig::change`] for the entries of `[servers]` ([`ConfigLoader::change_servers`]).
    pub fn change_servers(
        cx: &mut App,
        edit: impl Fn(&Listed) -> Result<Vec<ServerStep>, String>,
    ) -> (bool, Result<(), ChangeError>) {
        Self::changed(cx, |loader| loader.change_servers(edit))
    }

    fn changed(
        cx: &mut App,
        change: impl FnOnce(&ConfigLoader<Box<dyn ConfigFs>>) -> Result<bool, ChangeError>,
    ) -> (bool, Result<(), ChangeError>) {
        let config = cx.global_mut::<AppConfig>();
        let result = change(&config.loader);
        let applied = config.check(if result == Ok(true) {
            Trigger::Action
        } else {
            Trigger::Focus
        });
        (applied, result.map(|_| ()))
    }

    /// The file as last read, for the settings page.
    pub fn loader(&self) -> &ConfigLoader<Box<dyn ConfigFs>> {
        &self.loader
    }

    fn check(&mut self, trigger: Trigger) -> bool {
        let reload = self.loader.check(trigger);
        if reload == Reload::Skipped {
            return false;
        }
        log_problems(self.loader.problems());
        let Reload::Applied(diff) = reload else {
            return false;
        };
        self.generation += 1;
        if let Some(hook) = self.on_applied.as_mut() {
            hook(self.loader.config(), &diff);
        }
        true
    }

    /// Makes the login registration and the app's log follow the config, now and after every reload. A file that is
    /// unusable at the app's start leaves both as they are until it is fixed (AC-CONFIG-03).
    pub fn follow(&mut self) {
        let follow = |config: &Config, diff: &ConfigDiff| {
            if diff.contains(Section::App) {
                reconcile_login(config.app.start_at_login);
            }
            if diff.contains(Section::Log) {
                crate::applog::set_level(&config.log.level);
            }
        };
        if self.loader.usable() {
            follow(self.loader.config(), &ConfigDiff::all());
        }
        self.set_on_applied(Box::new(follow));
    }
}

fn log_problems(problems: &[Problem]) {
    for problem in problems {
        tracing::warn!("{problem}");
    }
}

/// The disk when no config dir could be resolved: no file, and none can be written.
struct NoConfigDir(String);

impl ConfigFs for NoConfigDir {
    fn stamp(&self, _: &Path) -> io::Result<Stamp> {
        Ok(None)
    }

    fn read(&self, _: &Path) -> io::Result<Option<String>> {
        Ok(None)
    }

    fn create_new(&self, _: &Path, _: &str) -> io::Result<()> {
        Err(io::Error::other(format!("no config dir: {}", self.0)))
    }

    fn replace(&self, path: &Path, _: &Stamp, contents: &str) -> io::Result<bool> {
        self.create_new(path, contents).map(|()| true)
    }
}

impl Global for DevMark {}

/// The app's [`DevMark`]: set by [`run`] from the instance layout; unmarked where nothing set it (tests, the e2e
/// app), whatever their `ZOOKEEPR_HOME`.
pub fn dev_mark(cx: &App) -> DevMark {
    cx.try_global::<DevMark>().copied().unwrap_or_default()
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
        titlebar: Some(titlebar_options(
            dev_mark(cx).window_title(WINDOW_TITLE.to_owned()).into(),
        )),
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
pub fn run(background: bool, discover: fn() -> DistroList) {
    let dir = state_dir();
    let lock = match &dir {
        Ok(dir) => match instance::acquire(dir) {
            Ok(Instance::Primary(lock)) => Some(lock),
            // A login launch while the app already runs leaves it as it is (tray-only or not).
            Ok(Instance::Secondary) if background => std::process::exit(0),
            Ok(Instance::Secondary) => second_launch(),
            Err(e) => {
                tracing::error!(error = %e, "running without the single-instance lock");
                None
            }
        },
        Err(_) => None,
    };
    if lock.is_some() {
        crate::errors::begin_run(crate::run_sys::session());
    }
    // A launch that opens the window creates GPUI first and asks for windowed explicitly: the platform then
    // creates the GPU device on a thread (~250 ms on NVIDIA, D25a) while the app loads its state below.
    let early = (!background).then(|| {
        crate::ui::icons::application().with_windowing(WindowingRequest::Windowed(GraphicalEnvironment::detect()))
    });
    let loaded = match &dir {
        Ok(dir) => Some(load_ui_state(dir)),
        Err(e) => {
            tracing::error!(error = e, "no state dir, the window state is not kept");
            None
        }
    };
    let mut config = AppConfig::load(discover());
    config.follow();
    let envs = config.environments(native_launch());
    let mailbox = Mailbox::default();
    let mark = layout_inputs().map_or_else(|_| DevMark::default(), |(_, env, _)| DevMark::of(&env));
    let icon = match tray_sys::start(mark, mailbox.sink()) {
        Ok(icon) => icon,
        Err(e) => {
            tracing::error!(error = %e, "no tray icon, closing the window quits");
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
        cx.set_global(mark);
        if let Err(e) = fonts::register(cx) {
            tracing::error!(error = %format_args!("{e:#}"), "the embedded fonts did not load");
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
                icon: icon.map(|icon| Box::new(icon) as Box<dyn tray_sys::Icon>),
                config,
            },
        );
        TrayApp::listen(&app, mailbox, cx);
        let root = app.read(cx).root().clone();
        crate::ui::root::follow_distros(&root, cx);
        crate::ui::root::follow_updates(&root, cx);
        cx.set_global(Main(app));
    });
    crate::errors::end_run();
    // Held until the app exits.
    drop(lock);
    crate::update_sys::restart(&[]);
    if tray::window_failed() {
        std::process::exit(1);
    }
}

/// Another app holds `app.lock`: ask it to show itself through the native core, then exit (D9, AC-CORE-38).
fn second_launch() -> ! {
    match instance::activate(&native_launch(), instance::ACTIVATE_TIMEOUT) {
        Ok(_) => std::process::exit(0),
        Err(e) => {
            tracing::error!(error = %e, "another zookeepr-app is running and could not be activated");
            crate::errors::flush();
            std::process::exit(1)
        }
    }
}

#[cfg(test)]
mod tests;
