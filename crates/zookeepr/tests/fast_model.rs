//! Workspace model over the real store (M1.D11): `project.add/list/remove/update`, dedupe, user order,
//! persistence in `workspace.json` with `.bak` recovery. Hermetic: every test owns a temp directory.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::Value;
use zookeepr::model::{OpenError, PathStyle, Service, normalize};
use zookeepr::store::{Env, RealFs, Source, SystemClock, bak_path};
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::model::{Creator, EnvId, ProjectEvent, ProjectKind, TermId, TermKind, TermState, TerminalRec};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "zk-model-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        Self(dir)
    }

    fn state(&self) -> PathBuf {
        self.0.join("state").join("workspace.json")
    }

    /// Creates `<tmp>/<rel>` as a directory and returns its path.
    fn dir(&self, rel: &str) -> String {
        let p = rel.split('/').fold(self.0.join("dirs"), |acc, part| acc.join(part));
        fs::create_dir_all(&p).expect("mkdir");
        let style = PathStyle::of(&EnvId::Native, cfg!(windows));
        normalize(style, &p.to_string_lossy()).expect("absolute temp path")
    }

    /// `<dir>/<name>` as a native path string, built with `Path::join`.
    fn child(dir: &str, name: &str) -> String {
        Path::new(dir).join(name).to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn store_env() -> Env {
    Env {
        fs: Arc::new(RealFs),
        clock: Arc::new(SystemClock::default()),
        pid: std::process::id(),
    }
}

fn ids() -> impl FnMut() -> u32 {
    let mut n = 0xa000;
    move || {
        n += 1;
        n
    }
}

fn open(tmp: &TempDir) -> Service<impl FnMut() -> u32> {
    open_with(tmp, EnvId::Native)
}

fn open_with(tmp: &TempDir, env: EnvId) -> Service<impl FnMut() -> u32> {
    let file = tmp.state();
    fs::create_dir_all(file.parent().unwrap()).expect("mkdir state");
    Service::open(store_env(), file, env, cfg!(windows), ids())
        .expect("open")
        .0
}

fn json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).expect("read")).expect("json")
}

fn term(id: u32, root: &str) -> TerminalRec {
    TerminalRec {
        id: TermId::from_u32(id),
        worktree: zookeepr_proto::model::EnvPath(root.to_owned()),
        kind: TermKind::Shell,
        argv: vec!["sh".into()],
        start_cwd: zookeepr_proto::model::EnvPath(root.to_owned()),
        last_cwd: None,
        title_user: None,
        size: (80, 24),
        state: TermState::Running,
        status: Default::default(),
        created_by: Creator::App,
        pid_start: None,
        retry: None,
        session_ambiguous: false,
    }
}

#[test]
fn folder_project_add_and_list() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let notes = tmp.dir("notes");
    let out = svc.add_project(&notes, None, true).expect("add");
    let p = &out.value;
    assert_eq!(p.env, EnvId::Native);
    assert_eq!(p.project.name, "notes");
    assert_eq!(p.project.root.as_str(), notes);
    assert_eq!(p.project.kind, ProjectKind::Folder);
    assert!(p.project.id.as_str().starts_with("p_") && p.project.id.as_str().len() == 10);
    let main = svc.worktrees(Some("notes")).unwrap().remove(0);
    assert_eq!(
        out.events,
        vec![
            ProjectEvent::Upsert {
                project: Box::new(p.clone())
            },
            ProjectEvent::UpsertWorktree {
                worktree: Box::new(main)
            }
        ]
    );
    assert_eq!(svc.list_projects(), vec![p.clone()]);
    let wire = serde_json::to_value(p).unwrap();
    assert!(wire.get("default_branch").is_none());
    assert_eq!(wire["kind"], "folder");
}

/// The `not_in_project` placement rule's question: a folder inside a project's worktree is in one; its parent, a
/// sibling and a relative path are not.
#[test]
fn in_a_worktree_holds_only_inside_a_project() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let notes = tmp.dir("notes");
    let other = tmp.dir("other");
    assert!(!svc.in_a_worktree(&notes), "no project yet");
    svc.add_project(&notes, None, true).expect("add");
    let inner = TempDir::child(&notes, "src");
    let parent = tmp.0.join("dirs").to_string_lossy().into_owned();
    let ws = &svc;
    assert!(ws.in_a_worktree(&notes));
    assert!(ws.in_a_worktree(&inner));
    assert!(!ws.in_a_worktree(&other));
    assert!(!ws.in_a_worktree(&parent));
    assert!(!ws.in_a_worktree("notes"), "a relative path is in no worktree");
}

