//! `Scenario`: a FIXTURES.md id plus scripted steps, rendered into a `Shot` (TEST-PLAN §2.2).

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use serde::Deserialize;
use zookeepr_app::vm::files::state::Side;

use super::{
    render::{Backend, Driver, Shot},
    spec::Spec,
    ui_dir,
};

/// `tests/ui/fixtures/scenarios/<id>.toml`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fixture {
    pub id: String,
    /// Milestone the scenario is available from (ACCEPTANCE `Avail.`).
    pub available: String,
    /// What this fixture extends: a data base (`base-c3`, the file `fixtures/base-c3.toml`) or another scenario
    /// (`c3-main`). An `app-root` scene connects to the FakeCore of the data base it resolves to.
    #[serde(default)]
    pub base: Option<String>,
    /// Scene builder in `scenes.rs`.
    pub scene: String,
    /// Logical window size; scenes may compute it instead.
    #[serde(default)]
    pub size: Option<[f32; 2]>,
    /// Scales the scenario runs at; the first is the default.
    pub scales: Vec<f32>,
    /// FakeClock start (FIXTURES.md: fixed clock), read once the app has its `Clock` seam.
    #[serde(default = "default_clock")]
    #[allow(dead_code)]
    pub clock: String,
    /// The text of `config.toml` at the start; an empty file without it.
    #[serde(default)]
    pub config: String,
    /// Inputs after the first frame (FIXTURES.md §1 `[[step]]`), run before the scenario's own steps.
    #[serde(default)]
    pub step: Vec<FixtureStep>,
}

/// One `[[step]]`: the chord bound to an action, literal keys, typed text, a click at an element, Ctrl held
/// over a terminal cell, or an app action dispatched directly, on a fixture row (`dispatch` + `target`, FIXTURES §1).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureStep {
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub keys: Option<String>,
    #[serde(default, rename = "type")]
    pub text: Option<String>,
    #[serde(default)]
    pub click: Option<String>,
    /// Column and row of the visible terminal the pointer rests on while Ctrl is held.
    #[serde(default)]
    pub ctrl_hover: Option<[u16; 2]>,
    /// The same without Ctrl.
    #[serde(default)]
    pub hover: Option<[u16; 2]>,
    #[serde(default)]
    pub dispatch: Option<String>,
    /// The fixture id (`p_*`, `w_*`, `g_*`) a `dispatch` acts on, or the tab (`t_*`) the Edit modal opens on.
    #[serde(default)]
    pub target: Option<String>,
}

/// `dispatch` of app action `id` on the root, on the core's row for fixture id `target` of `base`.
fn dispatch(driver: &mut Driver, id: &str, target: Option<&str>, base: Option<&str>) {
    use zookeepr_app::{
        ui::root::{Editable, RootView},
        vm::tree::RowKey,
    };
    let root = driver
        .cx
        .update_window(driver.window, |view, _, _| view.downcast::<RootView>())
        .expect("window open")
        .unwrap_or_else(|_| panic!("dispatch {id}: the scene's root is not a RootView"));
    let tab = target.filter(|target| target.starts_with("t_")).zip(base);
    let tab = tab.map(|(target, base)| Editable::Tab(super::fake_core::real_id(base, target)));
    let key = target.filter(|_| tab.is_none()).map(|target| {
        let base = base.unwrap_or_else(|| panic!("dispatch {id} target {target}: no data base"));
        let real = super::fake_core::real_id(base, target);
        match (target.split_once('_').map(|(kind, _)| kind), real.split_once('/')) {
            (Some("g"), Some((project, name))) => RowKey::Group {
                project: project.to_owned(),
                name: name.to_owned(),
            },
            (Some("p"), _) => RowKey::Project(real),
            _ => RowKey::Worktree(real),
        }
    });
    let ran = driver
        .cx
        .update_window(driver.window, |_, window, cx| {
            root.update(cx, |root, cx| match (&tab, &key) {
                (Some(tab), _) => root.edit_thing(tab, window, cx),
                (None, Some(key)) => root.open_edit(id, key, window, cx),
                (None, None) => root.hand(cx).run_action(id, window, cx),
            })
        })
        .expect("window open");
    assert!(ran, "dispatch {id} {target:?}: nothing ran");
}

