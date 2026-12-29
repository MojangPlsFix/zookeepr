//! `ui.json`, the app's view state (M1.U3, M1.U4, M2.D2; D9, D52, D53; PLAN §State shapes, §Atomic writes): window
//! geometry, panel visibility, collapsed projects, zoom, the persisted environment order, the selected environment
//! and each environment's selection (project, worktree, tab per worktree).
//!
//! Pure decisions (window placement; the schema, load recovery table and names shared with the daemon store are
//! `zookeepr_proto::statefile`) plus the publication and load procedures, sequenced over the small [`UiFs`] trait so
//! their order and fault handling are unit-tested.
//! The real filesystem lives in `ui/window.rs`. Writes follow the daemon store's procedure (tmp + fsync, copy to
//! `.bak`, rename, parent fsync); an unparsable file is quarantined as `<f>.corrupt-<unix>`, never overwritten.
//! The same [`Store`] keeps the environment snapshots (`envs/*.json`, `vm/env_snapshot.rs`), each a [`Document`]. The
//! app saves both off the UI thread (`vm/saver.rs`).
//!
//! Migration: an older version climbs its ladder in memory and the next save writes it, the old bytes kept as
//! `.bak`. A newer build's file (PLAN §State files) is left as it is and blocks saving. A `ui.json` written before
//! M2.D2 is the same version without the per-environment keys; they load as empty and the next save writes them,
//! every other key unchanged.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use zookeepr_proto::errors::ErrorsFile;
use zookeepr_proto::statefile::{self, Migration, Parsed, Schema, StateFile};
pub use zookeepr_proto::statefile::{Plan, bak_path, quarantine_name, tmp_path};

use crate::vm::distro_list::Added;
use crate::vm::files::bar;
use crate::vm::files::recent::Recent;
use crate::vm::files::state::seen::Kept;
use crate::vm::files::state::{Side, shown};
use crate::vm::files::ticks::Ticks;
use crate::vm::metrics::{ZoomState, ZoomStep};
use crate::vm::programs;
use crate::vm::tabs::Harness;
use crate::vm::update::Memory;

/// The file name inside the app state dir (PLAN §Paths).
pub const FILE_NAME: &str = "ui.json";
/// The schema version this build reads and writes.
pub const VERSION: u32 = StateFile::Ui.version();
/// Cosmetic writes are debounced 300–500 ms (PLAN §Atomic writes, Timing).
pub const SAVE_DEBOUNCE_MS: u64 = 400;
/// First-run window size, logical px (`metrics.window`).
pub const DEFAULT_WINDOW: (f32, f32) = (1280.0, 800.0);
/// `metrics.panel.width`: the default panel width including its right hairline (D26).
pub const DEFAULT_PANEL_WIDTH: u32 = 220;
/// A restored window must overlap some display by this much in both axes, so its caption (the 32 px tab strip,
/// `metrics.strip.height`) stays reachable; otherwise it opens centred.
pub const MIN_VISIBLE: f32 = 32.0;

/// The whole `ui.json` document. Missing keys take their defaults; `version` is checked before this is parsed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
    pub version: u32,
    /// `None` until the window has been placed once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowGeometry>,
    pub panel: PanelState,
    pub files: FilesState,
    pub collapsed_projects: Vec<String>,
    /// The chrome's zoom step from 100 % ([`ZoomState::ui`]); read through [`UiState::zoom_state`], which clamps.
    pub zoom: i32,
    /// The terminal's zoom step from 100 % ([`ZoomState::terminal`]), independent of the chrome's (AC-A11Y-09).
    pub terminal_zoom: i32,
    /// The user's environment order for the rail (`RailInput::order`, AC-RAIL-03).
    pub env_order: Vec<String>,
    /// The environment selected when the app last ran.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_env: Option<String>,
    /// Per environment id: what was selected in it (AC-RAIL-19).
    pub selection: BTreeMap<String, EnvSelection>,
    /// The program of the last tab made from the new-tab chooser (`claude`, `shell`, …, or the row of one of the
    /// user's own): preselected on the next open (AC-TABS-21, AC-TABS-29).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_new_tab_kind: Option<String>,
    /// The update notice's memory (D55).
    pub updates: Memory,
    /// The environments whose `command_notice` was shown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub command_told: Vec<String>,
    /// The WSL distros the user added; `None` until the first start that found any decided about those of an older app.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distros: Option<Vec<Added>>,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            version: VERSION,
            window: None,
            panel: PanelState::default(),
            files: FilesState::default(),
            collapsed_projects: Vec::new(),
            zoom: 0,
            terminal_zoom: 0,
            env_order: Vec::new(),
            selected_env: None,
            selection: BTreeMap::new(),
            last_new_tab_kind: None,
            updates: Memory::default(),
            command_told: Vec::new(),
            distros: None,
        }
    }
}

