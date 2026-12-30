//! `ui.json` store and decisions over an in-memory, fault-injecting filesystem (AC-PERSIST-20; the AC-PERSIST-02
//! to 08 procedure for the app store), plus window placement and the panel column.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard};

use super::*;
use crate::vm::files::state::{Side, shown};

pub(crate) const PID: u32 = 4242;
pub(crate) const NOW: u64 = 1_765_612_345;

/// What a test sets and reads in a filesystem that any thread may use.
#[derive(Default)]
pub(crate) struct Slot<T>(Mutex<T>);

impl<T> Slot<T> {
    pub(crate) fn lock(&self) -> MutexGuard<'_, T> {
        self.0.lock().expect("a slot is held for one step")
    }

    pub(crate) fn set(&self, value: T) {
        *self.lock() = value;
    }
}

impl<T: Copy> Slot<T> {
    fn get(&self) -> T {
        *self.lock()
    }
}

#[derive(Default)]
pub(crate) struct Mem {
    files: Slot<BTreeMap<PathBuf, Vec<u8>>>,
    dirs: Slot<BTreeSet<PathBuf>>,
    ops: Slot<Vec<String>>,
    /// A fault at this point is a crash: it and every later operation fail, so no cleanup happens.
    pub(crate) crash_at: Slot<Option<FaultPoint>>,
    /// A fault at this point fails only that step; the store's cleanup still runs.
    pub(crate) fail_at: Slot<Option<FaultPoint>>,
    dead: Slot<bool>,
    pub(crate) unreadable: Slot<Option<PathBuf>>,
    /// The next `create_new_synced` of this path fails with this kind (once).
    create_fails: Slot<Option<(PathBuf, io::ErrorKind)>>,
}

#[derive(Clone, Default)]
pub(crate) struct Fs(pub(crate) Arc<Mem>);

fn name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl Fs {
    fn op(&self, text: String) -> io::Result<()> {
        if self.0.dead.get() {
            return Err(io::Error::other("crashed"));
        }
        self.0.ops.lock().push(text);
        Ok(())
    }

    fn has_dir(&self, path: &Path) -> bool {
        path.parent().is_some_and(|dir| self.0.dirs.lock().contains(dir))
    }

    pub(crate) fn get(&self, file: &str) -> Option<Vec<u8>> {
        self.0.files.lock().get(&dir().join(file)).cloned()
    }

    pub(crate) fn put(&self, file: &str, bytes: &[u8]) {
        self.0.dirs.lock().insert(dir());
        self.0.files.lock().insert(dir().join(file), bytes.to_vec());
    }

    pub(crate) fn names(&self) -> Vec<String> {
        self.0.files.lock().keys().map(|p| name(p)).collect()
    }

    pub(crate) fn take_ops(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.ops.lock())
    }

    pub(crate) fn revive(&self) {
        self.0.dead.set(false);
        self.0.crash_at.set(None);
        self.0.fail_at.set(None);
    }
}

impl UiFs for Fs {
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        self.op(format!("read {}", name(path)))?;
        if self.0.unreadable.lock().as_deref() == Some(path) {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        Ok(self.0.files.lock().get(path).cloned())
    }

    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        self.op(format!("mkdir {}", name(dir)))?;
        self.0.dirs.lock().insert(dir.to_path_buf());
        Ok(())
    }

    fn create_new_synced(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.op(format!("create {}", name(path)))?;
        if let Some((_, kind)) = self.0.create_fails.lock().take_if(|(p, _)| p == path) {
            return Err(io::Error::from(kind));
        }
        if !self.has_dir(path) {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        let mut files = self.0.files.lock();
        if files.contains_key(path) {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        files.insert(path.to_path_buf(), bytes.to_vec());
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.op(format!("rename {} {}", name(from), name(to)))?;
        let mut files = self.0.files.lock();
        let bytes = files.remove(from).ok_or(io::ErrorKind::NotFound)?;
        files.insert(to.to_path_buf(), bytes);
        Ok(())
    }

    fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.op(format!("rename_noreplace {} {}", name(from), name(to)))?;
        let mut files = self.0.files.lock();
        if files.contains_key(to) {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        let bytes = files.remove(from).ok_or(io::ErrorKind::NotFound)?;
        files.insert(to.to_path_buf(), bytes);
        Ok(())
    }

    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        self.op(format!("sync_dir {}", name(dir)))
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        self.op(format!("remove {}", name(path)))?;
        self.0
            .files
            .lock()
            .remove(path)
            .map(drop)
            .ok_or(io::ErrorKind::NotFound.into())
    }

    fn checkpoint(&self, point: FaultPoint) -> io::Result<()> {
        self.op(format!("checkpoint {point:?}"))?;
        if self.0.crash_at.get() == Some(point) {
            self.0.dead.set(true);
            return Err(io::Error::other("crash"));
        }
        if self.0.fail_at.get() == Some(point) {
            return Err(io::Error::other("fault"));
        }
        Ok(())
    }
}