impl FixtureStep {
    fn run(&self, driver: &mut Driver, base: Option<&str>) {
        if let Some(id) = &self.dispatch {
            dispatch(driver, id, self.target.as_deref(), base);
        }
        if let Some(id) = &self.click {
            driver.click(&ui_id_of(id, base));
        }
        if let Some([col, row]) = self.ctrl_hover {
            driver.ctrl_hover(col, row);
        }
        if let Some([col, row]) = self.hover {
            driver.cell_hover(col, row, gpui::Modifiers::default());
        }
        if let Some(action) = &self.action {
            let chord = Spec::get().raw["keys"][action.as_str()]
                .as_str()
                .unwrap_or_else(|| panic!("ui-spec [keys] has no chord for {action:?}"));
            driver.keys(&chord.to_lowercase().replace('+', "-"));
        }
        if let Some(keys) = &self.keys {
            driver.keys(keys);
        }
        if let Some(text) = &self.text {
            driver.type_text(text);
        }
    }
}

/// A ui id whose key is a fixture id (`tabs.tab:t_nvim`) with the core's id in its place (`tabs.tab:t_1a2b3c4d`).
fn ui_id_of(id: &str, base: Option<&str>) -> String {
    match (id.split_once(':'), base) {
        (Some((path, key)), Some(base)) => match super::fake_core::try_real_id(base, key) {
            Some(real) => format!("{path}:{real}"),
            None => id.to_owned(),
        },
        _ => id.to_owned(),
    }
}

fn default_clock() -> String {
    "2026-12-13T14:32:00+00:00".into()
}

pub fn fixture_path(id: &str) -> PathBuf {
    ui_dir().join("fixtures/scenarios").join(format!("{id}.toml"))
}

