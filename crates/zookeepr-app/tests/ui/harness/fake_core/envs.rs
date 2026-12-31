//! A FakeCore scene's app as the fixture's `[app]` has it (`ui.json` and `config.toml` in the temp
//! `ZOOKEEPR_HOME`): the distros discovery found, the native environment's OS, the rail's order and each
//! environment's selection; and the environments its root connects to.

use std::{collections::BTreeMap, path::Path};

use gpui::HeadlessAppContext;
use zookeepr_app::{
    conn::env::EnvSpec,
    ui::window::AppConfig,
    vm::{
        config::ConfigPaths,
        rail::{Distro, NATIVE_ID, NativeOs, wsl_env_id},
        ui_state::{EnvSelection, UiState},
    },
};

use super::FakeCore;
use crate::harness::config::MemConfig;

/// The app's config over an empty `config.toml`, with `distros` as discovery found them.
pub fn config(distros: Vec<Distro>) -> AppConfig {
    config_over(MemConfig::default(), distros)
}

/// [`config`] over a `config.toml` that reads `text`.
pub fn config_with(text: &str, distros: Vec<Distro>) -> AppConfig {
    config_over(MemConfig::new(text), distros)
}

/// [`config`] over `file`, which the test keeps to edit it.
pub fn config_over(file: MemConfig, distros: Vec<Distro>) -> AppConfig {
    AppConfig::new(
        Box::new(file),
        ConfigPaths::new(Path::new("/cfg"), Path::new("/state")),
        distros,
    )
}

/// `text` with each `{home}…` of a double-quoted TOML string as the path this platform's core has there.
fn under_home(text: &str, home: &str) -> String {
    let mut parts = text.split("{home}");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (rest, after) = part.split_at(part.find('"').unwrap_or(part.len()));
        let path = format!("{home}{}", rest.replace('/', std::path::MAIN_SEPARATOR_STR));
        out.push_str(&path.replace('\\', "\\\\"));
        out.push_str(after);
    }
    out
}

/// Sets up the app of the FakeCore scene `key` before its root is built: discovery found the fixture's distros and
/// the native environment runs the OS it is named after (`Windows`). Returns the root's `ui.json`: the rail's
/// order, the selected environment, and each seeded environment's project, worktree and tab. `text` is the scene's
/// `config.toml`, in which `{home}` is the folder of the selected one, and which a test finds as the [`MemConfig`] global; its `[servers]` are the fixture's `ssh:` environments.
pub fn prepare(cx: &mut HeadlessAppContext, key: &str, text: &str) -> UiState {
    let core = FakeCore::get(key);
    let distros = core
        .envs
        .iter()
        .filter(|env| env.id != NATIVE_ID && !env.id.starts_with("ssh:"))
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
        let home = core.envs[core.selected]
            .core
            .as_ref()
            .map(|core| core.home.to_string_lossy());
        let file = MemConfig::new(&under_home(text, home.as_deref().unwrap_or_default()));
        cx.set_global(file.clone());
        cx.set_global(config_over(file, distros));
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