pub(crate) fn dir() -> PathBuf {
    PathBuf::from("/h/state")
}

fn store(fs: &Fs) -> UiStore {
    UiStore::new(Box::new(fs.clone()), &dir(), PID)
}

fn loaded(fs: &Fs) -> Loaded {
    store(fs).load(NOW)
}

fn old_state() -> UiState {
    UiState {
        window: Some(WindowGeometry {
            x: 120,
            y: 80,
            w: 1280,
            h: 800,
            maximized: false,
        }),
        ..UiState::default()
    }
}

fn new_state() -> UiState {
    UiState {
        version: VERSION,
        window: Some(WindowGeometry {
            x: -1900,
            y: 12,
            w: 1500,
            h: 900,
            maximized: true,
        }),
        panel: PanelState {
            width: 220,
            visible: false,
            agents_collapsed: true,
            attention_height: Some(180),
            agents_height: None,
        },
        files: FilesState {
            width: 400,
            visible: true,
            side: Side::Changes,
            split: true,
            code: vec![shown::Kind::Markdown],
            open: BTreeMap::from([("native".into(), BTreeMap::from([("w_1".into(), vec!["src".into()])]))]),
            ..FilesState::default()
        },
        collapsed_projects: vec!["p_1c2d3e4f".into()],
        zoom: -2,
        terminal_zoom: 3,
        env_order: vec!["wsl:Ubuntu".into(), "native".into()],
        selected_env: Some("wsl:Ubuntu".into()),
        selection: BTreeMap::from([(
            "wsl:Ubuntu".into(),
            EnvSelection {
                project: Some("p_9f0c11aa".into()),
                worktree: Some("w_5d1c9a07".into()),
                tab_per_worktree: BTreeMap::from([("w_5d1c9a07".into(), "t_7a01c3e2".into())]),
            },
        )]),
        last_new_tab_kind: Some("codex".into()),
        last_used: vec!["tab.rename".into()],
        pinned_order: vec!["native/t_7a01c3e2".into()],
        command_told: vec!["wsl:Ubuntu".into()],
        distros: Some(vec![Added {
            name: "Ubuntu".into(),
            guid: Some("{a}".into()),
        }]),
        updates: serde_json::from_value(serde_json::json!({
            "offer": {"version": "0.1.0-alpha.4", "in_short": ["Tabs."]},
            "seen": "0.1.0-alpha.3",
        }))
        .expect("updates"),
    }
}

/// A store whose `ui.json` holds `old_state()` and whose `.bak` holds the defaults.
fn published_old() -> Fs {
    let fs = Fs::default();
    let s = store(&fs);
    s.save(&UiState::default(), NOW).expect("first save");
    s.save(&old_state(), NOW).expect("second save");
    fs.take_ops();
    fs
}

fn tmp_files(fs: &Fs) -> Vec<String> {
    fs.names().into_iter().filter(|n| n.contains(".tmp.")).collect()
}

