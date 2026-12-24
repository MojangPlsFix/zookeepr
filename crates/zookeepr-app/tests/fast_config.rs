//! `vm/config.rs` (M1.U20, D52): template, defaults, unknown keys, round-trips, reload decisions, paths.
//! AC-PROTO-46 (reload on focus, injected stamps and fake FS), AC-STATE-26 (reload applies `[keys]` and
//! `[environments] hidden`; an unparsable file keeps the previous settings), AC-RAIL-22 (`hidden` semantics),
//! AC-CONFIG-01 to 04 (problems and what applies instead, `problems.rs`; saves seen while the window has focus).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use zookeepr_app::vm::config::servers::Entry;
use zookeepr_app::vm::config::{
    CodexNoDaemon, Config, ConfigDiff, ConfigFs, ConfigLoader, ConfigPaths, CoreOs, FileStamp, LineHeight, Problem,
    Program, Reload, Section, Stamp, TEMPLATE, Trigger, Unparsable, UpdateFirst, check, should_reload,
};
use zookeepr_app::vm::env_look::Look;
use zookeepr_app::vm::metrics::TerminalFont;
use zookeepr_proto::msg::{
    AgentSettings, AutoBool, ClaudeUsage, ProviderUsage, ResumeSettings, Scrollback, Settings, UpdateBeforeResume,
    UsageSwitches,
};

#[path = "fast_config/change.rs"]
mod change;
#[path = "fast_config/core_os.rs"]
mod core_os;
#[path = "fast_config/edit.rs"]
mod edit;
#[path = "fast_config/problems.rs"]
mod problems;
#[path = "fast_config/programs.rs"]
mod programs;
#[path = "fast_config/std_fs.rs"]
mod std_fs;
#[path = "fast_config/template.rs"]
mod template;

/// `text` read over the defaults.
fn parse(text: &str) -> Result<(Config, Vec<Problem>), Unparsable> {
    check(text, &Config::default(), &[]).map(|read| (read.config, read.problems))
}

// ---------------------------------------------------------------------------------------------------------------
// Fake file system

#[derive(Default)]
struct FsState {
    files: BTreeMap<PathBuf, (SystemTime, String)>,
    reads: usize,
    creates: usize,
    mtime_error: bool,
    read_error: bool,
    create_error: bool,
    /// What others write, one edit each time the app is about to write.
    others: Vec<String>,
    refuse_write: bool,
    /// What another program writes right before the app's step (a call, or the look inside `replace`) of this number.
    racing: Option<(usize, String)>,
    steps: usize,
}

#[derive(Clone, Default)]
struct FakeFs(Rc<RefCell<FsState>>);

fn at(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
}

impl FakeFs {
    fn put(&self, path: &Path, secs: u64, text: &str) {
        self.0
            .borrow_mut()
            .files
            .insert(path.to_path_buf(), (at(secs), text.to_owned()));
    }
    fn remove(&self, path: &Path) {
        self.0.borrow_mut().files.remove(path);
    }
    fn reads(&self) -> usize {
        self.0.borrow().reads
    }
    fn creates(&self) -> usize {
        self.0.borrow().creates
    }
    fn step(&self, path: &Path) {
        let mut st = self.0.borrow_mut();
        st.steps += 1;
        let now = st.steps;
        if let Some((_, text)) = st.racing.take_if(|(step, _)| *step == now) {
            st.files.insert(path.to_path_buf(), (at(100), text));
        }
    }
    fn text(&self, path: &Path) -> Option<String> {
        self.0.borrow().files.get(path).map(|(_, t)| t.clone())
    }
}

