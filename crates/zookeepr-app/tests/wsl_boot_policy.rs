//! The D42 boot rule (M3.A13; AC-WSL-53, AC-WSL-54) over an in-memory filesystem and fake WSL discovery: at start
//! the app connects (and so boots) only the distros whose cached `envs/wsl-<hash8>.json` had live agent terminals,
//! plus the selected environment, and the snapshot carries that flag. The login launch (`--background`, tray-only)
//! and a normal start run the same session start (`RootView::connect_detached` / `connect`), so one decision covers
//! both. Hermetic and part of the mutation suite (`fast_wsl_boot_policy`).

use std::cell::Cell;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};
use zookeepr_app::vm::boot;
use zookeepr_app::vm::env_snapshot::{EnvKey, Snapshots};
use zookeepr_app::vm::rail::EnvState;
use zookeepr_app::vm::ui_state::{FaultPoint, UiFs, UiState, UiStore};
use zookeepr_app::wsl::{self, Lxss, LxssKey, WslHost};
use zookeepr_proto::msg::TerminalInfo;

const STATE: &str = "/h/state";
const DISTROS: [(&str, &str); 4] = [
    ("{A0000000-0000-4000-8000-00000000000A}", "Ubuntu"),
    ("{B0000000-0000-4000-8000-00000000000B}", "Debian"),
    ("{C0000000-0000-4000-8000-00000000000C}", "Arch"),
    ("{D0000000-0000-4000-8000-00000000000D}", "Fedora"),
];

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().expect("held for one step")
}

/// Files in memory; every read is recorded.
#[derive(Clone, Default)]
struct Mem {
    files: Arc<Mutex<BTreeMap<PathBuf, Vec<u8>>>>,
    reads: Arc<Mutex<Vec<PathBuf>>>,
}

impl UiFs for Mem {
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        lock(&self.reads).push(path.to_path_buf());
        Ok(lock(&self.files).get(path).cloned())
    }
    fn create_dir_all(&self, _: &Path) -> io::Result<()> {
        Ok(())
    }
    fn create_new_synced(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut files = lock(&self.files);
        if files.contains_key(path) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        files.insert(path.to_path_buf(), bytes.to_vec());
        Ok(())
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let mut files = lock(&self.files);
        let bytes = files.remove(from).ok_or(io::ErrorKind::NotFound)?;
        files.insert(to.to_path_buf(), bytes);
        Ok(())
    }
    fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<()> {
        if lock(&self.files).contains_key(to) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.rename(from, to)
    }
    fn sync_dir(&self, _: &Path) -> io::Result<()> {
        Ok(())
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        lock(&self.files)
            .remove(path)
            .map(drop)
            .ok_or(io::ErrorKind::NotFound.into())
    }
    fn checkpoint(&self, _: FaultPoint) -> io::Result<()> {
        Ok(())
    }
}

fn ui(fs: &Mem) -> UiStore {
    UiStore::new(Box::new(fs.clone()), Path::new(STATE), 7)
}

/// Fake discovery: the four registrations, none running; every `wsl.exe` discovery would run is counted.
#[derive(Default)]
struct Registry {
    spawns: Cell<u32>,
}

impl WslHost for Registry {
    fn read_lxss(&self) -> Option<Lxss> {
        Some(Lxss {
            default_guid: Some(DISTROS[0].0.to_owned()),
            subkeys: DISTROS
                .iter()
                .map(|(guid, name)| LxssKey {
                    guid: (*guid).to_owned(),
                    name: Some((*name).to_owned()),
                    version: Some(2),
                    state: Some(1),
                    run_oobe: None,
                })
                .collect(),
        })
    }
    fn service_present(&self) -> bool {
        true
    }
    fn list_quiet(&self) -> Result<Vec<u8>, String> {
        self.spawns.set(self.spawns.get() + 1);
        Ok(Vec::new())
    }
    fn list_running(&self) -> Result<Vec<u8>, String> {
        self.spawns.set(self.spawns.get() + 1);
        Ok(Vec::new())
    }
}

/// The app's environments as discovery gives them: native, then each distro with its key and rail state.
fn environments(registry: &Registry) -> Vec<(EnvKey, EnvState)> {
    let native = EnvKey {
        id: "native".into(),
        name: "Windows".into(),
        guid: None,
    };
    let discovered = wsl::discover(registry, &[]).distros;
    let states = wsl::rail_distros(&discovered);
    std::iter::once((native, EnvState::Connected))
        .chain(discovered.iter().zip(states).map(|(d, rail)| {
            let key = EnvKey {
                id: d.env_id(),
                name: d.name.clone(),
                guid: d.guid.clone(),
            };
            (key, rail.state)
        }))
        .collect()
}