#[test]
fn ui_json_round_trip_and_faults() {
    // AC-PERSIST-20: geometry, maximized, panel visibility, collapsed projects and zoom survive save and load.
    let fs = Fs::default();
    store(&fs).save(&new_state(), NOW).expect("save");
    let back = loaded(&fs);
    assert_eq!((back.state, back.source), (new_state(), Source::Primary));
    assert!(back.problems.is_empty() && back.quarantined.is_empty());

    // A crash at every step, then a load: exactly the old or exactly the new state, never the defaults.
    for point in FaultPoint::ALL {
        let fs = published_old();
        let before = fs.get(FILE_NAME);
        fs.0.crash_at.set(Some(point));
        let err = store(&fs).save(&new_state(), NOW).expect_err("crash");
        fs.revive();
        let want = if point == FaultPoint::BeforeDirSync {
            new_state()
        } else {
            old_state()
        };
        assert_eq!(loaded(&fs).state, want, "crash at {point:?}");
        let committed = point == FaultPoint::BeforeDirSync;
        assert_eq!(err.stage == Stage::DirSync, committed, "{point:?}: {err}");
        if !committed {
            assert_eq!(
                fs.get(FILE_NAME),
                before,
                "{point:?}: ui.json changed before the commit"
            );
        }
    }

    // AC-PERSIST-04: a failure before the commit returns the stage, leaves ui.json byte-identical, no temp files.
    for (point, stage) in [
        (FaultPoint::AfterTmp, Stage::Temp),
        (FaultPoint::AfterBak, Stage::Backup),
        (FaultPoint::MidReplace, Stage::Replace),
        (FaultPoint::BeforeDirSync, Stage::DirSync),
    ] {
        let fs = published_old();
        let before = fs.get(FILE_NAME);
        fs.0.fail_at.set(Some(point));
        let err = store(&fs).save(&new_state(), NOW).expect_err("fault");
        assert_eq!(err.stage, stage);
        assert!(err.to_string().contains(&format!("{stage:?}")), "{err}");
        assert!(tmp_files(&fs).is_empty(), "{point:?}: {:?}", fs.names());
        if point != FaultPoint::BeforeDirSync {
            assert_eq!(fs.get(FILE_NAME), before);
        }
    }
}

#[test]
fn only_an_existing_temp_is_removed_and_retried() {
    // A create that fails for another reason is the save's error as is: no remove, no second attempt.
    let fs = published_old();
    let before = fs.get(FILE_NAME);
    let tmp = dir().join("ui.json.tmp.4242");
    *fs.0.create_fails.lock() = Some((tmp, io::ErrorKind::PermissionDenied));
    let err = store(&fs).save(&new_state(), NOW).expect_err("create fails");
    assert_eq!(
        (err.stage, err.source.kind()),
        (Stage::Temp, io::ErrorKind::PermissionDenied)
    );
    let creates = fs
        .take_ops()
        .into_iter()
        .filter(|op| op == "create ui.json.tmp.4242")
        .count();
    assert_eq!(creates, 1);
    assert_eq!(fs.get(FILE_NAME), before);
}

#[test]
fn publication_order() {
    // AC-PERSIST-02 for the app store: tmp, fsync'd create, backup through its own temp, rename, dir fsync.
    let fs = published_old();
    store(&fs).save(&new_state(), NOW).expect("save");
    assert_eq!(
        fs.take_ops(),
        [
            "mkdir state",
            "create ui.json.tmp.4242",
            "checkpoint AfterTmp",
            "read ui.json",
            "create ui.json.bak.tmp.4242",
            "rename ui.json.bak.tmp.4242 ui.json.bak",
            "checkpoint AfterBak",
            "checkpoint MidReplace",
            "rename ui.json.tmp.4242 ui.json",
            "checkpoint BeforeDirSync",
            "sync_dir state",
        ]
    );
    assert_eq!(fs.get("ui.json.bak"), Some(to_bytes(&old_state())));
    assert_eq!(fs.get(FILE_NAME), Some(to_bytes(&new_state())));
    assert_eq!(store(&fs).file(), dir().join("ui.json"));

    // First run: nothing to back up, and the state dir is created.
    let fs = Fs::default();
    store(&fs).save(&old_state(), NOW).expect("first save");
    assert_eq!(fs.names(), ["ui.json"]);
    // A stale temp of a crashed run with the same pid is replaced.
    fs.put("ui.json.tmp.4242", b"stale");
    fs.put("ui.json.bak.tmp.4242", b"stale");
    store(&fs).save(&new_state(), NOW).expect("save over stale temps");
    assert_eq!(loaded(&fs).state, new_state());
    assert!(tmp_files(&fs).is_empty(), "{:?}", fs.names());
}

#[test]
fn garbage_current_file_is_quarantined_not_backed_up() {
    let fs = published_old();
    let bak = fs.get("ui.json.bak");
    fs.put(FILE_NAME, b"garbage");
    store(&fs).save(&new_state(), NOW).expect("save");
    assert_eq!(fs.get("ui.json.bak"), bak, "garbage must not replace a good .bak");
    assert_eq!(fs.get(&format!("ui.json.corrupt-{NOW}")), Some(b"garbage".to_vec()));
    assert_eq!(loaded(&fs).state, new_state());
}