impl ConfigFs for FakeFs {
    fn stamp(&self, path: &Path) -> io::Result<Stamp> {
        self.step(path);
        let st = self.0.borrow();
        if st.mtime_error {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "stat denied"));
        }
        Ok(st.files.get(path).map(|(modified, text)| FileStamp {
            modified: *modified,
            len: text.len() as u64,
            at: path.to_path_buf(),
        }))
    }
    fn read(&self, path: &Path) -> io::Result<Option<String>> {
        self.step(path);
        let mut st = self.0.borrow_mut();
        st.reads += 1;
        if st.read_error {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "read denied"));
        }
        Ok(st.files.get(path).map(|(_, t)| t.clone()))
    }
    fn create_new(&self, path: &Path, contents: &str) -> io::Result<()> {
        self.step(path);
        let mut st = self.0.borrow_mut();
        st.creates += 1;
        if st.create_error {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "read-only"));
        }
        if st.files.contains_key(path) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "exists"));
        }
        st.files.insert(path.to_path_buf(), (at(1), contents.to_owned()));
        Ok(())
    }
    fn replace(&self, path: &Path, read: &Stamp, contents: &str) -> io::Result<bool> {
        if self.0.borrow().refuse_write {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the file is read-only"));
        }
        let now = self.stamp(path)?.map_or(0, |s| {
            s.modified
                .duration_since(SystemTime::UNIX_EPOCH)
                .expect("later")
                .as_secs()
        });
        if !self.0.borrow().others.is_empty() {
            let other = self.0.borrow_mut().others.remove(0);
            self.put(path, now + 1, &other);
        }
        if self.stamp(path)? != *read {
            return Ok(false);
        }
        self.put(path, now + 1, contents);
        Ok(true)
    }
}

fn paths() -> ConfigPaths {
    ConfigPaths::new(Path::new("/h/config"), Path::new("/h/state"))
}

fn file() -> PathBuf {
    PathBuf::from("/h/config/config.toml")
}

fn started(fs: &FakeFs) -> (ConfigLoader<FakeFs>, Reload) {
    let (loader, first, _) = ConfigLoader::start(fs.clone(), paths(), Vec::new());
    (loader, first)
}