fn tab(env: &str, id: &str, harness: Option<&str>, running: bool) -> TerminalInfo {
    serde_json::from_value(json!({
        "id": id, "title": "t", "env": env, "cwd": "/home/u", "worktree": "/home/u",
        "kind": if harness.is_some() { "command" } else { "shell" }, "harness": harness, "running": running,
        "persistence": "durable",
    }))
    .expect("tab")
}

/// What the app saw before it stopped: a running agent in Ubuntu, a running shell in Debian, an agent that exited
/// in Arch; Fedora never connected, so it has no snapshot.
fn seed(fs: &Mem, registry: &Registry) {
    let mut snapshots = Snapshots::default();
    for (key, _) in environments(registry) {
        if key.id != "wsl:Fedora" {
            snapshots.open(&ui(fs), key, 0);
        }
    }
    snapshots.update(
        "wsl:Ubuntu",
        &[],
        &[],
        &[tab("wsl:Ubuntu", "t_00000001", Some("claude"), true)],
        0,
    );
    snapshots.update(
        "wsl:Debian",
        &[],
        &[],
        &[tab("wsl:Debian", "t_00000002", None, true)],
        0,
    );
    snapshots.update(
        "wsl:Arch",
        &[],
        &[],
        &[tab("wsl:Arch", "t_00000003", Some("pi"), false)],
        0,
    );
    snapshots.flush(1);
}

/// The environments one app start with `ui.json` `selected_env` connects. Which `wsl.exe` the links then spawn over
/// time is the session's and is not shown here (the journey E2E-23 runs the real app).
fn start(fs: &Mem, registry: &Registry, selected_env: &str) -> Vec<String> {
    let envs = environments(registry);
    let mut snapshots = Snapshots::default();
    for (key, _) in &envs {
        snapshots.open(&ui(fs), key.clone(), 0);
    }
    let ui_state = UiState {
        selected_env: Some(selected_env.to_owned()),
        ..UiState::default()
    };
    let selected = ui_state.start_env(envs.iter().map(|(k, _)| k.id.as_str()));
    envs.iter()
        .enumerate()
        .filter(|(i, (key, state))| boot::connects_at_start(*state, snapshots.had_live_agents(&key.id), *i == selected))
        .map(|(_, (key, _))| key.id.clone())
        .collect()
}

#[test]
fn boots_live_agent_distros_and_selected_only() {
    // AC-WSL-53
    let (fs, registry) = (Mem::default(), Registry::default());
    seed(&fs, &registry);
    assert!(
        environments(&registry)
            .iter()
            .all(|(k, state)| k.id == "native" || *state == EnvState::Stopped),
        "every distro is stopped"
    );
    let discovery = registry.spawns.get();
    lock(&fs.reads).clear();

    assert_eq!(start(&fs, &registry, "wsl:Arch"), ["native", "wsl:Ubuntu", "wsl:Arch"]);
    assert_eq!(start(&fs, &registry, "native"), ["native", "wsl:Ubuntu"]);

    assert_eq!(registry.spawns.get(), discovery, "the start runs no wsl.exe of its own");
    for read in lock(&fs.reads).iter() {
        let text = read.to_string_lossy();
        assert!(read.starts_with(Path::new(STATE).join("envs")), "{text}");
        assert!(!text.contains("wsl$") && !text.contains("wsl.localhost"), "{text}");
    }
}

#[test]
fn snapshot_live_agent_flag() {
    // AC-WSL-54
    let (fs, registry) = (Mem::default(), Registry::default());
    let ubuntu = environments(&registry)
        .into_iter()
        .map(|(key, _)| key)
        .find(|k| k.id == "wsl:Ubuntu")
        .expect("Ubuntu");
    let file = Path::new(STATE).join(ubuntu.relative().expect("a snapshot path"));
    let name = file.file_name().expect("file name").to_string_lossy().into_owned();
    assert!(!name.contains(':'), "{name}");
    let saved = || -> Value { serde_json::from_slice(&lock(&fs.files)[&file]).expect("json") };
    let mut snapshots = Snapshots::default();
    snapshots.open(&ui(&fs), ubuntu, 0);
    let agent = |running| tab("wsl:Ubuntu", "t_00000001", Some("claude"), running);
    let shell = tab("wsl:Ubuntu", "t_00000002", None, true);

    snapshots.update("wsl:Ubuntu", &[], &[], &[shell.clone(), agent(true)], 0);
    snapshots.flush(1);
    let doc = saved();
    assert_eq!(doc["had_live_agents"], true);
    assert_eq!(doc["env"], "wsl:Ubuntu");
    assert_eq!(doc["guid"], DISTROS[0].0);

    snapshots.update("wsl:Ubuntu", &[], &[], &[shell, agent(false)], 1_000);
    snapshots.flush(2);
    assert_eq!(saved()["had_live_agents"], false, "every agent there exited");
}
