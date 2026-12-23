//! Environment snapshots (`envs/*.json`, M2.D2; D9, D37, D42; RS-F3, RA-F22) over an in-memory filesystem and fake
//! WSL discovery: what a snapshot holds, a stopped distro drawn from its cache with nothing spawned or read beyond
//! `<state>/envs/`, and two distros through rename, unregister and re-register. AC-PROJ-33, AC-PROJ-34,
//! AC-PROJ-35. Hermetic and part of the mutation suite (`fast_env_snapshot`).

use std::cell::Cell;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};
use zookeepr_app::vm::env_chooser;
use zookeepr_app::vm::env_snapshot::{self, EnvKey, Snapshots};
use zookeepr_app::vm::rail::{EnvState, RailInput, RailModel};
use zookeepr_app::vm::tree::Tree;
use zookeepr_app::vm::ui_state::{FaultPoint, SAVE_DEBOUNCE_MS, UiFs, UiStore};
use zookeepr_app::wsl::{self, Lxss, LxssKey, WslHost};
use zookeepr_proto::layout::hash8;
use zookeepr_proto::model::{EnvId, ProjectView, Worktree};

const STATE: &str = "/h/state";
const GUID_A: &str = "{A0000000-0000-4000-8000-00000000000A}";
const GUID_B: &str = "{B0000000-0000-4000-8000-00000000000B}";
const GUID_C: &str = "{C0000000-0000-4000-8000-00000000000C}";

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().expect("held for one step")
}

/// Files in memory; every read is recorded.
#[derive(Clone, Default)]
struct Mem {
    files: Arc<Mutex<BTreeMap<PathBuf, Vec<u8>>>>,
    reads: Arc<Mutex<Vec<PathBuf>>>,
}

impl Mem {
    fn json(&self, file: &str) -> Value {
        let bytes = self.bytes(file).unwrap_or_else(|| panic!("{file} written"));
        serde_json::from_slice(&bytes).expect("json")
    }

    fn bytes(&self, file: &str) -> Option<Vec<u8>> {
        lock(&self.files).get(&Path::new(STATE).join(file)).cloned()
    }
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

/// Fake discovery: the registry's registrations; every `wsl.exe` the discovery would run is counted.
struct Registry {
    keys: Vec<(&'static str, &'static str)>,
    spawns: Cell<u32>,
}

impl Registry {
    fn new(keys: &[(&'static str, &'static str)]) -> Self {
        Self {
            keys: keys.to_vec(),
            spawns: Cell::new(0),
        }
    }

    /// The listed environments' keys, as the app opens their snapshots.
    fn keys(&self) -> Vec<EnvKey> {
        wsl::discover(self, &[])
            .distros
            .iter()
            .map(|d| EnvKey {
                id: d.env_id(),
                name: d.name.clone(),
                guid: d.guid.clone(),
            })
            .collect()
    }