#[test]
fn add_is_idempotent_and_persists_once() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let notes = tmp.dir("notes");
    let first = svc.add_project(&notes, None, true).unwrap();
    let before = fs::read(tmp.state()).unwrap();
    let again = svc
        .add_project(&format!("{notes}{}", std::path::MAIN_SEPARATOR), Some("x"), true)
        .unwrap();
    assert!(again.events.is_empty());
    assert_eq!(again.value, first.value);
    assert_eq!(fs::read(tmp.state()).unwrap(), before);
    assert_eq!(svc.list_projects().len(), 1);
}

#[test]
fn missing_or_file_path_rejected() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let file = TempDir::child(&tmp.dir("d"), "file.txt");
    fs::write(&file, b"x").unwrap();
    let missing = TempDir::child(&tmp.dir("d"), "does-not-exist");
    let before = fs::read(tmp.state()).unwrap();
    for path in [&missing, &file] {
        for folder in [true, false] {
            let err = svc.add_project(path, None, folder).unwrap_err();
            assert_eq!(err.code, ErrorCode::PathNotFound, "{path} folder={folder}");
        }
    }
    assert!(svc.list_projects().is_empty());
    assert_eq!(fs::read(tmp.state()).unwrap(), before);
}

#[test]
fn a_relative_path_without_a_known_home_is_bad_request() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    for path in ["notes", "~", "~/notes", ""] {
        let err = svc.add_project(path, None, true).unwrap_err();
        assert_eq!(err.code, ErrorCode::BadRequest, "{path:?}");
        assert!(err.message.contains("home folder"), "{path:?}: {}", err.message);
    }
}

#[test]
fn typed_paths_start_at_the_home_folder() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let home = tmp.dir("home");
    let app = tmp.dir("home/work/app");
    svc.set_home(&home);
    let first = svc.add_project("work/app", None, true).expect("relative").value;
    assert_eq!(
        first.project.root.as_str(),
        app,
        "a relative path resolves against home"
    );
    // The same folder spelled with `~` is the project that exists.
    for same in ["~/work/app", "~/work/../work/app/", &app] {
        let again = svc.add_project(same, None, true).expect(same).value;
        assert_eq!(again.project.id, first.project.id, "{same}");
    }
    assert_eq!(svc.list_projects().len(), 1);
    // Home itself, by `~` and by nothing.
    for home_spelling in ["~", ""] {
        let added = svc.add_project(home_spelling, None, true).expect(home_spelling).value;
        assert_eq!(added.project.root.as_str(), home);
    }
}

#[test]
fn a_missing_home_relative_folder_is_not_found_with_the_resolved_path() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let home = tmp.dir("home");
    svc.set_home(&home);
    let missing = TempDir::child(&home, "test");
    for typed in ["test", "~/test"] {
        let err = svc.add_project(typed, None, true).unwrap_err();
        assert_eq!(err.code, ErrorCode::PathNotFound, "{typed}");
        assert_eq!(err.message, format!("{missing} is not an existing directory"));
    }
    assert!(svc.list_projects().is_empty());
}

#[test]
fn without_folder_flag_a_directory_is_not_a_repo_with_hint() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let plain = tmp.dir("plain");
    let before = fs::read(tmp.state()).unwrap();
    let err = svc.add_project(&plain, None, false).unwrap_err();
    assert_eq!(err.code, ErrorCode::NotARepo);
    assert!(err.hint.unwrap().contains("--folder"));
    assert_eq!(fs::read(tmp.state()).unwrap(), before);
}

#[test]
fn state_file_exists_with_version_and_env_after_open() {
    let tmp = TempDir::new();
    let _svc = open_with(&tmp, EnvId::Wsl("Test".into()));
    let doc = json(&tmp.state());
    assert_eq!(doc["version"], 2);
    assert_eq!(doc["env"], "wsl:Test");
    assert_eq!(doc["projects"], Value::Array(vec![]));
}