#[test]
fn recovery_from_bak_and_quarantine() {
    // AC-PERSIST-06: a missing primary loads `.bak`; the next save republishes ui.json.
    let fs = published_old();
    fs.0.files.lock().remove(&dir().join(FILE_NAME));
    let got = loaded(&fs);
    assert_eq!((got.state, got.source), (UiState::default(), Source::Backup));
    assert!(got.quarantined.is_empty());

    // AC-PERSIST-07: an unparsable primary is renamed with unchanged bytes; a second one in the same second gets
    // a distinct name and the first quarantine file is kept.
    let fs = published_old();
    fs.put(FILE_NAME, b"{\"version\":1,\"panel\":5}");
    let first = loaded(&fs);
    assert_eq!(first.source, Source::Backup);
    let q0 = dir().join(format!("ui.json.corrupt-{NOW}"));
    assert_eq!(first.quarantined, std::slice::from_ref(&q0));
    assert_eq!(fs.get(&name(&q0)), Some(b"{\"version\":1,\"panel\":5}".to_vec()));
    assert!(first.problems[0].contains("ui.json"), "{:?}", first.problems);
    fs.put(FILE_NAME, b"nope");
    let second = loaded(&fs);
    assert_eq!(second.quarantined, [dir().join(format!("ui.json.corrupt-{NOW}-1"))]);
    assert_eq!(fs.get(&name(&q0)), Some(b"{\"version\":1,\"panel\":5}".to_vec()));

    // AC-PERSIST-08: both unusable → defaults, both kept as quarantine files, problems name both.
    let fs = Fs::default();
    fs.put(FILE_NAME, b"x");
    fs.put("ui.json.bak", b"y");
    let both = loaded(&fs);
    assert_eq!((both.state, both.source), (UiState::default(), Source::Empty));
    assert_eq!(both.quarantined.len(), 2);
    assert_eq!(fs.get(&format!("ui.json.corrupt-{NOW}")), Some(b"x".to_vec()));
    assert_eq!(fs.get(&format!("ui.json.bak.corrupt-{NOW}")), Some(b"y".to_vec()));
    let text = both.problems.join("\n");
    assert!(text.contains("ui.json:") && text.contains("ui.json.bak:"), "{text}");

    // Only a bad `.bak`: quarantined, defaults.
    let fs = Fs::default();
    fs.put("ui.json.bak", b"y");
    assert_eq!(
        loaded(&fs).quarantined,
        [dir().join(format!("ui.json.bak.corrupt-{NOW}"))]
    );

    // First run: nothing at all, nothing touched, saving allowed.
    let fs = Fs::default();
    let mut s = store(&fs);
    let empty = s.load(NOW);
    assert_eq!((empty.source, empty.problems.len()), (Source::Empty, 0));
    s.save(&old_state(), NOW).expect("first-run save");
}

#[test]
fn newer_or_unreadable_files_block_saving() {
    for (primary, bak) in [(Some("{\"version\":12}"), None), (None, Some("{\"version\":12}"))] {
        let fs = Fs::default();
        if let Some(p) = primary {
            fs.put(FILE_NAME, p.as_bytes());
        }
        if let Some(b) = bak {
            fs.put("ui.json.bak", b.as_bytes());
        }
        let before = fs.names();
        let mut s = store(&fs);
        let got = s.load(NOW);
        assert_eq!((got.state, got.source), (UiState::default(), Source::Refused));
        assert!(got.problems[0].contains("newer"), "{:?}", got.problems);
        let err = s.save(&new_state(), NOW).expect_err("blocked");
        assert_eq!(err.stage, Stage::Blocked);
        assert_eq!(fs.names(), before);
    }
    for unreadable in ["ui.json", "ui.json.bak"] {
        let fs = Fs::default();
        fs.put("ui.json.bak", b"{\"version\":1}");
        *fs.0.unreadable.lock() = Some(dir().join(unreadable));
        let mut s = store(&fs);
        let got = s.load(NOW);
        assert_eq!(got.source, Source::Refused, "{unreadable}");
        assert!(got.problems[0].contains("unreadable"), "{:?}", got.problems);
        assert_eq!(s.save(&new_state(), NOW).expect_err("blocked").stage, Stage::Blocked);
    }
}

#[test]
fn quarantine_gives_up_after_1000_names() {
    let fs = Fs::default();
    fs.put(FILE_NAME, b"bad");
    for attempt in 0..1000 {
        fs.put(&name(&quarantine_name(Path::new(FILE_NAME), NOW, attempt)), b"old");
    }
    let mut s = store(&fs);
    let got = s.load(NOW);
    assert_eq!(got.source, Source::Refused);
    assert!(got.problems[0].contains("not quarantined"), "{:?}", got.problems);
    assert_eq!(fs.get(FILE_NAME), Some(b"bad".to_vec()));
    assert!(s.save(&old_state(), NOW).is_err());
}