/// One environment's selection: its current project and worktree, and the visible tab of each worktree.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvSelection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    pub tab_per_worktree: BTreeMap<String, String>,
}

impl UiState {
    /// What was selected in environment `env`.
    pub fn env_selection(&self, env: &str) -> Option<&EnvSelection> {
        self.selection.get(env)
    }

    /// Environment `env` is gone for good: nothing of it stays.
    pub fn forget_env(&mut self, env: &str) {
        self.env_order.retain(|other| other != env);
        self.selection.remove(env);
        self.files.forget_env(env);
        self.command_told.retain(|told| told != env);
        self.selected_env.take_if(|selected| selected == env);
    }

    /// Worktree `worktree` of project `project` became current in `env`.
    pub fn record_worktree(&mut self, env: &str, project: &str, worktree: &str) {
        let selection = self.selection.entry(env.to_owned()).or_default();
        selection.project = Some(project.to_owned());
        selection.worktree = Some(worktree.to_owned());
    }

    /// Tab `tab` became the visible one of `worktree` in `env`.
    pub fn record_tab(&mut self, env: &str, worktree: &str, tab: &str) {
        let tabs = &mut self.selection.entry(env.to_owned()).or_default().tab_per_worktree;
        tabs.insert(worktree.to_owned(), tab.to_owned());
    }

    /// A tab of `kind` was made from the new-tab chooser; true when that changes what the next open preselects.
    pub fn record_new_tab_kind(&mut self, kind: Harness) -> bool {
        let changed = self.new_tab_kind() != Some(kind);
        if changed {
            self.last_new_tab_kind = Some(kind.id().to_owned());
        }
        changed
    }

    /// The program the new-tab chooser preselects; `None` (the first entry, the shell) when unset or unknown.
    pub fn new_tab_kind(&self) -> Option<Harness> {
        self.last_new_tab_kind.as_deref().and_then(Harness::from_id)
    }

    /// As [`Self::record_new_tab_kind`], for the row `key` of one of the user's own programs.
    pub fn record_new_tab_program(&mut self, key: &str) -> bool {
        let changed = self.last_new_tab_kind.as_deref() != Some(key);
        if changed {
            self.last_new_tab_kind = Some(key.to_owned());
        }
        changed
    }

    /// The row of the user's own program the new-tab chooser preselects, while the file still has it.
    pub fn new_tab_program(&self) -> Option<&str> {
        let key = self.last_new_tab_kind.as_deref()?;
        programs::of_row(key).map(|_| key)
    }

    /// The tab last visible in `worktree` of `env`.
    pub fn remembered_tab(&self, env: &str, worktree: &str) -> Option<&str> {
        self.env_selection(env)?
            .tab_per_worktree
            .get(worktree)
            .map(String::as_str)
    }

    /// The index in `envs` (environment ids) to select at start: the saved environment while it is listed, else
    /// the first.
    pub fn start_env<'a>(&self, envs: impl IntoIterator<Item = &'a str>) -> usize {
        let saved = self.selected_env.as_deref();
        envs.into_iter().position(|id| Some(id) == saved).unwrap_or(0)
    }

    /// Both zoom levels, each clamped to the zoom table (a hand-edited step out of range opens at the nearest end).
    pub fn zoom_state(&self) -> ZoomState {
        ZoomState {
            ui: ZoomStep::new(self.zoom),
            terminal: ZoomStep::new(self.terminal_zoom),
        }
    }

    /// Records both zoom levels for the next save.
    pub fn set_zoom_state(&mut self, zoom: ZoomState) {
        self.zoom = zoom.ui.step();
        self.terminal_zoom = zoom.terminal.step();
    }
}

