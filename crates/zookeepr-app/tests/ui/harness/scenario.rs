//! `Scenario`: a FIXTURES.md id plus scripted steps, rendered into a `Shot` (TEST-PLAN §2.2).

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex},
};

use serde::Deserialize;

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
    /// Inputs after the first frame (FIXTURES.md §1 `[[step]]`), run before the scenario's own steps.
    #[serde(default)]
    pub step: Vec<FixtureStep>,
}

/// One `[[step]]`: the chord bound to an action, literal keys, typed text, a click at an element, or an app
/// action dispatched directly, on a fixture row (`dispatch` + `target`, FIXTURES §1).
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
    #[serde(default)]
    pub dispatch: Option<String>,
    /// The fixture id (`p_*`, `w_*`, `g_*`) a `dispatch` acts on.
    #[serde(default)]
    pub target: Option<String>,
}

/// `dispatch` of app action `id` on the root, on the core's row for fixture id `target` of `base`.
fn dispatch(driver: &mut Driver, id: &str, target: Option<&str>, base: Option<&str>) {
    use zookeepr_app::{ui::root::RootView, vm::tree::RowKey};
    let root = driver
        .cx
        .update_window(driver.window, |view, _, _| view.downcast::<RootView>())
        .expect("window open")
        .unwrap_or_else(|_| panic!("dispatch {id}: the scene's root is not a RootView"));
    let key = target.map(|target| {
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
            root.update(cx, |root, cx| match &key {
                Some(key) => root.open_edit(id, key, window, cx),
                None => root.run_action(id, window, cx),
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
            driver.click(id);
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
        let fixture: Fixture = toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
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

/// Process-wide shot cache keyed by scenario, step labels, scale and backend (TEST-PLAN §2.2).
static SHOTS: LazyLock<Mutex<HashMap<String, Arc<Shot>>>> = LazyLock::new(Mutex::default);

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

    fn cache_key(&self) -> String {
        let labels: Vec<&str> = self.steps.iter().map(|(label, _)| label.as_str()).collect();
        format!(
            "{}|{}|{}|{:?}|{:?}",
            self.fixture.id,
            labels.join(">"),
            self.scale,
            self.size,
            self.backend
        )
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
        let base = self.fixture.data_base();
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

    /// Connects the root to the FakeCore of the fixture's data base; false without one. FakeCore's tabs run POSIX
    /// shell programs, so elsewhere such a scenario is skipped.
    fn connect(&self, driver: &mut Driver) -> bool {
        let Some(base) = self.fixture.data_base() else {
            return false;
        };
        if !cfg!(target_os = "linux") {
            panic!(
                "skipped(backend): {} needs FakeCore, whose tabs run POSIX shell programs",
                self.fixture.id
            );
        }
        super::fake_core::connect(driver, &base);
        true
    }

    /// Renders (or reuses) the shot of this scenario.
    pub fn render(self) -> Arc<Shot> {
        let key = self.cache_key();
        let cached = SHOTS.lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned();
        let shot = cached.unwrap_or_else(|| {
            let shot = Arc::new(self.open().capture());
            super::report::shot_rendered(&shot);
            SHOTS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key, shot.clone());
            shot
        });
        super::report::attach_shot(&shot);
        shot
    }
}