#[test]
fn parse_verdicts_and_defaults() {
    assert_eq!(parse(b"{\"version\":1}"), Kind::Ok(UiState::default()));
    assert_eq!(parse::<UiState>(b"{\"version\":12}"), Kind::TooNew(12));
    assert_eq!(parse::<UiState>(b"{\"version\":99999999999}"), Kind::TooNew(u32::MAX));
    for bad in [
        &b"{}"[..],
        b"{\"version\":0}",
        b"{\"version\":\"1\"}",
        b"[1]",
        b"",
        b"{\"version\":1,\"zoom\":\"x\"}",
    ] {
        assert_eq!(
            parse::<UiState>(bad),
            Kind::Unusable,
            "{}",
            String::from_utf8_lossy(bad)
        );
    }
    // Missing keys take their defaults; PLAN's full shape (later tasks' keys included) parses.
    let plan = br#"{ "version": 1, "window": { "x": 120, "y": 80, "w": 1280, "h": 800, "maximized": false },
        "panel": { "width": 220, "visible": true, "agents_collapsed": false },
        "env_order": ["native"], "selected_env": "native", "collapsed_projects": ["p_1c2d3e4f"], "zoom": 0 }"#;
    let Kind::Ok(state) = parse::<UiState>(plan) else {
        panic!("PLAN shape must parse")
    };
    assert_eq!(state.window, old_state().window);
    assert_eq!(state.collapsed_projects, ["p_1c2d3e4f"]);
    assert_eq!(
        parse(b"{\"version\":1,\"panel\":{\"visible\":false}}"),
        Kind::Ok(UiState {
            panel: PanelState {
                visible: false,
                ..PanelState::default()
            },
            ..UiState::default()
        })
    );
    // Always written at this build's version, with `version` first-class in the file.
    let odd = UiState {
        version: 7,
        ..new_state()
    };
    assert_eq!(parse(&to_bytes(&odd)), Kind::Ok(new_state()));
    assert_eq!(version_of(&to_bytes(&UiState::default())), Some(VERSION));
    assert!(!String::from_utf8_lossy(&to_bytes(&UiState::default())).contains("window"));
}

#[test]
fn recovery_table() {
    type K = Kind<UiState>;
    let ok = K::Ok(UiState::default());
    assert_eq!(decide(&ok, &K::Unusable), Plan::UsePrimary);
    assert_eq!(decide(&K::TooNew(3), &ok), Plan::Refuse { version: 3 });
    assert_eq!(
        decide(&K::Missing, &ok),
        Plan::UseBackup {
            quarantine_primary: false
        }
    );
    assert_eq!(
        decide(&K::Unusable, &ok),
        Plan::UseBackup {
            quarantine_primary: true
        }
    );
    assert_eq!(decide(&K::Missing, &K::TooNew(4)), Plan::Refuse { version: 4 });
    let empty = |quarantine_primary, quarantine_bak| Plan::Empty {
        quarantine_primary,
        quarantine_bak,
    };
    assert_eq!(decide(&K::Missing, &K::Missing), empty(false, false));
    assert_eq!(decide(&K::Unusable, &K::Missing), empty(true, false));
    assert_eq!(decide(&K::Missing, &K::Unusable), empty(false, true));
    assert_eq!(decide(&K::Unusable, &K::Unusable), empty(true, true));
}

#[test]
fn file_names() {
    let f = Path::new("/s/ui.json");
    assert_eq!(bak_path(f), Path::new("/s/ui.json.bak"));
    assert_eq!(tmp_path(f, 7), Path::new("/s/ui.json.tmp.7"));
    assert_eq!(quarantine_name(f, 5, 0), Path::new("/s/ui.json.corrupt-5"));
    assert_eq!(quarantine_name(f, 5, 2), Path::new("/s/ui.json.corrupt-5-2"));
}