fn applied(r: Reload) -> ConfigDiff {
    match r {
        Reload::Applied(a) => a,
        other => panic!("expected Applied, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Round-trips and diff

type Mutator = (Section, fn(&mut Config));

fn mutators() -> Vec<Mutator> {
    vec![
        (Section::App, |c| c.app.start_at_login = false),
        (Section::Terminal, |c| c.terminal.font_size = 17),
        (Section::Terminal, |c| {
            c.terminal.line_height = LineHeight::try_from(1.25).expect("finite")
        }),
        (Section::Terminal, |c| c.terminal.scrollback_lines = 5),
        (Section::Terminal, |c| c.terminal.scrollback_max_bytes = 1 << 20),
        (Section::Shell, |c| c.shell.windows = "C:\\tools\\pwsh.exe".to_owned()),
        (Section::Shell, |c| c.shell.unix = "/usr/bin/fish".to_owned()),
        (Section::ShellIntegration, |c| c.shell_integration.enabled = false),
        (Section::Environments, |c| {
            c.environments.hidden = vec!["wsl:Arch".to_owned(), "native".to_owned()]
        }),
        (Section::Servers, |c| {
            let entry = Entry {
                destination: "dev@build.example".to_owned(),
                look: Look {
                    name: Some("Build box".to_owned()),
                    ..Look::default()
                },
            };
            c.servers.insert("build".to_owned(), entry);
        }),
        (Section::Programs, |c| {
            c.programs.push(Program {
                name: "Dev server".to_owned(),
                command: ["npm", "run", "dev"].map(str::to_owned).to_vec(),
            });
        }),
        (Section::Resume, |c| c.resume.enabled = false),
        (Section::Resume, |c| c.resume.max_parallel_agents = 7),
        (Section::Agents, |c| c.agents.codex_no_daemon = CodexNoDaemon::On),
        (Section::Agents, |c| c.agents.codex_no_daemon = CodexNoDaemon::Off),
        (Section::Agents, |c| c.agents.check_updates = false),
        (Section::Agents, |c| c.agents.update_before_resume = UpdateFirst::Never),
        (Section::Notify, |c| c.notify.os_toasts = false),
        (Section::Usage, |c| c.usage.show_remaining = true),
        (Section::Usage, |c| c.usage.claude.enabled = false),
        (Section::Usage, |c| c.usage.claude.poll = false),
        (Section::Usage, |c| c.usage.claude.statusline = false),
        (Section::Usage, |c| c.usage.codex.enabled = false),
        (Section::Usage, |c| c.usage.copilot.enabled = false),
        (Section::Ui, |c| c.ui.reduce_motion = true),
        (Section::Keys, |c| {
            c.keys.insert("tab.close".to_owned(), "none".to_owned());
            c.keys.insert("tab.new".to_owned(), "Ctrl+Shift+Y".to_owned());
        }),
        (Section::Log, |c| c.log.level = "debug".to_owned()),
    ]
}

#[test]
fn every_section_round_trips_and_diffs_as_exactly_that_section() {
    let mut covered = Vec::new();
    for (section, mutate) in mutators() {
        let mut changed = Config::default();
        mutate(&mut changed);
        assert_ne!(changed, Config::default(), "{section:?} mutator is a no-op");

        let text = toml::to_string(&changed).expect("serialise");
        let (back, warnings) = parse(&text).expect("re-parse");
        assert_eq!(back, changed, "{section:?} round trip:\n{text}");
        assert!(warnings.is_empty(), "{section:?}: {warnings:?}");

        assert_eq!(
            Config::default().diff(&changed),
            ConfigDiff { changed: vec![section] },
            "{section:?}"
        );
        assert_eq!(
            changed.diff(&Config::default()),
            ConfigDiff { changed: vec![section] },
            "{section:?} reverse"
        );
        assert_eq!(changed.diff(&changed.clone()), ConfigDiff::default());
        covered.push(section);
    }
    covered.sort();
    covered.dedup();
    assert_eq!(covered, Section::ALL.to_vec(), "a section has no round-trip case");
}

#[test]
fn diff_lists_several_sections_in_file_order() {
    let mut new = Config::default();
    new.log.level = "trace".to_owned();
    new.app.start_at_login = false;
    new.keys.insert("tab.new".to_owned(), "none".to_owned());
    let diff = Config::default().diff(&new);
    assert_eq!(diff.changed, vec![Section::App, Section::Keys, Section::Log]);
    assert!(!diff.is_empty());
    assert!(diff.contains(Section::Keys));
    assert!(!diff.contains(Section::Ui));
    assert!(ConfigDiff::default().is_empty());
    assert!(!ConfigDiff::default().contains(Section::App));
}

#[test]
fn codex_no_daemon_accepts_auto_true_false_only() {
    for (text, want) in [
        ("\"auto\"", CodexNoDaemon::Auto),
        ("true", CodexNoDaemon::On),
        ("false", CodexNoDaemon::Off),
    ] {
        let (c, _) = parse(&format!("[agents]\ncodex_no_daemon = {text}\n")).expect(text);
        assert_eq!(c.agents.codex_no_daemon, want);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Unknown keys and errors

#[test]
fn unknown_keys_warn_with_their_dotted_path_and_the_rest_still_applies() {
    let text = "\
top_level = 1
[mystery]
x = 1
[terminal]
font_size = 16
font_family = \"Comic Sans\"
[usage]
show_remaining = true
[usage.claude]
poll = false
bogus = true
[usage.gemini]
enabled = true
[log]
level = \"warn\"
";
    let (config, problems) = parse(text).expect("parses");
    let mut want = Config::default();
    want.terminal.font_size = 16;
    want.usage.show_remaining = true;
    want.usage.claude.poll = false;
    want.log.level = "warn".to_owned();
    assert_eq!(config, want);

    let shown: Vec<String> = problems.iter().map(ToString::to_string).collect();
    assert_eq!(
        shown,
        [
            "config.toml, line 1: top_level stands outside every section. It is ignored.",
            "config.toml, line 2: there is no section [mystery]. It is ignored.",
            "config.toml, line 6: there is no setting font_family in [terminal]. It is ignored.",
            "config.toml, line 11: there is no setting bogus in [usage.claude]. It is ignored.",
            "config.toml, line 12: there is no section [usage.gemini]. It is ignored.",
        ]
    );
}

/// `[terminal] font_size` and `line_height` (user decision 2026-12-14) become the cell metrics' font; an integer
/// line height is accepted, any finite value is kept as written (the metrics clamp it), and a non-finite one is
/// wrong.
#[test]
fn terminal_font_comes_from_font_size_and_line_height() {
    let (c, w) = parse("[terminal]\nfont_size = 16\nline_height = 1.2\n").expect("font");
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(
        c.terminal_font(),
        TerminalFont {
            size_px: 16.0,
            line_height: 1.2
        }
    );
    let (c, _) = parse("[terminal]\nline_height = 2\n").expect("integer");
    assert_eq!(c.terminal_font().line_height, 2.0);
    let (c, _) = parse("[terminal]\nline_height = 5.0\n").expect("out of range");
    assert_eq!(f64::from(c.terminal.line_height), 5.0);
    for bad in ["nan", "inf", "-inf", "\"tall\""] {
        let (c, problems) = parse(&format!("[terminal]\nline_height = {bad}\n")).expect("parses");
        assert_eq!((c, problems.len()), (Config::default(), 1), "{bad}");
    }
    assert!(LineHeight::try_from(f64::NAN).is_err());
    assert_eq!(LineHeight::default(), LineHeight::DEFAULT);
    assert_eq!(LineHeight::DEFAULT.get(), 1.0);
}

// ---------------------------------------------------------------------------------------------------------------
// Reload decisions

#[test]
fn should_reload_truth_table() {
    let stamp = |secs, len, path: &str| {
        Some(FileStamp {
            modified: at(secs),
            len,
            at: path.into(),
        })
    };
    let a = stamp(1, 9, "/a");
    // Later, the rest of a half-written file at the same time, and another file behind the link.
    let changed = [stamp(2, 9, "/a"), stamp(1, 10, "/a"), stamp(1, 9, "/b")];
    let gone = [None, stamp(2, 0, "/a")];
    for trigger in [Trigger::Focus, Trigger::Change] {
        assert!(!should_reload(trigger, Some(&a), &a), "{trigger:?}");
        assert!(!should_reload(trigger, Some(&None), &None), "{trigger:?}");
        assert!(should_reload(trigger, Some(&None), &a), "{trigger:?}");
        assert!(should_reload(trigger, None, &a), "{trigger:?}: the last read failed");
        for now in &changed {
            assert!(should_reload(trigger, Some(&a), now), "{trigger:?} {now:?}");
        }
    }
    // Between an editor's removal and its rename the file is gone or empty; only a focus takes that as it is.
    for now in &gone {
        assert!(should_reload(Trigger::Focus, Some(&a), now), "{now:?}");
        assert!(!should_reload(Trigger::Change, Some(&a), now), "{now:?}");
    }
    assert!(should_reload(Trigger::Focus, None, &None));
    for now in [&a, &None] {
        assert!(should_reload(Trigger::Action, Some(&a), now), "{now:?}");
    }
}

#[test]
fn reload_on_focus_when_mtime_changes() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "[ui]\nreduce_motion = true\n");
    let (mut loader, first) = started(&fs);
    assert!(applied(first).contains(Section::Ui));
    assert!(loader.config().ui.reduce_motion);
    let reads = fs.reads();

    // Unchanged mtime: nothing is read and nothing is reported (so nothing is pushed).
    assert_eq!(loader.check(Trigger::Focus), Reload::Skipped);
    assert_eq!(loader.check(Trigger::Focus), Reload::Skipped);
    assert_eq!(fs.reads(), reads);

    // Changed mtime: one read, one Applied (the single core.settings push).
    fs.put(
        &file(),
        11,
        "[ui]\nreduce_motion = false\n[notify]\nos_toasts = false\n",
    );
    let a = applied(loader.check(Trigger::Focus));
    assert_eq!(fs.reads(), reads + 1);
    assert_eq!(a.changed, vec![Section::Notify, Section::Ui]);
    assert!(!loader.config().ui.reduce_motion && !loader.config().notify.os_toasts);

    // And the new mtime is now the baseline.
    assert_eq!(loader.check(Trigger::Focus), Reload::Skipped);
    assert_eq!(fs.reads(), reads + 1);
}

#[test]
fn an_older_mtime_also_counts_as_changed() {
    let fs = FakeFs::default();
    fs.put(&file(), 50, "[ui]\nreduce_motion = true\n");
    let (mut loader, _) = started(&fs);
    fs.put(&file(), 20, "");
    assert!(matches!(loader.check(Trigger::Focus), Reload::Applied(_)));
    assert!(!loader.config().ui.reduce_motion);
}

#[test]
fn reload_action_reads_regardless_of_mtime() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "[log]\nlevel = \"trace\"\n");
    let (mut loader, _) = started(&fs);
    let reads = fs.reads();
    let a = applied(loader.check(Trigger::Action));
    assert_eq!(fs.reads(), reads + 1);
    assert!(a.is_empty());

    // Same mtime, new contents (a coarse-mtime FS): the explicit action still picks it up.
    fs.put(&file(), 10, "[log]\nlevel = \"debug\"\n");
    assert_eq!(loader.check(Trigger::Focus), Reload::Skipped);
    assert_eq!(applied(loader.check(Trigger::Action)).changed, vec![Section::Log]);
    assert_eq!(loader.config().log.level, "debug");
}

#[test]
fn reload_applies_changed_keys_and_hidden_environments() {
    // s-config-reload: step 1 to 5.
    let fs = FakeFs::default();
    fs.put(&file(), 10, "");
    let (mut loader, _) = started(&fs);
    assert!(loader.config().keys.is_empty());
    assert!(!loader.config().environments.is_hidden("wsl:Arch"));

    fs.put(
        &file(),
        11,
        "[keys]\n\"tab.new\" = \"Ctrl+Shift+Y\"\n[environments]\nhidden = [\"wsl:Arch\"]\n",
    );
    let a = applied(loader.check(Trigger::Focus));
    assert_eq!(a.changed, vec![Section::Environments, Section::Keys]);
    assert_eq!(
        loader.config().keys.get("tab.new").map(String::as_str),
        Some("Ctrl+Shift+Y")
    );
    assert!(loader.config().environments.is_hidden("wsl:Arch"));

    // Focus again with the file unchanged: no reload.
    assert_eq!(loader.check(Trigger::Focus), Reload::Skipped);

    // Rewritten with `hidden = []`, then the palette action.
    fs.put(
        &file(),
        12,
        "[environments]\nhidden = []\n[keys]\n\"tab.new\" = \"Ctrl+Shift+Y\"\n",
    );
    let a = applied(loader.check(Trigger::Action));
    assert_eq!(a.changed, vec![Section::Environments]);
    assert!(!loader.config().environments.is_hidden("wsl:Arch"));
    assert_eq!(loader.config().keys.len(), 1);
}

#[test]
fn unparsable_file_keeps_previous_settings_and_is_not_retried_until_it_changes() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "[terminal]\nfont_size = 15\n");
    let (mut loader, _) = started(&fs);
    assert_eq!(loader.config().terminal.font_size, 15);
    let reads = fs.reads();

    fs.put(&file(), 11, "[terminal\nfont_size = 99\n");
    assert!(matches!(loader.check(Trigger::Focus), Reload::Failed));
    assert_eq!(loader.config().terminal.font_size, 15);
    assert_eq!(fs.reads(), reads + 1);

    // Same broken file, focus again: not re-read, not re-reported.
    assert_eq!(loader.check(Trigger::Focus), Reload::Skipped);
    assert_eq!(fs.reads(), reads + 1);

    // The explicit action does re-read it and fails again, settings still in force.
    assert!(matches!(loader.check(Trigger::Action), Reload::Failed));
    assert_eq!(loader.config().terminal.font_size, 15);

    // Fixed: applied against the settings that stayed in force.
    fs.put(&file(), 13, "[terminal]\nfont_size = 15\n[log]\nlevel = \"warn\"\n");
    assert_eq!(applied(loader.check(Trigger::Focus)).changed, vec![Section::Log]);
}