#[test]
fn projects_survive_reopen_in_user_order() {
    let tmp = TempDir::new();
    let (a, b, c) = (tmp.dir("a"), tmp.dir("b"), tmp.dir("c"));
    {
        let mut svc = open(&tmp);
        for path in [&a, &b, &c] {
            svc.add_project(path, None, true).unwrap();
        }
        svc.update_project_order("c", 0).unwrap();
    }
    let svc = open(&tmp);
    let names: Vec<_> = svc.list_projects().iter().map(|v| v.project.name.clone()).collect();
    assert_eq!(names, ["c", "a", "b"]);
    let doc = json(&tmp.state());
    let orders: Vec<_> = doc["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["order"].as_u64().unwrap())
        .collect();
    assert_eq!(orders, [0, 1, 2]);
}

#[test]
fn remove_forgets_projects_and_terminals_but_touches_no_directory() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let (a, b) = (tmp.dir("a"), tmp.dir("b"));
    fs::write(TempDir::child(&a, "keep.txt"), b"keep").unwrap();
    svc.add_project(&a, None, true).unwrap();
    svc.add_project(&b, None, true).unwrap();
    for n in 1..=3 {
        svc.add_terminal(term(n, &a)).unwrap();
    }
    svc.add_terminal(term(9, &b)).unwrap();
    let out = svc.remove_project("a").unwrap();
    assert_eq!(out.value, [1, 2, 3].map(TermId::from_u32));
    assert!(matches!(
        out.events[..2],
        [ProjectEvent::RemoveWorktree { .. }, ProjectEvent::Remove { .. }]
    ));
    assert_eq!(fs::read(TempDir::child(&a, "keep.txt")).unwrap(), b"keep");
    let doc = json(&tmp.state());
    assert_eq!(doc["projects"].as_array().unwrap().len(), 1);
    assert_eq!(doc["terminals"].as_array().unwrap().len(), 1);
    assert_eq!(doc["terminals"][0]["id"], "t_00000009");
    assert_eq!(svc.remove_project("a").unwrap_err().code, ErrorCode::ProjectNotFound);
}

#[test]
fn failed_write_leaves_state_and_file_unchanged() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let a = tmp.dir("a");
    svc.add_project(&a, None, true).unwrap();
    // Make the next publication fail: the state directory can no longer hold a temp file.
    let state_dir = tmp.state().parent().unwrap().to_owned();
    fs::remove_dir_all(&state_dir).unwrap();
    fs::write(&state_dir, b"not a dir").unwrap();
    let err = svc.add_project(&tmp.dir("b"), None, true).unwrap_err();
    assert_eq!(err.code, ErrorCode::Internal);
    assert_eq!(svc.list_projects().len(), 1);
    fs::remove_file(&state_dir).unwrap();
}

#[test]
fn terminal_update_is_durable_and_unknown_ids_are_refused() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let a = tmp.dir("a");
    svc.add_project(&a, None, true).unwrap();
    svc.add_terminal(term(1, &a)).unwrap();
    let retry = zookeepr_proto::model::Retry {
        failures: 2,
        next_at_ms: 9,
        eligible: true,
    };
    svc.update_terminal(&TermId::from_u32(1), |rec| {
        rec.state = TermState::Backoff;
        rec.retry = Some(retry.clone());
    })
    .unwrap();
    // Durable without a flush.
    let doc = json(&tmp.state());
    assert_eq!(doc["terminals"][0]["state"]["type"], "backoff");
    assert_eq!(doc["terminals"][0]["retry"]["failures"], 2);
    assert_eq!(svc.workspace().terminals[0].retry, Some(retry));
    let err = svc.update_terminal(&TermId::from_u32(9), |_| {}).unwrap_err();
    assert_eq!(err.code, ErrorCode::TerminalNotFound);
}