/// The restore bounds of the main window in logical px, and whether it was maximized.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub maximized: bool,
}

/// The collapsible panel (D26). Its width is resizable from M1.U25; until then it stays at the default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelState {
    pub width: u32,
    pub visible: bool,
    pub agents_collapsed: bool,
    /// The Attention section's height cap set by its splitter (logical px); `null`: the default (M3.U13).
    pub attention_height: Option<u32>,
    /// The Agents section's height cap set by its splitter (logical px); `null`: the default (M3.U13).
    pub agents_height: Option<u32>,
}

impl Default for PanelState {
    fn default() -> Self {
        Self {
            width: DEFAULT_PANEL_WIDTH,
            visible: true,
            agents_collapsed: false,
            attention_height: None,
            agents_height: None,
        }
    }
}

/// The sidebar "Files and changes".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilesState {
    pub width: u32,
    pub visible: bool,
    pub side: Side,
    /// A change shows its old lines beside the new ones where there is room.
    pub split: bool,
    /// The kinds of files that are shown as their code, and not as what it is for.
    pub code: Vec<shown::Kind>,
    /// Per environment id and worktree id: the open folders.
    pub open: OfWorktrees<Vec<String>>,
    /// The same: the changed files he ticked as seen, and the files he opened last.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub ticks: OfWorktrees<Ticks>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub recent: OfWorktrees<Recent>,
}

/// Something of each worktree, by environment id and worktree id.
type OfWorktrees<T> = BTreeMap<String, BTreeMap<String, T>>;

fn of_worktree<'a, T>(all: &'a OfWorktrees<T>, env: &str, worktree: &str) -> Option<&'a T> {
    all.get(env)?.get(worktree)
}

/// `now` is that of `worktree`; true when that is new. An `empty` one takes no place.
fn record<T: Default + PartialEq>(all: &mut OfWorktrees<T>, env: &str, worktree: &str, now: T, empty: bool) -> bool {
    let same = match of_worktree(all, env, worktree) {
        Some(before) => *before == now,
        None => empty,
    };
    if same {
        return false;
    }
    let worktrees = all.entry(env.to_owned()).or_default();
    if empty {
        worktrees.remove(worktree);
    } else {
        worktrees.insert(worktree.to_owned(), now);
    }
    all.retain(|_, worktrees| !worktrees.is_empty());
    true
}

impl Default for FilesState {
    fn default() -> Self {
        Self {
            width: bar::DEFAULT_WIDTH,
            visible: false,
            side: Side::default(),
            split: false,
            code: Vec::new(),
            open: BTreeMap::new(),
            ticks: BTreeMap::new(),
            recent: BTreeMap::new(),
        }
    }
}

impl FilesState {
    /// The folders left open in `worktree` of environment `env`.
    pub fn open_in(&self, env: &str, worktree: &str) -> Vec<String> {
        of_worktree(&self.open, env, worktree).cloned().unwrap_or_default()
    }

    /// All that is remembered of the files of `worktree`.
    pub fn kept_in(&self, env: &str, worktree: &str) -> Kept {
        Kept {
            open: self.open_in(env, worktree),
            ticks: of_worktree(&self.ticks, env, worktree).cloned().unwrap_or_default(),
            recent: of_worktree(&self.recent, env, worktree).cloned().unwrap_or_default(),
        }
    }

    /// `kept` is what is to be remembered now; true when something of it is new.
    pub fn record(&mut self, env: &str, worktree: &str, kept: Kept) -> bool {
        let Kept { open, ticks, recent } = kept;
        let (no_ticks, no_recent) = (ticks.is_empty(), recent.is_empty());
        // Each of them, whatever the others say.
        self.record_open(env, worktree, open)
            | record(&mut self.ticks, env, worktree, ticks, no_ticks)
            | record(&mut self.recent, env, worktree, recent, no_recent)
    }

    fn forget_env(&mut self, env: &str) {
        self.open.remove(env);
        self.ticks.remove(env);
        self.recent.remove(env);
    }

    /// `open` are the open folders of `worktree` now; true when that is new. One without any takes no place.
    pub fn record_open(&mut self, env: &str, worktree: &str, open: Vec<String>) -> bool {
        let empty = open.is_empty();
        record(&mut self.open, env, worktree, open, empty)
    }