#[test]
fn deleted_file_means_defaults_and_is_not_recreated_by_reload() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "[ui]\nreduce_motion = true\n");
    let (mut loader, _) = started(&fs);
    let creates = fs.creates();
    fs.remove(&file());
    let a = applied(loader.check(Trigger::Focus));
    assert_eq!(a.changed, vec![Section::Ui]);
    assert_eq!(*loader.config(), Config::default());
    assert_eq!(
        fs.creates(),
        creates,
        "the file is never rewritten behind the user's back"
    );
    assert_eq!(fs.text(&file()), None);
    assert_eq!(loader.check(Trigger::Focus), Reload::Skipped);
}

#[test]
fn stat_and_read_failures_keep_the_previous_settings() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "[ui]\nreduce_motion = true\n");
    let (mut loader, _) = started(&fs);

    fs.0.borrow_mut().mtime_error = true;
    assert_eq!(loader.check(Trigger::Focus), Reload::Failed);
    assert_eq!(
        loader.problems()[0].to_string(),
        "config.toml: the file cannot be read (stat denied). The settings from before stay."
    );
    assert_eq!(loader.check(Trigger::Action), Reload::Failed);
    assert!(loader.config().ui.reduce_motion);
    fs.0.borrow_mut().mtime_error = false;
    // Readable again although nothing was written: the problem goes.
    assert_eq!(loader.check(Trigger::Focus), Reload::Applied(ConfigDiff::default()));
    assert_eq!(loader.problems(), []);

    fs.put(&file(), 11, "[ui]\nreduce_motion = false\n");
    fs.0.borrow_mut().read_error = true;
    assert_eq!(loader.check(Trigger::Focus), Reload::Failed);
    assert!(loader.problems()[0].what.contains("read denied"));
    assert!(loader.config().ui.reduce_motion);

    // A failed read does not consume the change: the next focus retries.
    fs.0.borrow_mut().read_error = false;
    assert!(matches!(loader.check(Trigger::Focus), Reload::Applied(_)));
    assert!(!loader.config().ui.reduce_motion);
}