#[test]
fn terminal_records_are_durable_and_tab_move_is_debounced() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let a = tmp.dir("a");
    svc.add_project(&a, None, true).unwrap();
    for n in 1..=3 {
        svc.add_terminal(term(n, &a)).unwrap();
    }
    let order = |doc: &Value| -> Vec<String> {
        doc["projects"][0]["worktrees"][0]["tab_order"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(order(&json(&tmp.state())), ["t_00000001", "t_00000002", "t_00000003"]);
    svc.move_tab(&TermId::from_u32(3), 0).unwrap();
    // Cosmetic: not on disk yet, but flushed on clean exit.
    assert_eq!(order(&json(&tmp.state())), ["t_00000001", "t_00000002", "t_00000003"]);
    svc.writer().flush().unwrap();
    assert_eq!(order(&json(&tmp.state())), ["t_00000003", "t_00000001", "t_00000002"]);
    svc.remove_terminal(&TermId::from_u32(1)).unwrap();
    let doc = json(&tmp.state());
    assert_eq!(order(&doc), ["t_00000003", "t_00000002"]);
    assert_eq!(doc["terminals"].as_array().unwrap().len(), 2);
    drop(svc);
    let svc = open(&tmp);
    let tabs: Vec<_> = svc
        .workspace()
        .tabs("a")
        .unwrap()
        .iter()
        .map(|t| t.id.clone())
        .collect();
    assert_eq!(tabs, [TermId::from_u32(3), TermId::from_u32(2)]);
}

#[test]
fn deleted_workspace_recovered_from_bak() {
    let tmp = TempDir::new();
    let a = tmp.dir("a");
    {
        let mut svc = open(&tmp);
        svc.add_project(&a, None, true).unwrap();
        svc.add_project(&tmp.dir("b"), None, true).unwrap();
    }
    fs::remove_file(tmp.state()).unwrap();
    assert!(bak_path(&tmp.state()).exists());
    let (mut svc, report) =
        Service::open(store_env(), tmp.state(), EnvId::Native, cfg!(windows), ids()).expect("open from bak");
    assert_eq!(report.source, Source::Backup);
    // `.bak` holds the version before the last write.
    assert_eq!(svc.list_projects().len(), 1);
    assert!(!tmp.state().exists(), "recovery alone writes nothing");
    svc.add_project(&tmp.dir("c"), None, true).unwrap();
    assert!(tmp.state().exists(), "the next write republishes the primary");
}

#[test]
fn both_files_bad_starts_empty_and_publishes_a_fresh_file() {
    let tmp = TempDir::new();
    let file = tmp.state();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"{ not json").unwrap();
    fs::write(bak_path(&file), b"also bad").unwrap();
    let (svc, report) = Service::open(store_env(), file.clone(), EnvId::Native, cfg!(windows), ids()).unwrap();
    assert_eq!(report.source, Source::Empty);
    assert!(!report.problems.is_empty());
    assert!(svc.list_projects().is_empty());
    assert_eq!(json(&file)["version"], 2);
    let quarantined = fs::read_dir(file.parent().unwrap())
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains(".corrupt-"))
        .count();
    assert_eq!(quarantined, 2);
}

#[test]
fn newer_version_refuses_to_open() {
    let tmp = TempDir::new();
    let file = tmp.state();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, br#"{"version": 99, "env": "native", "projects": []}"#).unwrap();
    let err = Service::open(store_env(), file.clone(), EnvId::Native, cfg!(windows), ids())
        .err()
        .expect("error");
    assert!(matches!(err, OpenError::Load(_)));
    assert!(err.to_string().contains("99"));
    assert_eq!(
        fs::read(&file).unwrap(),
        br#"{"version": 99, "env": "native", "projects": []}"#
    );
}

// WSL daemons run on Linux, so the Linux temp paths only exist on Unix hosts.
#[cfg(unix)]
#[test]
fn workspace_json_linux_paths_only() {
    let tmp = TempDir::new();
    let mut svc = open_with(&tmp, EnvId::Wsl("Test".into()));
    let app = tmp.dir("app");
    svc.add_project(&app, None, true).unwrap();
    svc.add_terminal(term(1, &app)).unwrap();
    for bad in ["C:\\app", "\\\\wsl$\\Test\\home\\app", "\\\\wsl.localhost\\Test\\home"] {
        assert_eq!(
            svc.add_project(bad, None, true).unwrap_err().code,
            ErrorCode::BadRequest
        );
    }
    let text = fs::read_to_string(tmp.state()).unwrap();
    let doc: Value = serde_json::from_str(&text).unwrap();
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.push(s.clone()),
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            Value::Object(o) => o.values().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut strings = Vec::new();
    walk(&doc, &mut strings);
    for s in &strings {
        assert!(!s.starts_with("\\\\"), "{s}");
        let b = s.as_bytes();
        assert!(
            !(b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'),
            "{s}"
        );
    }
    assert_eq!(doc["env"], "wsl:Test");
    assert_eq!(doc["projects"][0]["root"], app.as_str());
    assert_eq!(doc["terminals"][0]["start_cwd"], app.as_str());
}

#[test]
fn project_references_resolve_by_name_and_id() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let a = svc.add_project(&tmp.dir("a"), None, true).unwrap().value;
    svc.add_project(&tmp.dir("b"), None, true).unwrap();
    let wts = svc.worktrees(Some(a.project.id.as_str())).unwrap();
    assert_eq!(wts.len(), 1);
    assert!(wts[0].main);
    assert_eq!(wts[0].path, a.project.root);
    let out = svc.update_project_order("b", 0).unwrap();
    assert_eq!(out.events.len(), 2);
    assert!(svc.update_project_order("b", 0).unwrap().events.is_empty());
    assert_eq!(
        svc.update_project_order("zz", 0).unwrap_err().code,
        ErrorCode::ProjectNotFound
    );
}