    /// Of environment `env` only the worktrees `listed` are remembered.
    pub fn keep(&mut self, env: &str, listed: impl Fn(&str) -> bool) {
        fn keep<T>(all: &mut OfWorktrees<T>, env: &str, listed: &impl Fn(&str) -> bool) {
            if let Some(worktrees) = all.get_mut(env) {
                worktrees.retain(|worktree, _| listed(worktree));
            }
        }
        keep(&mut self.open, env, &listed);
        keep(&mut self.ticks, env, &listed);
        keep(&mut self.recent, env, &listed);
    }
}

/// A logical-px rectangle (a display's visible bounds, a window's bounds).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    fn overlaps_enough(&self, other: &Rect) -> bool {
        let ox = (self.x + self.w).min(other.x + other.w) - self.x.max(other.x);
        let oy = (self.y + self.h).min(other.y + other.h) - self.y.max(other.y);
        ox >= MIN_VISIBLE && oy >= MIN_VISIBLE
    }
}

/// Where the main window opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    /// Centred on the primary display at this size.
    Centered { w: f32, h: f32 },
    /// At the saved restore bounds, maximized or not.
    At { bounds: Rect, maximized: bool },
}

/// The opening placement: the saved geometry when it is non-empty and still reachable on one of `displays`
/// (an unknown display list trusts it), else centred at the saved size, else the first-run default.
pub fn placement(saved: Option<&WindowGeometry>, displays: &[Rect]) -> Placement {
    let Some(g) = saved.filter(|g| g.w > 0 && g.h > 0) else {
        return Placement::Centered {
            w: DEFAULT_WINDOW.0,
            h: DEFAULT_WINDOW.1,
        };
    };
    let bounds = Rect {
        x: g.x as f32,
        y: g.y as f32,
        w: g.w as f32,
        h: g.h as f32,
    };
    if displays.is_empty() || displays.iter().any(|d| d.overlaps_enough(&bounds)) {
        Placement::At {
            bounds,
            maximized: g.maximized,
        }
    } else {
        Placement::Centered {
            w: bounds.w,
            h: bounds.h,
        }
    }
}