// ---------------------------------------------------------------------------------------------------------------
// First run, Open config, Open logs folder

#[test]
fn first_run_writes_the_template_once_and_loads_defaults() {
    let fs = FakeFs::default();
    let (mut loader, first) = started(&fs);
    assert_eq!(fs.creates(), 1);
    assert_eq!(fs.text(&file()).as_deref(), Some(TEMPLATE));
    assert_eq!(
        first,
        Reload::Applied(ConfigDiff::all()),
        "nothing followed any settings yet"
    );
    assert_eq!(loader.problems(), []);
    assert_eq!(*loader.config(), Config::default());

    // The template's own mtime is the baseline; later runs and reloads never write again.
    assert_eq!(loader.check(Trigger::Focus), Reload::Skipped);
    let (_second, again) = started(&fs);
    assert!(matches!(again, Reload::Applied(_)));
    assert_eq!(fs.text(&file()).as_deref(), Some(TEMPLATE));
}

#[test]
fn existing_file_is_loaded_and_never_overwritten() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "[log]\nlevel = \"trace\"\n");
    let (loader, first) = started(&fs);
    assert_eq!(fs.text(&file()).as_deref(), Some("[log]\nlevel = \"trace\"\n"));
    assert_eq!(first, Reload::Applied(ConfigDiff::all()));
    assert_eq!(loader.config().log.level, "trace");
}