impl Fixture {
    /// Loads a scenario fixture; an id without a file is refused (FIXTURES.md is the source of ids).
    pub fn load(id: &str) -> Fixture {
        let path = fixture_path(id);
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|_| panic!("unknown scenario {id:?}: no fixture at {}", path.display()));
        let mut table: toml::Table = toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        // `[[delta]]` edits are FakeCore's, read by `Fixture::own_deltas`; `[window]`'s `titlebar` and `visible`
        // are read by `Fixture::client_decorations` and `Fixture::visible`. `s-notify`'s window focus, status
        // `[[timeline]]` and `[expect]` totals (FIXTURES §7.11) are replayed against a daemon by
        // `tests/notify_timeline.rs` and replayed against the notifier by `src/vm/attention_tests.rs`, not by this
        // harness, and so are the `[app]` overrides of its variant `s-notify-no-toasts` and the `[[route]]` states
        // of `f3-tray-toast`. The Agents page's `[[setup]]` rows (FIXTURES §7.12) are
        // `fake_core::setup_rows`' and the data of `tests/ui/skills.rs`' fake daemons; `s-cli-spawn`'s `[[spawn]]`
        // is the CLI call `tests/ui/env_switch.rs` makes. The `[[usage]]` readings (and `s-usage-thresholds`'
        // state B, `[[usage_b]]`) are `usage_fixture`'s. All are read by `Fixture::raw`.
        for key in [
            "delta", "window", "timeline", "expect", "setup", "app", "route", "spawn", "usage", "usage_b",
        ] {
            table.remove(key);
        }
        let fixture: Fixture = toml::Value::Table(table)
            .try_into()
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(fixture.id, id, "{}: id does not match the file name", path.display());
        assert!(!fixture.scales.is_empty(), "{}: no scales", path.display());
        fixture
    }

    /// The data base this fixture's state comes from, following scenario bases (`s-narrow` → `c3-main` →
    /// `base-c3`); `None` for synthetic scenes.
    pub fn data_base(&self) -> Option<String> {
        let base = self.base.as_deref()?;
        if ui_dir().join("fixtures").join(format!("{base}.toml")).is_file() {
            return Some(base.to_owned());
        }
        assert_ne!(base, self.id, "{}: a fixture cannot extend itself", self.id);
        Fixture::load(base).data_base()
    }

    /// This fixture's own model edits on its data base before FakeCore seeds it (FIXTURES.md §1 `[[delta]]`;
    /// FakeCore's `apply_delta` documents the ops).
    pub fn own_deltas(&self) -> Vec<toml::Table> {
        let path = fixture_path(&self.id);
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let table: toml::Table = toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        match table.get("delta") {
            None => Vec::new(),
            Some(toml::Value::Array(rows)) => rows
                .iter()
                .map(|row| {
                    row.as_table()
                        .cloned()
                        .unwrap_or_else(|| panic!("{}: a [[delta]] is not a table", path.display()))
                })
                .collect(),
            Some(_) => panic!("{}: `delta` is not an array of tables", path.display()),
        }
    }

    /// A FIXTURES §1 `[window]` key, from this fixture's file or else the nearest scenario it extends; `None` when
    /// none sets it (or the fixture is built in code, without a file).
    fn window_key(&self, key: &str) -> Option<toml::Value> {
        if !fixture_path(&self.id).is_file() {
            return None;
        }
        if let Some(value) = Fixture::raw(&self.id).get("window").and_then(|w| w.get(key)) {
            return Some(value.clone());
        }
        match self.base.as_deref() {
            Some(base) if !ui_dir().join("fixtures").join(format!("{base}.toml")).is_file() => {
                Fixture::load(base).window_key(key)
            }
            _ => None,
        }
    }

    /// `[window] titlebar`: `custom` (the default: on Linux the compositor left the decorations to the client, so
    /// the strip draws the caption buttons) or `ssd` (it drew its own).
    pub fn client_decorations(&self) -> bool {
        match self.window_key("titlebar") {
            None => true,
            Some(value) => match value.as_str() {
                Some("custom") => true,
                Some("ssd") => false,
                _ => panic!("{}: [window] titlebar {value} is not custom or ssd", self.id),
            },
        }
    }

    /// `[app] files`: the side the sidebar "Files and changes" is open on at the start; closed without it.
    pub fn files_side(&self) -> Option<Side> {
        if !fixture_path(&self.id).is_file() {
            return None;
        }
        let side = Fixture::raw(&self.id).get("app")?.get("files")?.clone();
        Some(
            side.try_into()
                .unwrap_or_else(|e| panic!("{}: [app] files: {e}", self.id)),
        )
    }

    /// `[window] visible`: false for a tray-only scene, which has no app frame (`f3-tray-toast`).
    pub fn visible(&self) -> bool {
        self.window_key("visible")
            .map(|v| {
                v.as_bool()
                    .unwrap_or_else(|| panic!("{}: [window] visible is not a bool", self.id))
            })
            .unwrap_or(true)
    }

    /// The fixture file as a table, for the keys `Fixture` itself does not model (`[[setup]]`, `[expect]`).
    pub fn raw(id: &str) -> toml::Table {
        let path = fixture_path(id);
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    /// The `[[delta]]` edits of this fixture's chain of scenario bases, the farthest base's first.
    pub fn deltas(&self) -> Vec<toml::Table> {
        let mut deltas = match self.base.as_deref() {
            Some(base) if !ui_dir().join("fixtures").join(format!("{base}.toml")).is_file() => {
                Fixture::load(base).deltas()
            }
            _ => Vec::new(),
        };
        deltas.extend(self.own_deltas());
        deltas
    }

    /// The FakeCore this fixture connects to: its data base, or `<base>~<id>` when its chain carries `[[delta]]`
    /// edits (keyed by the nearest fixture that adds some, so scenarios sharing an edited base share its core).
    pub fn core_key(&self) -> Option<String> {
        let base = self.data_base()?;
        if !self.own_deltas().is_empty() {
            return Some(format!("{base}~{}", self.id));
        }
        match self.base.as_deref() {
            Some(parent) if !ui_dir().join("fixtures").join(format!("{parent}.toml")).is_file() => {
                Fixture::load(parent).core_key()
            }
            _ => Some(base),
        }
    }

    /// Every fixture under `tests/ui/fixtures/scenarios/`, sorted by id.
    pub fn all() -> Vec<Fixture> {
        let dir = ui_dir().join("fixtures/scenarios");
        let mut ids: Vec<String> = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                (path.extension()? == "toml").then(|| path.file_stem()?.to_str().map(String::from))?
            })
            .collect();
        ids.sort();
        ids.iter().map(|id| Fixture::load(id)).collect()
    }
}

type Step = Box<dyn FnOnce(&mut Driver)>;

pub struct Scenario {
    pub fixture: Fixture,
    pub scale: f32,
    pub size: Option<(f32, f32)>,
    pub backend: Backend,
    steps: Vec<(String, Step)>,
}

/// Process-wide shot cache keyed by scenario, step labels, scale and backend (TEST-PLAN §2.2). A case asking for a
/// shot another case is rendering waits for it, untimed, instead of rendering it again.
static SHOTS: LazyLock<Mutex<HashMap<String, Arc<ShotCell>>>> = LazyLock::new(Mutex::default);

/// One cached shot, set once by the case that claimed it first.
#[derive(Default)]
struct ShotCell {
    claimed: AtomicBool,
    shot: OnceLock<Arc<Shot>>,
}

impl Scenario {
    pub fn new(id: &str) -> Scenario {
        let fixture = Fixture::load(id);
        let scale = fixture.scales[0];
        let size = fixture.size.map(|[w, h]| (w, h));
        Scenario {
            fixture,
            scale,
            size,
            backend: Backend::selected(),
            steps: Vec::new(),
        }
    }