/// The geometry to persist for restore bounds `bounds` (logical px, rounded).
pub fn geometry(bounds: Rect, maximized: bool) -> WindowGeometry {
    WindowGeometry {
        x: bounds.x.round() as i32,
        y: bounds.y.round() as i32,
        // Float-to-int casts saturate: a negative size becomes 0, which `placement` ignores.
        w: bounds.w.round() as u32,
        h: bounds.h.round() as u32,
        maximized,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Schema and recovery decisions

/// A JSON document the [`Store`] keeps: an object with a top-level numeric `version`.
pub trait Document: Clone + Default + Serialize + DeserializeOwned {
    /// The version this build reads and writes, and the ladder up to it.
    const SCHEMA: Schema;
    /// The document's `version` field, which every save sets to the schema's current one.
    fn version_mut(&mut self) -> &mut u32;
}

impl Document for UiState {
    const SCHEMA: Schema = Schema {
        current: VERSION,
        ladder: &[
            Migration {
                from: 1,
                // Up to alpha 5 it held which release a notification had told about.
                apply: |mut doc| {
                    if let Some(updates) = doc.get_mut("updates").and_then(serde_json::Value::as_object_mut) {
                        updates.remove("notified");
                    }
                    Ok(doc)
                },
            },
            Migration {
                from: 2,
                // Up to alpha 6 there was no sidebar for the files, whose defaults are its first state.
                apply: Ok,
            },
            Migration {
                from: 3,
                // Up to alpha 7 a file was always shown as its code.
                apply: Ok,
            },
            Migration {
                from: 4,
                // Version 4 had no tables to keep as code.
                apply: Ok,
            },
            Migration {
                from: 5,
                // Up to version 5 every distro was an environment. Which of them the user had in use takes the
                // snapshots to tell (`distro_list::used_before`).
                apply: Ok,
            },
            Migration {
                from: 6,
                // Version 6 had no diagrams to keep as code.
                apply: Ok,
            },
            Migration {
                from: 7,
                // Version 7 remembered no ticks of changed files, and not which files were opened last.
                apply: Ok,
            },
        ],
    };

    fn version_mut(&mut self) -> &mut u32 {
        &mut self.version
    }
}

/// `app-errors.json`.
impl Document for ErrorsFile {
    const SCHEMA: Schema = zookeepr_proto::errors::SCHEMA;

    fn version_mut(&mut self) -> &mut u32 {
        &mut self.version
    }
}

/// The verdict on one file.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind<D> {
    Missing,
    /// Not JSON, no numeric `version`, an older version the ladder cannot lift, or a shape that does not parse.
    Unusable,
    /// Written by a newer build.
    TooNew(u32),
    /// Usable, migrated when it was older.
    Ok(D),
}

impl<D> Kind<D> {
    fn verdict(&self) -> statefile::Kind {
        match self {
            Kind::Missing => statefile::Kind::Missing,
            Kind::Unusable => statefile::Kind::Unusable,
            Kind::TooNew(version) => statefile::Kind::TooNew(*version),
            Kind::Ok(_) => statefile::Kind::Ok,
        }
    }
}

/// The JSON object's `version`, if it has a valid one.
fn version_of(bytes: &[u8]) -> Option<u32> {
    statefile::version_of(&serde_json::from_slice(bytes).ok()?)
}

/// Parses a document's bytes into a verdict.
pub fn parse<D: Document>(bytes: &[u8]) -> Kind<D> {
    match statefile::parse(bytes, &D::SCHEMA) {
        Parsed::Unusable(_) => Kind::Unusable,
        Parsed::TooNew(version) => Kind::TooNew(version),
        Parsed::Ok { value, .. } => Kind::Ok(value),
    }
}

/// The bytes written for `doc`, always at this build's version.
pub fn to_bytes<D: Document>(doc: &D) -> Vec<u8> {
    let mut current = doc.clone();
    *current.version_mut() = D::SCHEMA.current;
    // Serializing plain structs of numbers, bools and strings (string-keyed maps only) cannot fail.
    statefile::to_bytes(&current).unwrap_or_default()
}

/// What `load` does with the verdicts on the primary and `.bak` ([`statefile::decide`]).
pub fn decide<D>(primary: &Kind<D>, bak: &Kind<D>) -> Plan {
    statefile::decide(primary.verdict(), bak.verdict())
}

// ---------------------------------------------------------------------------------------------------------------
// IO procedures

/// A step of the publication at which tests inject a fault (`store.<name>`, as in the daemon store).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultPoint {
    AfterTmp,
    AfterBak,
    MidReplace,
    BeforeDirSync,
}

impl FaultPoint {
    pub const ALL: [FaultPoint; 4] = [
        FaultPoint::AfterTmp,
        FaultPoint::AfterBak,
        FaultPoint::MidReplace,
        FaultPoint::BeforeDirSync,
    ];
}

/// The filesystem operations of the store, from any thread. Thin: every decision is made above.
pub trait UiFs: Send + Sync {
    /// The file's bytes, `None` when it does not exist.
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>>;
    fn create_dir_all(&self, dir: &Path) -> io::Result<()>;
    /// `create_new` + write all + fsync; `AlreadyExists` when `path` exists.
    fn create_new_synced(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    /// Atomic rename over an existing destination.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Rename that fails with `AlreadyExists` instead of replacing.
    fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn sync_dir(&self, dir: &Path) -> io::Result<()>;
    fn remove(&self, path: &Path) -> io::Result<()>;
    /// Fault-injection seam; the real filesystem never fails here.
    fn checkpoint(&self, point: FaultPoint) -> io::Result<()>;
}

/// Where a save failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Creating the state dir or writing the temp file.
    Temp,
    Backup,
    Replace,
    /// The new content is published; only the directory fsync failed.
    DirSync,
    /// Load refused the files (a newer build's, or unreadable): saving would destroy them.
    Blocked,
}

#[derive(Debug)]
pub struct SaveError {
    pub stage: Stage,
    pub source: io::Error,
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "write failed at {:?}: {}", self.stage, self.source)
    }
}

impl std::error::Error for SaveError {}

fn at(stage: Stage) -> impl Fn(io::Error) -> SaveError {
    move |source| SaveError { stage, source }
}