#[test]
fn unwritable_template_is_told_and_defaults_stay_in_force() {
    let fs = FakeFs::default();
    fs.0.borrow_mut().create_error = true;
    let (loader, first, template_error) = ConfigLoader::start(fs, paths(), Vec::new());
    assert_eq!(template_error.as_deref(), Some("read-only"));
    assert_eq!(first, Reload::Applied(ConfigDiff::all()), "no file means the defaults");
    assert!(loader.usable());
    assert_eq!(*loader.config(), Config::default());
}

/// AC-CONFIG-03: the settings of a start with a broken file are not the user's; the first good file is new in full.
#[test]
fn broken_file_at_startup_leaves_defaults_and_is_not_usable_until_fixed() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "[app]\noops = = =");
    let (mut loader, first) = started(&fs);
    assert_eq!(first, Reload::Failed);
    assert!(!loader.usable());
    assert_eq!(*loader.config(), Config::default());
    assert_eq!(loader.problems()[0].line, Some(2));
    assert_eq!(
        loader.problems()[0].instead,
        "This window uses the defaults until it is fixed"
    );
    assert_eq!(loader.check(Trigger::Focus), Reload::Skipped);
    fs.put(&file(), 11, "[ui]\nreduce_motion = true\n");
    assert_eq!(loader.check(Trigger::Focus), Reload::Applied(ConfigDiff::all()));
    assert!(loader.usable());
    assert_eq!(loader.problems(), []);
    // From now on only what changed is.
    fs.put(&file(), 12, "");
    assert_eq!(applied(loader.check(Trigger::Focus)).changed, vec![Section::Ui]);
    fs.put(&file(), 13, "[ui");
    assert_eq!(loader.check(Trigger::Focus), Reload::Failed);
    assert!(loader.usable(), "the last good settings stay the user's");
}