fn ids_on_disk(doc: &Value) -> Vec<String> {
    doc["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_owned())
        .collect()
}

fn tab_order(doc: &Value, project: usize) -> Vec<String> {
    doc["projects"][project]["worktrees"][0]["tab_order"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect()
}

/// M1.D7: `terminal.new` records belong to the deepest project worktree at or above their cwd; elsewhere their cwd
/// stands for the worktree. Either way the record is on disk when the call returns.
#[test]
fn recorded_terminals_join_the_worktree_they_started_in() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let (a, ab, loose) = (tmp.dir("a"), tmp.dir("ab"), tmp.dir("loose"));
    svc.add_project(&a, None, true).unwrap();
    svc.add_project(&ab, None, true).unwrap();
    let inner = TempDir::child(&a, "src");
    let mut rec = term(1, &inner);
    rec.worktree = zookeepr_proto::model::EnvPath("ignored".into());
    let added = svc.record_terminal(rec).unwrap();
    assert!(matches!(&added.events[..], [ProjectEvent::Upsert { project }] if project.project.root.as_str() == a));
    assert!(svc.record_terminal(term(2, &ab)).unwrap().events.len() == 1);
    let unowned = svc.record_terminal(term(3, &loose)).unwrap();
    assert!(unowned.events.is_empty());
    let doc = json(&tmp.state());
    assert_eq!(ids_on_disk(&doc), ["t_00000001", "t_00000002", "t_00000003"]);
    let worktrees: Vec<&str> = doc["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["worktree"].as_str().unwrap())
        .collect();
    assert_eq!(worktrees, [a.as_str(), ab.as_str(), loose.as_str()]);
    assert_eq!(tab_order(&doc, 0), ["t_00000001"]);
    assert_eq!(tab_order(&doc, 1), ["t_00000002"]);
    assert_eq!(
        svc.record_terminal(term(3, &loose)).unwrap_err().code,
        ErrorCode::Conflict
    );
    assert_eq!(svc.record_terminal(term(1, &a)).unwrap_err().code, ErrorCode::Conflict);

    // Closing forgets the record durably, inside a project or not.
    assert!(svc.forget_terminal(&TermId::from_u32(3)).unwrap().events.is_empty());
    assert_eq!(svc.forget_terminal(&TermId::from_u32(1)).unwrap().events.len(), 1);
    let doc = json(&tmp.state());
    assert_eq!(ids_on_disk(&doc), ["t_00000002"]);
    assert!(tab_order(&doc, 0).is_empty());
    assert_eq!(
        svc.forget_terminal(&TermId::from_u32(3)).unwrap_err().code,
        ErrorCode::TerminalNotFound
    );
}

/// M1.D7: the last cwd and the user's title are cosmetic: debounced, written only when they change.
#[test]
fn terminal_cwd_and_title_are_debounced() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let loose = tmp.dir("loose");
    svc.record_terminal(term(1, &loose)).unwrap();
    let id = TermId::from_u32(1);
    assert!(svc.set_terminal_cwd(&id, "/srv").unwrap());
    assert!(svc.rename_terminal(&id, Some("logs")).unwrap());
    let doc = json(&tmp.state());
    assert_eq!(doc["terminals"][0]["last_cwd"], Value::Null, "not published yet");
    assert_eq!(doc["terminals"][0]["title_user"], Value::Null, "not published yet");
    assert!(svc.writer().wait_ms().is_some());
    svc.writer().flush().unwrap();
    let doc = json(&tmp.state());
    assert_eq!(doc["terminals"][0]["last_cwd"], "/srv");
    assert_eq!(doc["terminals"][0]["title_user"], "logs");
    assert!(!svc.set_terminal_cwd(&id, "/srv").unwrap());
    assert!(!svc.rename_terminal(&id, Some("logs")).unwrap());
    assert_eq!(svc.writer().wait_ms(), None, "nothing changed, nothing pending");
    assert!(svc.rename_terminal(&id, None).unwrap());
    svc.writer().flush().unwrap();
    assert_eq!(json(&tmp.state())["terminals"][0]["title_user"], Value::Null);
    let gone = TermId::from_u32(9);
    assert_eq!(
        svc.set_terminal_cwd(&gone, "/").unwrap_err().code,
        ErrorCode::TerminalNotFound
    );
    assert_eq!(
        svc.rename_terminal(&gone, None).unwrap_err().code,
        ErrorCode::TerminalNotFound
    );
}

/// AC-PERSIST-28 (model part): `terminal.update {order}` moves a tab among its worktree's tabs only, clamped; a
/// project worktree's `tab_order` follows; the move is debounced.
#[test]
fn terminal_moves_stay_inside_their_worktree() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let (a, loose) = (tmp.dir("a"), tmp.dir("loose"));
    svc.add_project(&a, None, true).unwrap();
    svc.record_terminal(term(1, &a)).unwrap();
    svc.record_terminal(term(3, &loose)).unwrap();
    svc.record_terminal(term(2, &a)).unwrap();
    svc.record_terminal(term(4, &loose)).unwrap();
    let ids = |svc: &Service<_>| -> Vec<u32> {
        let doc = serde_json::to_value(svc.workspace()).unwrap();
        ids_on_disk(&doc)
            .iter()
            .map(|id| u32::from_str_radix(&id[2..], 16).unwrap())
            .collect()
    };

    let moved = svc.move_terminal(&TermId::from_u32(2), 0).unwrap();
    assert!(moved.value);
    assert!(matches!(&moved.events[..], [ProjectEvent::Upsert { project }] if project.project.root.as_str() == a));
    assert_eq!(ids(&svc), [2, 3, 1, 4], "the worktree's slots are kept");
    assert_eq!(
        tab_order(&json(&tmp.state()), 0),
        ["t_00000001", "t_00000002"],
        "debounced"
    );
    svc.writer().flush().unwrap();
    assert_eq!(tab_order(&json(&tmp.state()), 0), ["t_00000002", "t_00000001"]);

    let still = svc.move_terminal(&TermId::from_u32(2), 0).unwrap();
    assert!(!still.value && still.events.is_empty());
    assert_eq!(svc.writer().wait_ms(), None);
    assert!(svc.move_terminal(&TermId::from_u32(2), 99).unwrap().value);
    assert_eq!(ids(&svc), [1, 3, 2, 4], "clamped to the last slot");

    let unowned = svc.move_terminal(&TermId::from_u32(4), 0).unwrap();
    assert!(unowned.value && unowned.events.is_empty());
    assert_eq!(ids(&svc), [1, 4, 2, 3]);
    svc.writer().flush().unwrap();
    assert_eq!(
        ids_on_disk(&json(&tmp.state())),
        ["t_00000001", "t_00000004", "t_00000002", "t_00000003"]
    );
    assert_eq!(
        svc.move_terminal(&TermId::from_u32(9), 0).unwrap_err().code,
        ErrorCode::TerminalNotFound
    );
}

