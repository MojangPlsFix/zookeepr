//! `Scenario`: a FIXTURES.md id plus scripted steps, rendered into a `Shot` (TEST-PLAN §2.2).

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex},
};

use serde::Deserialize;

use super::{
    render::{Backend, Driver, Shot},
    ui_dir,
};

/// `tests/ui/fixtures/scenarios/<id>.toml`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fixture {
    pub id: String,
    /// Milestone the scenario is available from (ACCEPTANCE `Avail.`).
    pub available: String,
    /// The fixture this one extends (`c3-main`); FakeCore loads it once the app has a transport seam.
    #[serde(default)]
    #[allow(dead_code)]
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

    /// Opens the scenario's window without capturing, for tests that drive it step by step.
    pub fn open(self) -> Driver {
        let mut driver = Driver::open(&self.fixture, self.scale, self.size, self.backend);
        for (_, step) in self.steps {
            step(&mut driver);
            driver.cx.run_until_parked();
        }
        driver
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