/// AC-CONFIG-04: a save seen in the file's folder applies like a focus, except while an editor has the file away.
#[test]
fn a_change_in_the_folder_applies_a_save_and_skips_the_middle_of_one() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "[ui]\nreduce_motion = true\n");
    let (mut loader, _) = started(&fs);
    let reads = fs.reads();
    assert_eq!(
        loader.check(Trigger::Change),
        Reload::Skipped,
        "another file in the folder"
    );
    fs.remove(&file());
    assert_eq!(loader.check(Trigger::Change), Reload::Skipped, "renamed away");
    fs.put(&file(), 11, "");
    assert_eq!(loader.check(Trigger::Change), Reload::Skipped, "truncated");
    assert!(loader.config().ui.reduce_motion);
    assert_eq!(fs.reads(), reads);
    fs.put(&file(), 11, "[notify]\nos_toasts = false\n");
    assert_eq!(
        applied(loader.check(Trigger::Change)).changed,
        vec![Section::Notify, Section::Ui],
        "written at the same time as the truncation"
    );
}

#[test]
fn startup_io_failure_is_reported_and_retried_on_focus() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "[ui]\nreduce_motion = true\n");
    fs.0.borrow_mut().read_error = true;
    let (mut loader, first) = started(&fs);
    assert!(matches!(first, Reload::Failed));
    assert_eq!(*loader.config(), Config::default());
    fs.0.borrow_mut().read_error = false;
    assert!(matches!(loader.check(Trigger::Focus), Reload::Applied(_)));
    assert!(loader.config().ui.reduce_motion);
}

#[test]
fn open_config_resolves_the_file_and_recreates_a_deleted_template() {
    let fs = FakeFs::default();
    let (loader, _) = started(&fs);
    assert_eq!(loader.open_config_path(), Ok(file()));
    assert_eq!(fs.creates(), 2, "attempted, found existing");
    assert_eq!(fs.text(&file()).as_deref(), Some(TEMPLATE));

    fs.put(&file(), 5, "[log]\nlevel = \"warn\"\n");
    assert_eq!(loader.open_config_path(), Ok(file()));
    assert_eq!(
        fs.text(&file()).as_deref(),
        Some("[log]\nlevel = \"warn\"\n"),
        "user edits are never replaced"
    );

    fs.remove(&file());
    assert_eq!(loader.open_config_path(), Ok(file()));
    assert_eq!(fs.text(&file()).as_deref(), Some(TEMPLATE));

    fs.remove(&file());
    fs.0.borrow_mut().create_error = true;
    assert_eq!(loader.open_config_path(), Err("read-only".to_owned()));
}

#[test]
fn paths_resolve_from_the_layout_directories() {
    let p = ConfigPaths::new(Path::new("/h/config"), Path::new("/h/state"));
    assert_eq!(p.file(), Path::new("/h/config/config.toml"));
    assert_eq!(p.logs_dir(), Path::new("/h/state"));
    let (loader, _) = started(&FakeFs::default());
    assert_eq!(loader.paths(), &p);
}

/// The app keeps one loader over a boxed disk: the box forwards the template write, the read and the stamp.
#[test]
fn boxed_fs_forwards_to_the_disk() {
    let fs = FakeFs::default();
    let (mut loader, first, _) = ConfigLoader::start(Box::new(fs.clone()) as Box<dyn ConfigFs>, paths(), Vec::new());
    assert!(matches!(first, Reload::Applied(_)));
    assert_eq!(
        (fs.creates(), fs.text(&file()).as_deref()),
        (1, Some(TEMPLATE)),
        "template written"
    );
    assert_eq!(
        loader.check(Trigger::Focus),
        Reload::Skipped,
        "the box reports the template's stamp"
    );
    fs.put(&file(), 9, "[log]\nlevel = \"debug\"\n");
    assert_eq!(applied(loader.check(Trigger::Focus)).changed, vec![Section::Log]);
    assert_eq!(loader.config().log.level, "debug");
}

// ---------------------------------------------------------------------------------------------------------------
// `core.settings` from the config (AC-PROTO-41)