/// The `workspace.json` an M1 daemon wrote: version 1, plain-folder projects only.
fn m1_document(root: &str) -> Value {
    serde_json::json!({
        "version": 1, "env": "native",
        "projects": [{ "id": "p_0000000a", "name": "notes", "alias": "My notes", "root": root, "kind": "folder",
                       "order": 0, "worktrees": [{ "path": root, "tab_order": ["t_00000001"] }] }],
        "terminals": [{ "id": "t_00000001", "worktree": root, "kind": { "type": "shell" }, "argv": ["sh"],
                        "start_cwd": root, "last_cwd": null, "title_user": null, "size": [80, 24],
                        "state": { "type": "lost" }, "created_by": { "type": "app" } }]
    })
}

#[test]
fn m1_workspace_json_migrates_forward() {
    let tmp = TempDir::new();
    let notes = tmp.dir("notes");
    let file = tmp.state();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, serde_json::to_vec(&m1_document(&notes)).unwrap()).unwrap();
    let (mut svc, report) = Service::open(store_env(), file.clone(), EnvId::Native, cfg!(windows), ids()).unwrap();
    assert_eq!(report.migrated_from, Some(1));
    let doc = json(&file);
    assert_eq!(doc["version"], 2);
    let mut expected = m1_document(&notes);
    expected["version"] = 2.into();
    let reloaded: zookeepr::model::Workspace = serde_json::from_value(expected).unwrap();
    assert_eq!(svc.workspace().projects, reloaded.projects);
    assert_eq!(svc.workspace().terminals, reloaded.terminals);
    let p = &svc.list_projects()[0].project;
    assert_eq!((p.name.as_str(), p.alias.as_deref()), ("notes", Some("My notes")));
    let wts = svc.worktrees(Some("notes")).unwrap();
    assert!(wts.len() == 1 && wts[0].main && wts[0].path.as_str() == notes);
    // The migrated model takes new work and stays at version 2.
    svc.add_project(&tmp.dir("b"), None, true).unwrap();
    assert_eq!(json(&file)["version"], 2);
    assert_eq!(svc.list_projects().len(), 2);
}