#[test]
fn window_placement() {
    let display = Rect {
        x: 0.0,
        y: 0.0,
        w: 1920.0,
        h: 1080.0,
    };
    let default = Placement::Centered { w: 1280.0, h: 800.0 };
    assert_eq!(placement(None, &[display]), default);
    let g = |x, y, w, h| WindowGeometry {
        x,
        y,
        w,
        h,
        maximized: true,
    };
    for empty in [g(10, 10, 0, 500), g(10, 10, 500, 0)] {
        assert_eq!(placement(Some(&empty), &[display]), default);
    }
    let at = |x: f32, y: f32| Placement::At {
        bounds: Rect {
            x,
            y,
            w: 800.0,
            h: 600.0,
        },
        maximized: true,
    };
    assert_eq!(placement(Some(&g(100, 50, 800, 600)), &[display]), at(100.0, 50.0));
    // Exactly MIN_VISIBLE px still on the display in both axes is reachable; one less is not.
    assert_eq!(
        placement(Some(&g(1888, 1048, 800, 600)), &[display]),
        at(1888.0, 1048.0)
    );
    let centered = Placement::Centered { w: 800.0, h: 600.0 };
    assert_eq!(placement(Some(&g(1889, 100, 800, 600)), &[display]), centered);
    assert_eq!(placement(Some(&g(100, 1049, 800, 600)), &[display]), centered);
    assert_eq!(
        placement(Some(&g(-768, -568, 800, 600)), &[display]),
        at(-768.0, -568.0)
    );
    assert_eq!(placement(Some(&g(-769, 100, 800, 600)), &[display]), centered);
    assert_eq!(placement(Some(&g(100, -569, 800, 600)), &[display]), centered);
    // A second display to the left keeps a window that was there.
    let left = Rect {
        x: -1920.0,
        y: 0.0,
        w: 1920.0,
        h: 1080.0,
    };
    assert_eq!(
        placement(Some(&g(-1800, 100, 800, 600)), &[display, left]),
        at(-1800.0, 100.0)
    );
    // Unknown displays: trust the saved geometry.
    assert_eq!(placement(Some(&g(-5000, 100, 800, 600)), &[]), at(-5000.0, 100.0));

    let saved = geometry(
        Rect {
            x: 10.4,
            y: -3.6,
            w: 1279.5,
            h: 799.4,
        },
        true,
    );
    assert_eq!(
        saved,
        WindowGeometry {
            x: 10,
            y: -4,
            w: 1280,
            h: 799,
            maximized: true
        }
    );
    assert_eq!(
        geometry(
            Rect {
                x: 0.0,
                y: 0.0,
                w: -5.0,
                h: 3.0
            },
            false
        )
        .w,
        0
    );
}

#[test]
fn panel_column() {
    let panel = PanelState::default();
    assert_eq!((panel.width, panel.visible), (220, true));
}

#[test]
fn ui_and_terminal_zoom_persist_independently() {
    // AC-A11Y-09 + AC-PERSIST-20: both levels survive a save and load, neither overwrites the other.
    let mut state = UiState::default();
    assert_eq!(state.zoom_state(), ZoomState::default());
    let zoom = ZoomState {
        ui: ZoomStep::new(2),
        terminal: ZoomStep::new(-3),
    };
    state.set_zoom_state(zoom);
    assert_eq!((state.zoom, state.terminal_zoom), (2, -3));
    let fs = Fs::default();
    store(&fs).save(&state, NOW).expect("save");
    assert_eq!(loaded(&fs).state.zoom_state(), zoom);
    let json: serde_json::Value = serde_json::from_slice(&to_bytes(&state)).expect("json");
    assert_eq!(
        (json["zoom"].as_i64(), json["terminal_zoom"].as_i64()),
        (Some(2), Some(-3)),
        "{json}"
    );

    // A file without `terminal_zoom` (PLAN's shape) keeps the terminal at 100 %; out-of-table steps clamp.
    let Kind::Ok(old) = parse::<UiState>(b"{\"version\":1,\"zoom\":1}") else {
        panic!("must parse")
    };
    assert_eq!(
        old.zoom_state(),
        ZoomState {
            ui: ZoomStep::new(1),
            terminal: ZoomStep::DEFAULT
        }
    );
    let Kind::Ok(wild) = parse::<UiState>(b"{\"version\":1,\"zoom\":99,\"terminal_zoom\":-99}") else {
        panic!("must parse")
    };
    assert_eq!(
        wild.zoom_state(),
        ZoomState {
            ui: ZoomStep::MAX,
            terminal: ZoomStep::MIN
        }
    );
}