    /// The rail's environment ids for this discovery.
    fn rail(&self) -> Vec<String> {
        let input = RailInput {
            native: Some(EnvState::Connected),
            distros: wsl::rail_distros(&wsl::discover(self, &[]).distros),
            ..RailInput::default()
        };
        RailModel::build(&input).envs.into_iter().map(|e| e.id).collect()
    }
}

impl WslHost for Registry {
    fn read_lxss(&self) -> Option<Lxss> {
        Some(Lxss {
            default_guid: self.keys.first().map(|(g, _)| (*g).to_owned()),
            subkeys: self
                .keys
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

fn project(env: &str, id: &str, name: &str, extra: Value) -> ProjectView {
    let mut base = json!({"env": env, "id": id, "name": name, "root": format!("/home/u/src/{name}"), "kind": "git",
                          "order": 0});
    if let (Some(base), Some(extra)) = (base.as_object_mut(), extra.as_object()) {
        base.extend(extra.clone());
    }
    serde_json::from_value(base).expect("project")
}

fn worktree(env: &str, id: &str, project: &str, path: &str, main: bool, group: Option<&str>) -> Worktree {
    serde_json::from_value(json!({
        "id": id, "project": project, "env": env, "name": path.rsplit('/').next(), "path": path, "main": main,
        "order": 0, "branch": if main { "main" } else { "login-fix" }, "group": group,
        "status": {"ahead": 2, "behind": 1, "staged": 1, "unstaged": 3, "untracked": 4, "conflicted": 0},
    }))
    .expect("worktree")
}

/// `wsl:Ubuntu`'s lists: `app` (alias, icon, colour, group `Features` with one worktree), then `dots`.
fn ubuntu_lists(env: &str) -> (Vec<ProjectView>, Vec<Worktree>) {
    let projects = vec![
        project(
            env,
            "p_0000000a",
            "app",
            json!({"alias": "My app", "icon": {"nf": "cod-rocket"}, "color": "clay",
                   "groups": [{"name": "Features"}]}),
        ),
        project(env, "p_0000000b", "dots", json!({})),
    ];
    let worktrees = vec![
        worktree(env, "w_000000a1", "p_0000000a", "/home/u/src/app", true, None),
        worktree(
            env,
            "w_000000a2",
            "p_0000000a",
            "/home/u/src/app.worktrees/login-fix",
            false,
            Some("Features"),
        ),
        worktree(env, "w_000000b1", "p_0000000b", "/home/u/src/dots", true, None),
    ];
    (projects, worktrees)
}

fn file_of(guid: &str) -> String {
    format!("envs/wsl-{}.json", hash8(&guid.to_lowercase()))
}

fn keys_of(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value.as_object().expect("object").keys().map(String::as_str).collect();
    keys.sort_unstable();
    keys
}

#[test]
fn snapshot_holds_project_tree_without_git_counts() {
    // AC-PROJ-33
    let fs = Mem::default();
    let registry = Registry::new(&[(GUID_A, "Ubuntu")]);
    let mut snapshots = Snapshots::default();
    let native = EnvKey {
        id: "native".into(),
        name: "Windows".into(),
        guid: None,
    };
    snapshots.open(&ui(&fs), native, 0);
    for key in registry.keys() {
        snapshots.open(&ui(&fs), key, 0);
    }
    snapshots.flush(1);
    let (projects, worktrees) = ubuntu_lists("wsl:Ubuntu");
    // A burst of upserts on the injected clock; the one armed write is due within 500 ms of the last.
    let mut last = 0;
    for (at, upto) in [(10_000, 1), (10_100, 2), (10_250, 3)] {
        snapshots.update("wsl:Ubuntu", &projects, &worktrees[..upto], &[], at);
        last = at;
    }
    let due = snapshots.due().expect("a write is armed");
    assert!(due >= last && due - last <= 500, "due at {due}, last upsert at {last}");
    assert!(due - 10_000 <= SAVE_DEBOUNCE_MS);
    snapshots.flush(2);
    let doc = fs.json(&file_of(GUID_A));
    assert_eq!(
        (doc["env"].as_str(), doc["name"].as_str()),
        (Some("wsl:Ubuntu"), Some("Ubuntu"))
    );
    let listed: Vec<&str> = doc["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect();
    assert_eq!(listed, ["p_0000000a", "p_0000000b"], "user order");
    let app = &doc["projects"][0];
    for key in [
        "id",
        "name",
        "alias",
        "icon",
        "color",
        "kind",
        "root",
        "groups",
        "worktrees",
    ] {
        assert!(app.get(key).is_some(), "{key} in {app}");
    }
    assert_eq!(
        (app["alias"].as_str(), app["color"].as_str(), app["icon"]["nf"].as_str()),
        (Some("My app"), Some("clay"), Some("cod-rocket"))
    );
    assert_eq!(app["groups"], json!([{"name": "Features"}]));
    let wts = app["worktrees"].as_array().expect("worktrees");
    let ids: Vec<&str> = wts.iter().filter_map(|w| w["id"].as_str()).collect();
    assert_eq!(ids, ["w_000000a1", "w_000000a2"], "user order");
    assert_eq!(keys_of(&wts[1]), ["branch", "group", "id", "main", "name", "path"]);
    assert_eq!(
        (
            wts[1]["group"].as_str(),
            wts[1]["branch"].as_str(),
            wts[1]["main"].as_bool()
        ),
        (Some("Features"), Some("login-fix"), Some(false))
    );
    let text = doc.to_string();
    for counter in [
        "ahead",
        "behind",
        "staged",
        "unstaged",
        "untracked",
        "conflicted",
        "status",
    ] {
        assert!(!text.contains(counter), "{counter} in {text}");
    }
    // `envs/native.json` is maintained the same way.
    let (native_projects, native_worktrees) = ubuntu_lists("native");
    snapshots.update("native", &native_projects[1..], &native_worktrees[2..], &[], 20_000);
    snapshots.flush(3);
    let native = fs.json("envs/native.json");
    assert_eq!(native["env"].as_str(), Some("native"));
    assert_eq!(native["projects"][0]["worktrees"][0]["id"].as_str(), Some("w_000000b1"));
    assert_eq!(fs.json(&file_of(GUID_A))["projects"].as_array().map(Vec::len), Some(2));
}

#[test]
fn stopped_env_renders_from_cache_without_boot() {
    // AC-PROJ-34
    let fs = Mem::default();
    let registry = Registry::new(&[(GUID_A, "Ubuntu")]);
    let key = registry.keys().remove(0);
    let (projects, worktrees) = ubuntu_lists("wsl:Ubuntu");
    let mut before = Snapshots::default();
    before.open(&ui(&fs), key.clone(), 0);
    before.update(&key.id, &projects, &worktrees, &[], 0);
    before.flush(1);
    let spawned = registry.spawns.get();
    lock(&fs.reads).clear();

    // The next start, Ubuntu stopped: the model is built from the snapshot alone.
    let mut snapshots = Snapshots::default();
    let cached = snapshots.open(&ui(&fs), key.clone(), 0).cached.expect("cached");
    let env = EnvId::Wsl("Ubuntu".into());
    let (got_projects, got_worktrees) = env_snapshot::tree(&cached, &env);
    let ids = |w: &[Worktree]| {
        w.iter()
            .map(|w| (w.id.clone(), w.project.clone(), w.group.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&got_worktrees), ids(&worktrees));
    let pids: Vec<_> = got_projects
        .iter()
        .map(|p| (&p.project.id, &p.project.groups))
        .collect();
    assert_eq!(
        pids,
        projects
            .iter()
            .map(|p| (&p.project.id, &p.project.groups))
            .collect::<Vec<_>>()
    );
    assert!(
        got_worktrees.iter().all(|w| w.status.is_none()),
        "no git status from a cache"
    );
    // Selecting it and filtering the panel.
    let mut tree = Tree::default();
    tree.refresh(&got_projects, &got_worktrees);
    assert_eq!(tree.count(), Some(2));
    tree.set_query("login");
    assert!(!tree.rows().is_empty());
    assert!(
        !env_chooser::connects(EnvState::Stopped, false),
        "a stopped distro is never connected"
    );
    assert_eq!(registry.spawns.get(), spawned, "no wsl.exe");
    let reads = lock(&fs.reads).clone();
    assert!(!reads.is_empty());
    for read in &reads {
        let text = read.to_string_lossy();
        assert!(read.starts_with(Path::new(STATE).join("envs")), "{text}");
        assert!(
            !text.starts_with(r"\\wsl$") && !text.starts_with(r"\\wsl.localhost"),
            "{text}"
        );
    }

    // Without a snapshot file the tree is empty, and still nothing is spawned.
    let empty = Mem::default();
    let mut snapshots = Snapshots::default();
    assert!(snapshots.open(&ui(&empty), key, 0).cached.is_none());
    let mut tree = Tree::default();
    tree.refresh(&[], &[]);
    assert_eq!((tree.count(), registry.spawns.get()), (None, spawned));
}

#[test]
fn distro_rename_unregister_reregister() {
    // AC-PROJ-35
    let fs = Mem::default();
    let open_all = |registry: &Registry| {
        let mut snapshots = Snapshots::default();
        let mut cached = BTreeMap::new();
        for key in registry.keys() {
            let id = key.id.clone();
            cached.insert(id, snapshots.open(&ui(&fs), key, 0).cached);
        }
        snapshots.flush(1);
        (snapshots, cached)
    };
    let two = Registry::new(&[(GUID_A, "Ubuntu"), (GUID_B, "Debian")]);
    let (mut snapshots, _) = open_all(&two);
    assert_ne!(file_of(GUID_A), file_of(GUID_B));
    let (ubuntu_projects, ubuntu_worktrees) = ubuntu_lists("wsl:Ubuntu");
    let debian_projects = vec![project("wsl:Debian", "p_0000000d", "pkgs", json!({}))];
    let debian_worktrees = vec![worktree(
        "wsl:Debian",
        "w_000000d1",
        "p_0000000d",
        "/home/u/pkgs",
        true,
        None,
    )];
    snapshots.update("wsl:Ubuntu", &ubuntu_projects, &ubuntu_worktrees, &[], 0);
    snapshots.update("wsl:Debian", &debian_projects, &debian_worktrees, &[], 0);
    snapshots.flush(2);
    let project_ids = |file: &str| -> Vec<String> {
        fs.json(file)["projects"]
            .as_array()
            .expect("projects")
            .iter()
            .filter_map(|p| p["id"].as_str().map(str::to_owned))
            .collect()
    };
    assert_eq!(project_ids(&file_of(GUID_A)), ["p_0000000a", "p_0000000b"]);
    assert_eq!(project_ids(&file_of(GUID_B)), ["p_0000000d"]);

    // Rename A: the same file, its name follows; one environment for A, with A's tree.
    let renamed = Registry::new(&[(GUID_A, "Ubuntu-Work"), (GUID_B, "Debian")]);
    let (_, cached) = open_all(&renamed);
    let a = cached["wsl:Ubuntu-Work"].as_ref().expect("A's tree");
    assert_eq!(a.projects.len(), 2);
    assert_eq!(fs.json(&file_of(GUID_A))["name"].as_str(), Some("Ubuntu-Work"));
    assert_eq!(fs.json(&file_of(GUID_A))["env"].as_str(), Some("wsl:Ubuntu-Work"));
    assert_eq!(renamed.rail(), ["native", "wsl:Ubuntu-Work", "wsl:Debian"]);

    // Unregister B: not listed, nothing for it live, its file untouched.
    let b_bytes = fs.bytes(&file_of(GUID_B));
    let one = Registry::new(&[(GUID_A, "Ubuntu-Work")]);
    let (mut snapshots, cached) = open_all(&one);
    assert!(!cached.contains_key("wsl:Debian"));
    assert_eq!(one.rail(), ["native", "wsl:Ubuntu-Work"]);
    snapshots.update("wsl:Debian", &debian_projects, &[], &[], 5);
    snapshots.flush(3);
    assert_eq!(fs.bytes(&file_of(GUID_B)), b_bytes);

    // Register Debian again (GUID C): its own file, an empty tree, never B's.
    let again = Registry::new(&[(GUID_A, "Ubuntu-Work"), (GUID_C, "Debian")]);
    let (_, cached) = open_all(&again);
    assert_eq!(cached.get("wsl:Debian"), Some(&None));
    assert_eq!(fs.json(&file_of(GUID_C))["projects"], json!([]));
    assert_eq!(fs.json(&file_of(GUID_C))["guid"].as_str(), Some(GUID_C));
    assert_eq!(fs.bytes(&file_of(GUID_B)), b_bytes);
}