#[cfg(unix)]
#[test]
fn a_symlinked_folder_is_the_same_project() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let app = tmp.dir("src/app");
    let link = TempDir::child(&tmp.dir("links"), "app");
    std::os::unix::fs::symlink(&app, &link).unwrap();
    let first = svc.add_project(&app, None, true).unwrap().value;
    let before = fs::read(tmp.state()).unwrap();
    let again = svc.add_project(&link, Some("other"), true).unwrap();
    assert!(again.events.is_empty());
    assert_eq!(again.value, first);
    assert_eq!(fs::read(tmp.state()).unwrap(), before);
    assert_eq!(svc.list_projects().len(), 1);
}

fn listed(path: &str, branch: &str) -> zookeepr::model::Listed {
    zookeepr::model::Listed {
        path: path.to_owned(),
        head: zookeepr::model::Head::Branch(branch.to_owned()),
        locked: None,
        prunable: None,
    }
}

#[test]
fn git_worktree_order_persists_and_git_facts_are_never_written() {
    let tmp = TempDir::new();
    let app = tmp.dir("src/app");
    let (a, b) = (tmp.dir("wt/a"), tmp.dir("wt/b"));
    let repo = zookeepr::model::GitRoot {
        root: app.clone(),
        default_branch: Some("main".to_owned()),
    };
    let b_id = {
        let mut svc = open(&tmp);
        let p = svc.add_git_project(&repo, None).unwrap().value;
        assert_eq!(p.project.kind, ProjectKind::Git);
        assert_eq!(p.project.default_branch.as_deref(), Some("main"));
        svc.sync_worktrees("app", &[listed(&app, "main"), listed(&a, "a"), listed(&b, "b")])
            .unwrap();
        let b_id = svc.worktrees(Some("app")).unwrap()[2].id.clone();
        svc.update_worktree_order(b_id.as_str(), 1).unwrap();
        // Facts and status alone write nothing.
        let before = fs::read(tmp.state()).unwrap();
        svc.sync_worktrees("app", &[listed(&app, "main"), listed(&a, "x"), listed(&b, "b")])
            .unwrap();
        let status = Some(zookeepr_proto::model::GitStatus::default());
        assert_eq!(svc.set_worktree_status(b_id.as_str(), status).unwrap().events.len(), 1);
        assert_eq!(fs::read(tmp.state()).unwrap(), before);
        svc.add_terminal(term(1, &a)).unwrap();
        b_id
    };
    let mut svc = open(&tmp);
    let wts = svc.worktrees(Some("app")).unwrap();
    let paths: Vec<&str> = wts.iter().map(|w| w.path.as_str()).collect();
    assert_eq!(paths, [app.as_str(), b.as_str(), a.as_str()]);
    assert_eq!(wts[1].id, b_id);
    assert!(wts.iter().all(|w| w.branch.is_none() && w.status.is_none()));
    assert_eq!(svc.list_projects()[0].project.default_branch.as_deref(), Some("main"));
    // `a` vanished: its terminal record is gone from disk when the call returns.
    let out = svc
        .sync_worktrees("app", &[listed(&app, "main"), listed(&b, "b")])
        .unwrap();
    assert_eq!(out.value, [TermId::from_u32(1)]);
    let doc = json(&tmp.state());
    assert_eq!(doc["terminals"], Value::Array(vec![]));
    assert_eq!(doc["projects"][0]["worktrees"].as_array().unwrap().len(), 2);
    assert_eq!(
        svc.update_worktree_order("w_00000000", 0).unwrap_err().code,
        ErrorCode::WorktreeNotFound
    );
}