#[test]
fn ui_json_env_selection_round_trip() {
    // AC-PERSIST-27: `env_order`, `selected_env` and the per-environment selection survive save and load, and
    // a crash at every publication step leaves exactly the old or exactly the new selection.
    let fs = Fs::default();
    store(&fs).save(&new_state(), NOW).expect("save");
    let back = loaded(&fs).state;
    assert_eq!(
        (&back.env_order, &back.selected_env, &back.selection),
        (
            &new_state().env_order,
            &new_state().selected_env,
            &new_state().selection
        )
    );
    let json: serde_json::Value = serde_json::from_slice(&to_bytes(&new_state())).expect("json");
    assert_eq!(
        json["selection"]["wsl:Ubuntu"],
        serde_json::json!({"project": "p_9f0c11aa", "worktree": "w_5d1c9a07",
                           "tab_per_worktree": {"w_5d1c9a07": "t_7a01c3e2"}})
    );
    for point in FaultPoint::ALL {
        let fs = published_old();
        fs.0.crash_at.set(Some(point));
        assert!(store(&fs).save(&new_state(), NOW).is_err());
        fs.revive();
        let got = loaded(&fs).state;
        let want = if point == FaultPoint::BeforeDirSync {
            new_state()
        } else {
            old_state()
        };
        assert_eq!(
            (got.selected_env, got.selection),
            (want.selected_env, want.selection),
            "{point:?}"
        );
    }
    // An unparsable primary falls back to the `.bak`'s selection and is kept aside.
    let fs = published_old();
    store(&fs).save(&new_state(), NOW).expect("save");
    fs.put(FILE_NAME, b"{\"version\":1,\"selection\":7}");
    let got = loaded(&fs);
    assert_eq!(
        (got.source, got.state.selection),
        (Source::Backup, old_state().selection)
    );
    assert_eq!(got.quarantined.len(), 1);
}

#[test]
fn pre_d2_ui_json_migrates_with_its_keys() {
    // A `ui.json` written before M2.D2: the same version, no per-environment keys. Everything it had is kept,
    // the new keys load empty, and the next save writes them.
    let fs = Fs::default();
    let old = br#"{"version":1,"window":{"x":120,"y":80,"w":1280,"h":800,"maximized":false},
        "panel":{"width":300,"visible":false,"agents_collapsed":true},"collapsed_projects":["p_1c2d3e4f"],
        "zoom":2,"terminal_zoom":-1}"#;
    fs.put(FILE_NAME, old);
    let got = loaded(&fs);
    assert_eq!(got.source, Source::Primary);
    let mut state = got.state;
    assert_eq!(
        (state.panel.width, state.panel.visible, state.zoom, state.terminal_zoom),
        (300, false, 2, -1)
    );
    assert_eq!(
        (state.window, state.collapsed_projects.clone()),
        (old_state().window, vec!["p_1c2d3e4f".into()])
    );
    assert!(state.env_order.is_empty() && state.selected_env.is_none() && state.selection.is_empty());
    state.selected_env = Some("native".into());
    state.record_worktree("native", "p_1", "w_1");
    store(&fs).save(&state, NOW).expect("save");
    assert_eq!(
        fs.get("ui.json.bak").as_deref(),
        Some(&old[..]),
        "the old file is the `.bak`"
    );
    let json: serde_json::Value = serde_json::from_slice(&fs.get(FILE_NAME).expect("ui.json")).expect("json");
    assert_eq!(
        (json["version"].as_u64(), json["panel"]["width"].as_u64()),
        (Some(VERSION.into()), Some(300))
    );
    assert_eq!(json["selected_env"].as_str(), Some("native"));
    assert_eq!(json["selection"]["native"]["worktree"].as_str(), Some("w_1"));
    // Absent until the app knows them.
    let fresh = String::from_utf8(to_bytes(&UiState::default())).expect("utf-8");
    assert!(
        !fresh.contains("selected_env") && !fresh.contains("\"project\""),
        "{fresh}"
    );
}

#[test]
fn selection_records_per_environment() {
    let mut s = UiState::default();
    assert_eq!(s.env_selection("native"), None);
    assert_eq!(s.remembered_tab("native", "w_1"), None);
    s.record_worktree("native", "p_1", "w_1");
    s.record_tab("native", "w_1", "t_1");
    s.record_tab("native", "w_2", "t_2");
    s.record_worktree("wsl:Ubuntu", "p_9", "w_9");
    s.record_worktree("native", "p_1", "w_2");
    s.record_tab("native", "w_1", "t_3");
    let native = s.env_selection("native").expect("native");
    assert_eq!(
        (native.project.as_deref(), native.worktree.as_deref()),
        (Some("p_1"), Some("w_2"))
    );
    assert_eq!(s.remembered_tab("native", "w_1"), Some("t_3"));
    assert_eq!(s.remembered_tab("native", "w_2"), Some("t_2"));
    assert_eq!(s.remembered_tab("wsl:Ubuntu", "w_1"), None);
    let ubuntu = s.env_selection("wsl:Ubuntu").expect("ubuntu");
    assert_eq!(
        (ubuntu.project.as_deref(), ubuntu.worktree.as_deref()),
        (Some("p_9"), Some("w_9"))
    );
    assert!(ubuntu.tab_per_worktree.is_empty());

    let envs = ["native", "wsl:Ubuntu", "wsl:Arch"];
    assert_eq!(s.start_env(envs), 0, "nothing saved");
    s.selected_env = Some("wsl:Arch".into());
    assert_eq!(s.start_env(envs), 2);
    s.selected_env = Some("wsl:Gone".into());
    assert_eq!(s.start_env(envs), 0, "an environment no longer listed");
}