/// Where the loaded state came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Primary,
    Backup,
    /// Defaults: first run, or nothing usable (logged).
    Empty,
    /// Defaults, and saving is blocked (see [`Stage::Blocked`]).
    Refused,
}

/// The result of [`Store::load`]: the state in force plus what happened, for the app log.
#[derive(Debug)]
pub struct Loaded<D = UiState> {
    pub state: D,
    pub source: Source,
    /// Files renamed to `*.corrupt-*`.
    pub quarantined: Vec<PathBuf>,
    /// Problems worth an error-level log line (each names the file).
    pub problems: Vec<String>,
}

/// One document file, loaded and saved with the D53 procedures.
pub struct Store<D> {
    fs: Arc<dyn UiFs>,
    file: PathBuf,
    pid: u32,
    blocked: bool,
    doc: PhantomData<fn() -> D>,
}

/// `ui.json` in one state dir.
pub type UiStore = Store<UiState>;

impl UiStore {
    /// `pid` names the temp files (`ui.json.tmp.<pid>`).
    pub fn new(fs: Box<dyn UiFs>, state_dir: &Path, pid: u32) -> Self {
        Store::at(Arc::from(fs), state_dir.join(FILE_NAME), pid)
    }
}

impl<D: Document> Store<D> {
    fn at(fs: Arc<dyn UiFs>, file: PathBuf, pid: u32) -> Self {
        Self {
            fs,
            file,
            pid,
            blocked: false,
            doc: PhantomData,
        }
    }