#[test]
fn metadata_is_debounced_image_icons_must_exist_and_everything_survives_reopen() {
    use zookeepr::model::Choices;
    let tmp = TempDir::new();
    let notes = tmp.dir("notes");
    let img = tmp.dir("img");
    let zebra = TempDir::child(&img, "zebra.svg");
    fs::write(&zebra, "<svg/>").unwrap();
    fn icon(icon: &str) -> Choices<'_> {
        Choices {
            icon: Some(icon),
            color: None,
        }
    }
    {
        let mut svc = open(&tmp);
        svc.add_project(&notes, None, true).unwrap();
        let on_disk = fs::read(tmp.state()).unwrap();
        let view = svc.rename_project("notes", Some("Notes"), icon(&zebra)).unwrap().value;
        let image = zookeepr_proto::model::Icon::Image(zookeepr_proto::model::EnvPath(zebra.clone()));
        assert_eq!(view.project.icon, Some(image));
        fs::create_dir_all(TempDir::child(&img, "dir.svg")).unwrap();
        for bad in [TempDir::child(&img, "missing.png"), TempDir::child(&img, "dir.svg")] {
            let err = svc.rename_project("notes", None, icon(&bad)).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidName, "{bad}");
        }
        let group = Choices {
            icon: Some("md-owl"),
            color: Some("#A1B2C3"),
        };
        svc.create_group("notes", "Pets", group).unwrap();
        let main = svc.worktrees(Some("notes")).unwrap()[0].id.clone();
        assert_eq!(
            svc.move_worktree(main.as_str(), "Pets").unwrap().value.group.as_deref(),
            Some("Pets")
        );
        svc.rename_worktree(main.as_str(), "Main").unwrap();
        svc.rename_group("notes", "Pets", Some("Zoo"), Choices::default())
            .unwrap();
        svc.create_group("notes", "Gone", Choices::default()).unwrap();
        svc.remove_group("notes", "Gone").unwrap();
        // Cosmetic: nothing is on disk before the debounced write.
        assert_eq!(fs::read(tmp.state()).unwrap(), on_disk);
        svc.writer().flush().unwrap();
        let doc = json(&tmp.state());
        let p = &doc["projects"][0];
        assert_eq!(
            (p["name"].as_str(), p["alias"].as_str()),
            (Some("notes"), Some("Notes"))
        );
        assert_eq!(
            p["groups"],
            serde_json::json!([{"name": "Zoo", "icon": {"nf": "md-owl"}, "color": "#a1b2c3"}])
        );
        assert_eq!(p["worktrees"][0]["group"], "Zoo");
        assert_eq!(p["worktrees"][0]["alias"], "Main");
    }
    fs::remove_file(&zebra).unwrap();
    let mut svc = open(&tmp);
    let p = svc.list_projects().remove(0).project;
    assert_eq!(p.alias.as_deref(), Some("Notes"));
    assert!(
        matches!(p.icon, Some(zookeepr_proto::model::Icon::Image(_))),
        "a deleted image still loads"
    );
    let wt = svc.worktrees(Some("notes")).unwrap().remove(0);
    assert_eq!((wt.name.as_str(), wt.group.as_deref()), ("Main", Some("Zoo")));
    let clear = Choices {
        icon: Some("none"),
        color: Some("none"),
    };
    svc.rename_project("notes", None, clear).unwrap();
    svc.writer().flush().unwrap();
    let doc = json(&tmp.state());
    assert!(doc["projects"][0].get("icon").is_none() && doc["projects"][0].get("color").is_none());
    assert_eq!(doc["projects"][0]["alias"], "Notes");
}

/// A symlink out of a project is outside it, and `link/..` is the parent of the link's target, as completion lists.
#[cfg(unix)]
#[test]
fn symlinks_are_judged_by_their_target() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let proj = tmp.dir("proj");
    let outside = tmp.dir("far/outside");
    let link = format!("{proj}/out");
    std::os::unix::fs::symlink(&outside, &link).expect("symlink");
    svc.add_project(&proj, None, true).expect("add");
    assert!(!svc.in_a_worktree(&link), "a link to outside the project");
    assert!(!svc.in_a_worktree(&format!("{link}/")), "its contents too");
    let parent = svc.resolve_path(&format!("{link}/..")).expect("resolve");
    assert_eq!(
        parent.as_str(),
        tmp.dir("far"),
        "the parent of the target, not of the link"
    );
}