/// The daemon-relevant keys reach `core.settings`: defaults equal the wire defaults (but this app can ask before the
/// restore, which one that leaves `update_before_resume` out cannot), each key maps to its field,
/// and `[shell]` follows the core's OS.
#[test]
fn core_settings_follow_config() {
    for os in [CoreOs::Windows, CoreOs::Unix] {
        let mut wire = Settings::default();
        assert_eq!(wire.agents.update_before_resume, None);
        wire.agents.update_before_resume = Some(UpdateBeforeResume::Ask);
        assert_eq!(Config::default().core_settings(os), wire);
    }
    let (config, warnings) = parse(
        r#"
        [terminal]
        scrollback_lines = 100
        scrollback_max_bytes = 4096
        [shell]
        windows = 'C:\pwsh.exe'
        unix = "/bin/fish"
        [shell_integration]
        enabled = false
        [resume]
        enabled = false
        max_parallel_agents = 5
        harness_hooks = false
        [agents]
        codex_no_daemon = true
        check_updates = false
        update_before_resume = "always"
        [usage.claude]
        enabled = false
        poll = false
        statusline = false
        [usage.codex]
        enabled = false
        [usage.copilot]
        enabled = false
        "#,
    )
    .expect("parse");
    assert_eq!(warnings, vec![]);
    let unix = config.core_settings(CoreOs::Unix);
    assert_eq!(
        unix,
        Settings {
            shell: "/bin/fish".to_owned(),
            shell_integration: false,
            scrollback: Scrollback {
                lines: 100,
                max_bytes: 4096
            },
            resume: ResumeSettings {
                enabled: false,
                max_parallel_agents: 5,
                harness_hooks: false
            },
            agents: AgentSettings {
                codex_no_daemon: AutoBool::Fixed(true),
                check_updates: false,
                update_before_resume: Some(UpdateBeforeResume::Always)
            },
            usage: UsageSwitches {
                claude: ClaudeUsage {
                    enabled: false,
                    poll: false,
                    statusline: false
                },
                codex: ProviderUsage { enabled: false },
                copilot: ProviderUsage { enabled: false },
            },
        }
    );
    let windows = config.core_settings(CoreOs::Windows);
    assert_eq!(windows.shell, r"C:\pwsh.exe");
    assert_eq!(
        Settings {
            shell: unix.shell.clone(),
            ..windows
        },
        unix,
        "only the shell depends on the OS"
    );

    let (off, _) = parse("[agents]\ncodex_no_daemon = false\n").expect("parse");
    assert_eq!(
        off.core_settings(CoreOs::Unix).agents.codex_no_daemon,
        AutoBool::Fixed(false)
    );
    for (word, want) in [
        ("ask", UpdateBeforeResume::Ask),
        ("always", UpdateBeforeResume::Always),
        ("never", UpdateBeforeResume::Never),
    ] {
        let (config, _) = parse(&format!("[agents]\nupdate_before_resume = \"{word}\"\n")).expect("parse");
        let agents = config.core_settings(CoreOs::Unix).agents;
        assert_eq!(agents.update_before_resume, Some(want));
    }
    // Only `[usage.claude]` switched: the other providers stay on.
    let (claude, _) = parse("[usage.claude]\npoll = false\n").expect("parse");
    let usage = claude.core_settings(CoreOs::Unix).usage;
    assert_eq!(
        (usage.claude.enabled, usage.claude.poll, usage.claude.statusline),
        (true, false, true)
    );
    assert!(usage.codex.enabled && usage.copilot.enabled);
}

// ---------------------------------------------------------------------------------------------------------------
// `[environments] hidden` (AC-RAIL-22)

#[test]
fn hidden_environments_and_docker_desktop() {
    let mut c = Config::default();
    assert!(!c.environments.is_hidden("native"));
    assert!(!c.environments.is_hidden("wsl:Ubuntu"));
    assert!(!c.environments.is_hidden("wsl:Arch"));
    assert!(c.environments.is_hidden("wsl:docker-desktop"));
    assert!(c.environments.is_hidden("wsl:docker-desktop-data"));
    // Only distro ids: a non-WSL id that merely starts the same way is not special.
    assert!(!c.environments.is_hidden("docker-desktop"));
    assert!(!c.environments.is_hidden("native-docker-desktop"));

    c.environments.hidden = vec!["wsl:Arch".to_owned(), "native".to_owned()];
    assert!(c.environments.is_hidden("wsl:Arch"));
    assert!(c.environments.is_hidden("native"));
    assert!(!c.environments.is_hidden("wsl:Ubuntu"));
    assert!(c.environments.is_hidden("wsl:arch"), "distro names ignore case");
    assert!(c.environments.is_hidden("wsl:Docker-Desktop"));
    assert!(!c.environments.is_hidden("wsl:my-docker-desktop"));
    assert!(!c.environments.is_hidden("wsl:"));
}