    /// The store of another document at `relative` to this one's directory (an `envs/*.json` snapshot), over
    /// the same filesystem.
    pub fn sibling<E: Document>(&self, relative: &Path) -> Store<E> {
        Store::at(self.fs.clone(), self.dir().join(relative), self.pid)
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The directory holding the file.
    pub fn dir(&self) -> &Path {
        self.file.parent().unwrap_or_else(|| Path::new("."))
    }

    fn quarantine(&self, path: &Path, unix_secs: u64) -> io::Result<PathBuf> {
        let mut attempt = 0;
        loop {
            let target = quarantine_name(path, unix_secs, attempt);
            match self.fs.rename_noreplace(path, &target) {
                Ok(()) => return Ok(target),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempt < 999 => attempt += 1,
                Err(e) => return Err(e),
            }
        }
    }

    fn probe(&self, path: &Path) -> io::Result<Kind<D>> {
        Ok(self.fs.read(path)?.map_or(Kind::Missing, |bytes| parse(&bytes)))
    }

    /// Loads with `.bak` recovery and quarantine. A refused or unreadable file blocks every later save, so a
    /// newer build's state is never overwritten.
    pub fn load(&mut self, unix_secs: u64) -> Loaded<D> {
        let mut loaded = Loaded {
            state: D::default(),
            source: Source::Empty,
            quarantined: Vec::new(),
            problems: Vec::new(),
        };
        let bak = bak_path(&self.file);
        let primary = match self.probe(&self.file) {
            Ok(Kind::Ok(state)) => {
                loaded.state = state;
                loaded.source = Source::Primary;
                return loaded;
            }
            Ok(kind) => kind,
            Err(e) => {
                loaded
                    .problems
                    .push(format!("{}: unreadable: {e}", self.file.display()));
                return self.refuse(loaded);
            }
        };
        // `.bak` is read only when the primary is not usable.
        let bak_kind = match self.probe(&bak) {
            Ok(kind) => kind,
            Err(e) => {
                loaded.problems.push(format!("{}: unreadable: {e}", bak.display()));
                return self.refuse(loaded);
            }
        };
        let (quarantine_primary, quarantine_bak) = match decide(&primary, &bak_kind) {
            Plan::UsePrimary => (false, false),
            Plan::UseBackup { quarantine_primary } => (quarantine_primary, false),
            Plan::Empty {
                quarantine_primary,
                quarantine_bak,
            } => (quarantine_primary, quarantine_bak),
            Plan::Refuse { version } => {
                let file = self.file.display();
                loaded.problems.push(if version > D::SCHEMA.current {
                    format!("{file}: version {version} is newer than {}", D::SCHEMA.current)
                } else {
                    format!("{file}: holds data of a newer build that this one does not know; left as it is")
                });
                return self.refuse(loaded);
            }
        };
        let file = self.file.clone();
        for (bad, path) in [(quarantine_primary, &file), (quarantine_bak, &bak)] {
            if !bad {
                continue;
            }
            match self.quarantine(path, unix_secs) {
                Ok(target) => {
                    loaded
                        .problems
                        .push(format!("{}: unusable, kept as {}", path.display(), target.display()));
                    loaded.quarantined.push(target);
                }
                Err(e) => {
                    loaded
                        .problems
                        .push(format!("{}: unusable and not quarantined: {e}", path.display()));
                    return self.refuse(loaded);
                }
            }
        }
        if let Kind::Ok(state) = bak_kind {
            loaded.state = state;
            loaded.source = Source::Backup;
        }
        loaded
    }

    fn refuse(&mut self, mut loaded: Loaded<D>) -> Loaded<D> {
        self.blocked = true;
        loaded.source = Source::Refused;
        loaded
    }

    /// `create_new_synced`, replacing a stale leftover of a crashed run with the same pid.
    fn write_fresh(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        match self.fs.create_new_synced(path, bytes) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                self.fs.remove(path)?;
                self.fs.create_new_synced(path, bytes)
            }
            other => other,
        }
    }

    /// Deletes the file and its `.bak`; one that is not there is as good.
    pub fn delete(&self) -> io::Result<()> {
        for path in [&self.file, &bak_path(&self.file)] {
            match self.fs.remove(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }

    /// Copies the current file to `.bak` through its own temp; a current file without a `version` envelope is
    /// quarantined instead, so it can never replace a good `.bak`.
    fn backup(&self, bak_tmp: &Path, unix_secs: u64) -> io::Result<()> {
        let Some(current) = self.fs.read(&self.file)? else {
            return Ok(());
        };
        if version_of(&current).is_none() {
            return self.quarantine(&self.file, unix_secs).map(drop);
        }
        self.write_fresh(bak_tmp, &current)?;
        self.fs.rename(bak_tmp, &bak_path(&self.file))
    }

    fn publish_before_commit(&self, tmp: &Path, bak_tmp: &Path, bytes: &[u8], unix_secs: u64) -> Result<(), SaveError> {
        let fs = &*self.fs;
        if let Some(dir) = self.file.parent() {
            fs.create_dir_all(dir).map_err(at(Stage::Temp))?;
        }
        self.write_fresh(tmp, bytes).map_err(at(Stage::Temp))?;
        fs.checkpoint(FaultPoint::AfterTmp).map_err(at(Stage::Temp))?;
        self.backup(bak_tmp, unix_secs).map_err(at(Stage::Backup))?;
        fs.checkpoint(FaultPoint::AfterBak).map_err(at(Stage::Backup))?;
        fs.checkpoint(FaultPoint::MidReplace).map_err(at(Stage::Replace))?;
        fs.rename(tmp, &self.file).map_err(at(Stage::Replace))
    }

    /// Atomically publishes `state`: temp + fsync, copy the current file to `.bak`, rename over it, fsync the
    /// directory. Before the commit any failure removes the temp files and leaves the file untouched.
    pub fn save(&self, state: &D, unix_secs: u64) -> Result<(), SaveError> {
        if self.blocked {
            return Err(SaveError {
                stage: Stage::Blocked,
                source: io::Error::other("the file was not loaded; saving would overwrite it"),
            });
        }
        let tmp = tmp_path(&self.file, self.pid);
        let bak_tmp = tmp_path(&bak_path(&self.file), self.pid);
        if let Err(e) = self.publish_before_commit(&tmp, &bak_tmp, &to_bytes(state), unix_secs) {
            // Best effort: whichever temp the failure never reached does not exist.
            let _ = self.fs.remove(&tmp);
            let _ = self.fs.remove(&bak_tmp);
            return Err(e);
        }
        self.fs
            .checkpoint(FaultPoint::BeforeDirSync)
            .and_then(|()| self.fs.sync_dir(self.dir()))
            .map_err(at(Stage::DirSync))
    }
}

#[cfg(test)]
mod compat_tests;
#[cfg(test)]
mod files_tests;
#[cfg(test)]
pub(crate) mod tests;