#[test]
fn siblings_share_the_filesystem_in_the_state_dir() {
    let fs = Fs::default();
    let ui = store(&fs);
    assert_eq!(ui.dir(), dir());
    assert_eq!(ui.file(), dir().join(FILE_NAME));
    let other: Store<UiState> = ui.sibling(Path::new("envs/x.json"));
    assert_eq!(other.file(), dir().join("envs/x.json"));
    other.save(&new_state(), NOW).expect("save");
    assert_eq!(fs.get("envs/x.json"), Some(to_bytes(&new_state())));
    assert!(tmp_files(&fs).is_empty());
}

/// AC-TABS-21: the last program made from the chooser is remembered and survives `ui.json`; an unknown key is unset.
#[test]
fn the_last_new_tab_kind_is_remembered() {
    let mut s = UiState::default();
    assert_eq!(s.new_tab_kind(), None);
    assert!(s.record_new_tab_kind(Harness::Codex));
    assert!(!s.record_new_tab_kind(Harness::Codex), "the same kind changes nothing");
    assert_eq!(s.new_tab_kind(), Some(Harness::Codex));
    let json = serde_json::to_string(&s).expect("serialise");
    assert!(json.contains(r#""last_new_tab_kind":"codex""#), "{json}");
    let back: UiState = serde_json::from_str(&json).expect("parse");
    assert_eq!(back.new_tab_kind(), Some(Harness::Codex));
    let unknown: UiState = serde_json::from_str(r#"{"last_new_tab_kind":"emacs"}"#).expect("parse");
    assert_eq!((unknown.new_tab_kind(), unknown.new_tab_program()), (None, None));
    // AC-TABS-29: one of the user's own programs too, until another is chosen.
    let mut own = back;
    assert!(own.record_new_tab_program("program:lazygit"));
    assert!(!own.record_new_tab_program("program:lazygit"));
    assert_eq!(
        (own.new_tab_kind(), own.new_tab_program()),
        (None, Some("program:lazygit"))
    );
    assert!(own.record_new_tab_kind(Harness::Codex));
    assert_eq!(own.new_tab_program(), None);
    assert!(
        !serde_json::to_string(&UiState::default())
            .expect("serialise")
            .contains("last_new_tab_kind")
    );
}

/// AC-SSH-42: a removed environment leaves nothing, and the others keep theirs.
#[test]
fn a_forgotten_environment_is_gone_from_the_state() {
    let mut state = UiState {
        env_order: ["ssh:a", "native", "ssh:b"].map(str::to_owned).to_vec(),
        selected_env: Some("ssh:a".to_owned()),
        ..UiState::default()
    };
    for env in ["ssh:a", "ssh:b"] {
        state.record_worktree(env, "p_00000001", "w_00000001");
    }
    state.command_told = vec!["ssh:a".into(), "ssh:b".into()];
    state.pinned_order = vec!["ssh:a/t_1".into(), "ssh:b/t_1".into()];
    state.last_used = vec!["env.select:ssh:b".into(), "env.select:ssh:a".into()];
    state.forget_env("ssh:b");
    assert_eq!(state.pinned_order, ["ssh:a/t_1"]);
    assert_eq!(state.last_used, ["env.select:ssh:a"]);
    assert_eq!(state.command_told, ["ssh:a"], "a server added again is told again");
    assert_eq!(state.env_order, ["ssh:a", "native"]);
    assert_eq!(state.selected_env.as_deref(), Some("ssh:a"), "another one was selected");
    assert!(state.env_selection("ssh:a").is_some() && state.env_selection("ssh:b").is_none());
    state.forget_env("ssh:a");
    assert_eq!((state.env_order.len(), &state.selected_env), (1, &None));
}
