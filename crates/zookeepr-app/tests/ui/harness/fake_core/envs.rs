//! A FakeCore scene's app as the fixture's `[app]` has it (`ui.json` and `config.toml` in the temp
//! `ZOOKEEPR_HOME`): the distros discovery found, the native environment's OS, the rail's order and each
//! environment's selection; and the environments its root connects to.

use std::{
    collections::BTreeMap,
    io,
    path::Path,
    time::{Duration, SystemTime},
};

use gpui::HeadlessAppContext;
use zookeepr_app::{
    conn::env::EnvSpec,
    ui::window::AppConfig,
    vm::{
        config::{ConfigFs, ConfigPaths, Stamp},
        rail::{Distro, NATIVE_ID, NativeOs, wsl_env_id},
        ui_state::{EnvSelection, UiState},
    },
};

use super::FakeCore;

/// `config.toml` that never changes, with this text.
#[derive(Clone)]
struct Fixed(&'static str);

impl ConfigFs for Fixed {
    fn mtime(&self, _: &Path) -> io::Result<Stamp> {
        Ok(Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1)))
    }
    fn read(&self, _: &Path) -> io::Result<Option<String>> {
        Ok(Some(self.0.to_owned()))
    }
    fn create_new(&self, _: &Path, _: &str) -> io::Result<()> {
        Err(io::ErrorKind::AlreadyExists.into())
    }
}

/// The app's config over an empty `config.toml` that never changes, with `distros` as discovery found them.
pub fn config(distros: Vec<Distro>) -> AppConfig {
    config_with("", distros)
}

/// [`config`] over a `config.toml` that reads `text`.
pub fn config_with(text: &'static str, distros: Vec<Distro>) -> AppConfig {
    AppConfig::new(
        Box::new(Fixed(text)),
        ConfigPaths::new(Path::new("/cfg"), Path::new("/state")),
        distros,
    )
}

/// Sets up the app of the FakeCore scene `key` before its root is built: discovery found the fixture's distros and
/// the native environment runs the OS it is named after (`Windows`). Returns the root's `ui.json`: the rail's
/// order, the selected environment, and each seeded environment's project, worktree and tab.
pub fn prepare(cx: &mut HeadlessAppContext, key: &str) -> UiState {
    let core = super::super::report::untimed(|| FakeCore::get(key));
    let distros = core
        .envs
        .iter()
        .filter(|env| env.id != NATIVE_ID)
        .map(|env| {
            assert_eq!(env.id, wsl_env_id(&env.name), "{key}: {} is not a WSL distro", env.id);
            Distro {
                name: env.name.clone(),
                state: env.state,
                guid: None,
            }
        })
        .collect();
    let native = core
        .envs
        .iter()
        .find(|env| env.id == NATIVE_ID)
        .map(|env| match env.name.as_str() {
            "Windows" => NativeOs::Windows,
            "Linux" => NativeOs::Linux,
            other => panic!("{key}: native environment {other:?} is neither Windows nor Linux"),
        });
    cx.update(|cx| {
        cx.set_global(config(distros));
        if let Some(os) = native {
            zookeepr_app::ui::root::set_test_native_os(cx, os);
        }
    });
    let selection: BTreeMap<String, EnvSelection> = core
        .envs
        .iter()
        .filter_map(|env| {
            let (project, worktree, tab) = env.core.as_ref()?.selection.clone()?;
            let selection = EnvSelection {
                project: Some(project),
                tab_per_worktree: tab.map(|tab| (worktree.clone(), tab)).into_iter().collect(),
                worktree: Some(worktree),
            };
            Some((env.id.clone(), selection))
        })
        .collect();
    UiState {
        env_order: core.env_order.clone(),
        selected_env: Some(core.envs[core.selected].id.clone()),
        selection,
        ..UiState::default()
    }
}

impl FakeCore {
    /// The environments the root connects to, in the fixture's order: a connected one to its core, a stopped one
    /// to none.
    pub(super) fn specs(&self) -> Vec<EnvSpec> {
        self.envs
            .iter()
            .map(|env| EnvSpec {
                id: env.id.clone(),
                name: env.name.clone(),
                launch: env.core.as_ref().map(|core| core.launch.clone()),
            })
            .collect()
    }
}