    pub fn scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.size = Some((width, height));
        self
    }

    pub fn backend(mut self, backend: Backend) -> Self {
        self.backend = backend;
        self
    }

    /// A scripted step, run inside the deterministic context before capture. The label is part of the cache
    /// key, so two different steps must carry different labels.
    pub fn step(mut self, label: &str, step: impl FnOnce(&mut Driver) + 'static) -> Self {
        self.steps.push((label.to_string(), Box::new(step)));
        self
    }

    /// [`Shot::variant`]: `~<w>x<h>` for a window size other than the fixture's, then `~<step labels>` slugged.
    fn variant(&self) -> String {
        let mut variant = String::new();
        if let Some((w, h)) = self
            .size
            .filter(|&size| Some(size) != self.fixture.size.map(|[w, h]| (w, h)))
        {
            variant.push_str(&format!("~{w}x{h}"));
        }
        if !self.steps.is_empty() {
            let labels: Vec<&str> = self.steps.iter().map(|(label, _)| label.as_str()).collect();
            let slug: String = labels
                .join("-")
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() {
                        c.to_ascii_lowercase()
                    } else {
                        '-'
                    }
                })
                .collect();
            variant.push('~');
            variant.push_str(&slug);
        }
        variant
    }

    /// The shot's key in [`SHOTS`]. A frame shows the ids of the FakeCore copy it was drawn from, so the key names
    /// the copy this case is on: a case on none yet joins one that has the shot.
    fn cache_key(&self) -> String {
        let labels: Vec<&str> = self.steps.iter().map(|(label, _)| label.as_str()).collect();
        let frame = format!(
            "{}|{}|{}|{:?}|{:?}",
            self.fixture.id,
            labels.join(">"),
            self.scale,
            self.size,
            self.backend
        );
        let Some(base) = self.fixture.core_key().filter(|_| self.fixture.scene == "app-root") else {
            return frame;
        };
        let copy = super::fake_core::copy_with(&base, |at| {
            SHOTS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(&format!("{frame}|{at}"))
        });
        format!("{frame}|{copy}")
    }

    /// Opens the scenario's window without capturing, for tests that drive it step by step. An `app-root` scene
    /// with a data base is connected to its FakeCore first; after every step the app settles again (a resize
    /// repaints the terminal).
    pub fn open(self) -> Driver {
        let mut driver = Driver::open(&self.fixture, self.scale, self.size, self.backend);
        let connected = self.fixture.scene == "app-root" && self.connect(&mut driver);
        let settle = |driver: &mut Driver| {
            driver.cx.run_until_parked();
            if connected {
                super::fake_core::settle(driver);
            }
        };
        let base = self.fixture.core_key();
        for step in &self.fixture.step {
            step.run(&mut driver, base.as_deref());
            settle(&mut driver);
        }
        for (_, step) in self.steps {
            step(&mut driver);
            settle(&mut driver);
        }
        driver
    }

    /// Connects the root to the FakeCore of the fixture's data base (with its deltas); false without one.
    fn connect(&self, driver: &mut Driver) -> bool {
        let Some(base) = self.fixture.core_key() else {
            return false;
        };
        super::fake_core::connect(driver, &base);
        true
    }

    /// The shot of this scenario if a case already rendered it, without rendering one.
    pub fn cached(&self) -> Option<Arc<Shot>> {
        let key = self.cache_key();
        let cell = SHOTS.lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned()?;
        let shot = cell.shot.get()?.clone();
        super::report::attach_shot(&shot);
        Some(shot)
    }

    /// Renders (or reuses) the shot of this scenario (a variant's under its own [`Shot::variant`] name).
    pub fn render(self) -> Arc<Shot> {
        let key = self.cache_key();
        let cell = SHOTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(key)
            .or_default()
            .clone();
        let variant = self.variant();
        let render = || {
            let mut driver = self.open();
            let mut shot = driver.capture();
            shot.variant = variant;
            shot.text = Some(Arc::new(driver.text_dump()));
            let shot = Arc::new(shot);
            super::report::shot_rendered(&shot);
            shot
        };
        // The first case to ask renders; a later one waits outside its budget, as for a FakeCore's connected app
        // (and renders itself only if the first one failed).
        let shot = if cell.claimed.swap(true, Ordering::AcqRel) {
            super::report::untimed(|| cell.shot.get_or_init(render).clone())
        } else {
            cell.shot.get_or_init(render).clone()
        };
        super::report::attach_shot(&shot);
        shot
    }
}
