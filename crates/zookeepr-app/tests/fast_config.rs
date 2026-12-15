//! `vm/config.rs` (M1.U20, D52): template, defaults, unknown keys, round-trips, reload decisions, paths.
//! AC-PROTO-46 (reload on focus, injected stamps and fake FS), AC-STATE-26 (reload applies `[keys]` and
//! `[environments] hidden`; an unparsable file keeps the previous settings), AC-RAIL-22 (`hidden` semantics).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use zookeepr_app::vm::config::{
    Applied, CodexNoDaemon, Config, ConfigDiff, ConfigError, ConfigFs, ConfigLoader, ConfigPaths, CoreOs, LineHeight,
    Reload, Section, StdFs, TEMPLATE, Trigger, Warning, parse, should_reload,
};
use zookeepr_app::vm::metrics::TerminalFont;
use zookeepr_proto::msg::{
    AgentSettings, AutoBool, ClaudeUsage, ProviderUsage, ResumeSettings, Scrollback, Settings, UsageSwitches,
};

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
    fn text(&self, path: &Path) -> Option<String> {
        self.0.borrow().files.get(path).map(|(_, t)| t.clone())
    }
}

impl ConfigFs for FakeFs {
    fn mtime(&self, path: &Path) -> io::Result<Option<SystemTime>> {
        let st = self.0.borrow();
        if st.mtime_error {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "stat denied"));
        }
        Ok(st.files.get(path).map(|(m, _)| *m))
    }
    fn read(&self, path: &Path) -> io::Result<Option<String>> {
        let mut st = self.0.borrow_mut();
        st.reads += 1;
        if st.read_error {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "read denied"));
        }
        Ok(st.files.get(path).map(|(_, t)| t.clone()))
    }
    fn create_new(&self, path: &Path, contents: &str) -> io::Result<()> {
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
}

fn paths() -> ConfigPaths {
    ConfigPaths::new(Path::new("/h/config"), Path::new("/h/state"))
}

fn file() -> PathBuf {
    PathBuf::from("/h/config/config.toml")
}

fn started(fs: &FakeFs) -> (ConfigLoader<FakeFs>, Reload) {
    ConfigLoader::start(fs.clone(), paths())
}

fn applied(r: Reload) -> Applied {
    match r {
        Reload::Applied(a) => a,
        other => panic!("expected Applied, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Template and defaults

/// Dotted paths of every non-table value, skipping the free-form `[keys]` table.
fn leaves(table: &toml::Table, prefix: &str, out: &mut Vec<String>) {
    for (k, v) in table {
        let path = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match v {
            toml::Value::Table(t) if path != "keys" => leaves(t, &path, out),
            toml::Value::Table(_) => {}
            _ => out.push(path),
        }
    }
}

/// Setting lines are `#key = value`; prose comments are `# text`.
fn uncomment(template: &str) -> String {
    template
        .lines()
        .map(|l| match l.strip_prefix('#') {
            Some(rest) if rest.chars().next().is_some_and(|c| !c.is_whitespace()) => rest,
            _ => l,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn template_parses_to_defaults() {
    let (config, warnings) = parse(TEMPLATE).expect("template parses");
    assert_eq!(config, Config::default());
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn template_with_every_setting_uncommented_is_the_defaults_and_covers_every_key() {
    let live = uncomment(TEMPLATE);
    let (config, warnings) = parse(&live).expect("uncommented template parses");
    assert_eq!(config, Config::default());
    assert!(warnings.is_empty(), "{warnings:?}");

    let mut in_template = Vec::new();
    leaves(&live.parse::<toml::Table>().expect("table"), "", &mut in_template);
    let mut in_defaults = Vec::new();
    leaves(
        &toml::Table::try_from(Config::default()).expect("serialise defaults"),
        "",
        &mut in_defaults,
    );
    in_template.sort();
    in_defaults.sort();
    assert_eq!(in_template, in_defaults);
}

#[test]
fn template_has_every_section_header_and_comments_the_settings() {
    for s in Section::ALL {
        assert!(
            TEMPLATE.lines().any(|l| l == format!("[{}]", s.name())),
            "missing [{}]",
            s.name()
        );
    }
    // As written the file sets nothing: a future default change reaches users who never edited it.
    let table: toml::Table = TEMPLATE.parse().expect("table");
    let mut set = Vec::new();
    leaves(&table, "", &mut set);
    assert!(set.is_empty(), "{set:?}");
}

#[test]
fn defaults_match_plan_sketch() {
    let c = Config::default();
    assert!(c.app.start_at_login);
    assert_eq!(
        (
            c.terminal.font_size,
            c.terminal.scrollback_lines,
            c.terminal.scrollback_max_bytes
        ),
        (13, 10_000, 8_388_608)
    );
    assert_eq!(f64::from(c.terminal.line_height), 1.0);
    assert_eq!(c.terminal_font(), TerminalFont::DEFAULT);
    assert_eq!((c.shell.windows.as_str(), c.shell.unix.as_str()), ("auto", "auto"));
    assert!(c.shell_integration.enabled);
    assert!(c.environments.hidden.is_empty());
    assert!(c.resume.enabled);
    assert_eq!(c.resume.max_parallel_agents, 2);
    assert_eq!(c.agents.codex_no_daemon, CodexNoDaemon::Auto);
    assert!(c.notify.os_toasts);
    assert!(!c.usage.show_remaining);
    assert!(c.usage.claude.enabled && c.usage.claude.poll && c.usage.claude.statusline);
    assert!(c.usage.codex.enabled && c.usage.copilot.enabled);
    assert!(!c.ui.reduce_motion);
    assert!(c.keys.is_empty());
    assert_eq!(c.log.level, "info");
}

#[test]
fn section_names_are_exactly_the_top_level_keys() {
    let mut names: Vec<&str> = Section::ALL.iter().map(|s| s.name()).collect();
    let mut keys: Vec<String> = toml::Table::try_from(Config::default())
        .expect("serialise")
        .keys()
        .cloned()
        .collect();
    names.sort();
    keys.sort();
    assert_eq!(names, keys);
    assert_eq!(Section::ALL.len(), 12);
}

#[test]
fn empty_and_partial_files_default_missing_keys() {
    assert_eq!(parse("").expect("empty").0, Config::default());
    let (c, w) = parse("[terminal]\nfont_size = 15\n[usage.claude]\npoll = false\n").expect("partial");
    assert!(w.is_empty());
    let mut want = Config::default();
    want.terminal.font_size = 15;
    want.usage.claude.poll = false;
    assert_eq!(c, want);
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
        (Section::Resume, |c| c.resume.enabled = false),
        (Section::Resume, |c| c.resume.max_parallel_agents = 7),
        (Section::Agents, |c| c.agents.codex_no_daemon = CodexNoDaemon::On),
        (Section::Agents, |c| c.agents.codex_no_daemon = CodexNoDaemon::Off),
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
    let err = parse("[agents]\ncodex_no_daemon = \"maybe\"\n").expect_err("bad word");
    assert!(matches!(&err, ConfigError::Parse(m) if m.contains("maybe")), "{err:?}");
    assert!(matches!(
        parse("[agents]\ncodex_no_daemon = 3\n"),
        Err(ConfigError::Parse(_))
    ));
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
    let (config, warnings) = parse(text).expect("parses");
    let mut want = Config::default();
    want.terminal.font_size = 16;
    want.usage.show_remaining = true;
    want.usage.claude.poll = false;
    want.log.level = "warn".to_owned();
    assert_eq!(config, want);

    let mut paths: Vec<String> = warnings
        .iter()
        .map(|w| match w {
            Warning::UnknownKey(p) => p.clone(),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        [
            "mystery",
            "terminal.font_family",
            "top_level",
            "usage.claude.bogus",
            "usage.gemini"
        ]
    );
    assert_eq!(
        Warning::UnknownKey("a.b".to_owned()).to_string(),
        "config.toml: unknown key `a.b` ignored"
    );
}

#[test]
fn keys_table_is_free_form_and_never_warns() {
    let (c, w) = parse("[keys]\n\"tab.new\" = \"Ctrl+Shift+Y\"\n\"anything.at.all\" = \"none\"\n").expect("parses");
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(c.keys.len(), 2);
    assert_eq!(c.keys["tab.new"], "Ctrl+Shift+Y");
}

/// `[terminal] font_size` and `line_height` (user decision 2026-12-14) become the cell metrics' font; an integer
/// line height is accepted, any finite value is kept as written (the metrics clamp it), and a non-finite one is a
/// type error that keeps the previous settings.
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
        assert!(
            matches!(
                parse(&format!("[terminal]\nline_height = {bad}\n")),
                Err(ConfigError::Parse(_))
            ),
            "{bad}"
        );
    }
    assert!(LineHeight::try_from(f64::NAN).is_err());
    assert_eq!(LineHeight::default(), LineHeight::DEFAULT);
    assert_eq!(LineHeight::DEFAULT.get(), 1.0);
}

#[test]
fn syntax_and_type_errors_are_errors_not_panics() {
    assert!(matches!(parse("[terminal\n"), Err(ConfigError::Parse(_))));
    assert!(matches!(
        parse("[terminal]\nfont_size = \"big\"\n"),
        Err(ConfigError::Parse(_))
    ));
    assert!(matches!(parse("[keys]\n\"tab.new\" = 3\n"), Err(ConfigError::Parse(_))));
    let msg = parse("[terminal\n").expect_err("syntax").to_string();
    assert!(msg.starts_with("config.toml: "), "{msg}");
    assert!(ConfigError::Io("denied".to_owned()).to_string().contains("denied"));
}

// ---------------------------------------------------------------------------------------------------------------
// Reload decisions

#[test]
fn should_reload_truth_table() {
    let (a, b) = (Some(at(1)), Some(at(2)));
    assert!(!should_reload(Trigger::Focus, a, a));
    assert!(should_reload(Trigger::Focus, a, b));
    assert!(should_reload(Trigger::Focus, None, a));
    assert!(should_reload(Trigger::Focus, a, None));
    assert!(!should_reload(Trigger::Focus, None, None));
    assert!(should_reload(Trigger::Action, a, a));
    assert!(should_reload(Trigger::Action, None, None));
    assert!(should_reload(Trigger::Action, a, b));
}

#[test]
fn reload_on_focus_when_mtime_changes() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "[ui]\nreduce_motion = true\n");
    let (mut loader, first) = started(&fs);
    assert!(applied(first).diff.contains(Section::Ui));
    assert!(loader.config().ui.reduce_motion);
    let reads = fs.reads();

    // Unchanged mtime: nothing is read and nothing is reported (so nothing is pushed).
    assert_eq!(loader.on_focus(), Reload::Skipped);
    assert_eq!(loader.on_focus(), Reload::Skipped);
    assert_eq!(fs.reads(), reads);

    // Changed mtime: one read, one Applied (the single core.settings push).
    fs.put(
        &file(),
        11,
        "[ui]\nreduce_motion = false\n[notify]\nos_toasts = false\n",
    );
    let a = applied(loader.on_focus());
    assert_eq!(fs.reads(), reads + 1);
    assert_eq!(a.diff.changed, vec![Section::Notify, Section::Ui]);
    assert!(!loader.config().ui.reduce_motion && !loader.config().notify.os_toasts);

    // And the new mtime is now the baseline.
    assert_eq!(loader.on_focus(), Reload::Skipped);
    assert_eq!(fs.reads(), reads + 1);
}

#[test]
fn an_older_mtime_also_counts_as_changed() {
    let fs = FakeFs::default();
    fs.put(&file(), 50, "[ui]\nreduce_motion = true\n");
    let (mut loader, _) = started(&fs);
    fs.put(&file(), 20, "");
    assert!(matches!(loader.on_focus(), Reload::Applied(_)));
    assert!(!loader.config().ui.reduce_motion);
}

#[test]
fn reload_action_reads_regardless_of_mtime() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "");
    let (mut loader, _) = started(&fs);
    let reads = fs.reads();
    let a = applied(loader.reload());
    assert_eq!(fs.reads(), reads + 1);
    assert!(a.diff.is_empty());
    assert!(a.warnings.is_empty());

    // Same mtime, new contents (a coarse-mtime FS): the explicit action still picks it up.
    fs.put(&file(), 10, "[log]\nlevel = \"debug\"\n");
    assert_eq!(loader.on_focus(), Reload::Skipped);
    assert_eq!(applied(loader.reload()).diff.changed, vec![Section::Log]);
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
    let a = applied(loader.on_focus());
    assert_eq!(a.diff.changed, vec![Section::Environments, Section::Keys]);
    assert_eq!(
        loader.config().keys.get("tab.new").map(String::as_str),
        Some("Ctrl+Shift+Y")
    );
    assert!(loader.config().environments.is_hidden("wsl:Arch"));

    // Focus again with the file unchanged: no reload.
    assert_eq!(loader.on_focus(), Reload::Skipped);

    // Rewritten with `hidden = []`, then the palette action.
    fs.put(
        &file(),
        12,
        "[environments]\nhidden = []\n[keys]\n\"tab.new\" = \"Ctrl+Shift+Y\"\n",
    );
    let a = applied(loader.reload());
    assert_eq!(a.diff.changed, vec![Section::Environments]);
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
    assert!(matches!(loader.on_focus(), Reload::Failed(ConfigError::Parse(_))));
    assert_eq!(loader.config().terminal.font_size, 15);
    assert_eq!(fs.reads(), reads + 1);

    // Same broken file, focus again: not re-read, not re-reported.
    assert_eq!(loader.on_focus(), Reload::Skipped);
    assert_eq!(fs.reads(), reads + 1);

    // The explicit action does re-read it and fails again, settings still in force.
    assert!(matches!(loader.reload(), Reload::Failed(ConfigError::Parse(_))));
    assert_eq!(loader.config().terminal.font_size, 15);

    // A type error is also a failure.
    fs.put(&file(), 12, "[terminal]\nfont_size = \"x\"\n");
    assert!(matches!(loader.on_focus(), Reload::Failed(ConfigError::Parse(_))));
    assert_eq!(loader.config().terminal.font_size, 15);

    // Fixed: applied against the settings that stayed in force.
    fs.put(&file(), 13, "[terminal]\nfont_size = 15\n[log]\nlevel = \"warn\"\n");
    assert_eq!(applied(loader.on_focus()).diff.changed, vec![Section::Log]);
}

#[test]
fn reload_warnings_are_returned_with_the_applied_settings() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "");
    let (mut loader, _) = started(&fs);
    fs.put(&file(), 11, "[ui]\nreduce_motion = true\nglitter = 1\n");
    let a = applied(loader.on_focus());
    assert_eq!(a.warnings, vec![Warning::UnknownKey("ui.glitter".to_owned())]);
    assert!(loader.config().ui.reduce_motion);
}

#[test]
fn deleted_file_means_defaults_and_is_not_recreated_by_reload() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "[ui]\nreduce_motion = true\n");
    let (mut loader, _) = started(&fs);
    let creates = fs.creates();
    fs.remove(&file());
    let a = applied(loader.on_focus());
    assert_eq!(a.diff.changed, vec![Section::Ui]);
    assert_eq!(*loader.config(), Config::default());
    assert_eq!(
        fs.creates(),
        creates,
        "the file is never rewritten behind the user's back"
    );
    assert_eq!(fs.text(&file()), None);
    assert_eq!(loader.on_focus(), Reload::Skipped);
}

#[test]
fn stat_and_read_failures_keep_the_previous_settings() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "[ui]\nreduce_motion = true\n");
    let (mut loader, _) = started(&fs);

    fs.0.borrow_mut().mtime_error = true;
    assert!(matches!(loader.on_focus(), Reload::Failed(ConfigError::Io(m)) if m.contains("stat denied")));
    assert!(matches!(loader.reload(), Reload::Failed(ConfigError::Io(_))));
    assert!(loader.config().ui.reduce_motion);
    fs.0.borrow_mut().mtime_error = false;

    fs.put(&file(), 11, "[ui]\nreduce_motion = false\n");
    fs.0.borrow_mut().read_error = true;
    assert!(matches!(loader.on_focus(), Reload::Failed(ConfigError::Io(m)) if m.contains("read denied")));
    assert!(loader.config().ui.reduce_motion);

    // A failed read does not consume the change: the next focus retries.
    fs.0.borrow_mut().read_error = false;
    assert!(matches!(loader.on_focus(), Reload::Applied(_)));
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
    let a = applied(first);
    assert!(a.diff.is_empty() && a.warnings.is_empty());
    assert_eq!(*loader.config(), Config::default());

    // The template's own mtime is the baseline; later runs and reloads never write again.
    assert_eq!(loader.on_focus(), Reload::Skipped);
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
    assert_eq!(applied(first).diff.changed, vec![Section::Log]);
    assert_eq!(loader.config().log.level, "trace");
}

#[test]
fn unwritable_template_is_a_warning_and_defaults_stay_in_force() {
    let fs = FakeFs::default();
    fs.0.borrow_mut().create_error = true;
    let (loader, first) = started(&fs);
    let a = applied(first);
    assert_eq!(a.warnings.len(), 1);
    assert!(
        matches!(&a.warnings[0], Warning::TemplateNotWritten(m) if m.contains("read-only")),
        "{:?}",
        a.warnings
    );
    assert!(
        a.warnings[0]
            .to_string()
            .contains("could not write the default template")
    );
    assert_eq!(*loader.config(), Config::default());
}

#[test]
fn broken_file_at_startup_leaves_defaults_and_reports_failure() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "oops = = =");
    let (mut loader, first) = started(&fs);
    assert!(matches!(first, Reload::Failed(ConfigError::Parse(_))));
    assert_eq!(*loader.config(), Config::default());
    assert_eq!(loader.on_focus(), Reload::Skipped);
}

#[test]
fn startup_io_failure_is_reported_and_retried_on_focus() {
    let fs = FakeFs::default();
    fs.put(&file(), 10, "[ui]\nreduce_motion = true\n");
    fs.0.borrow_mut().read_error = true;
    let (mut loader, first) = started(&fs);
    assert!(matches!(first, Reload::Failed(ConfigError::Io(_))));
    assert_eq!(*loader.config(), Config::default());
    fs.0.borrow_mut().read_error = false;
    assert!(matches!(loader.on_focus(), Reload::Applied(_)));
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
    assert!(matches!(loader.open_config_path(), Err(ConfigError::Io(m)) if m.contains("read-only")));
}

#[test]
fn paths_resolve_from_the_layout_directories() {
    let p = ConfigPaths::new(Path::new("/h/config"), Path::new("/h/state"));
    assert_eq!(p.file(), Path::new("/h/config/config.toml"));
    assert_eq!(p.logs_dir(), Path::new("/h/state"));
    let (loader, _) = started(&FakeFs::default());
    assert_eq!(loader.logs_dir(), Path::new("/h/state"));
    assert_eq!(loader.paths(), &p);
}

/// The app keeps one loader over a boxed disk: the box forwards the template write, the read and the stamp.
#[test]
fn boxed_fs_forwards_to_the_disk() {
    let fs = FakeFs::default();
    let (mut loader, first) = ConfigLoader::start(Box::new(fs.clone()) as Box<dyn ConfigFs>, paths());
    assert!(matches!(first, Reload::Applied(_)));
    assert_eq!(
        (fs.creates(), fs.text(&file()).as_deref()),
        (1, Some(TEMPLATE)),
        "template written"
    );
    assert_eq!(
        loader.on_focus(),
        Reload::Skipped,
        "the box reports the template's stamp"
    );
    fs.put(&file(), 9, "[log]\nlevel = \"debug\"\n");
    assert_eq!(applied(loader.on_focus()).diff.changed, vec![Section::Log]);
    assert_eq!(loader.config().log.level, "debug");
}

// ---------------------------------------------------------------------------------------------------------------
// `core.settings` from the config (AC-PROTO-41)

/// The daemon-relevant keys reach `core.settings`: defaults equal the wire defaults, each key maps to its field,
/// and `[shell]` follows the core's OS.
#[test]
fn core_settings_follow_config() {
    for os in [CoreOs::Windows, CoreOs::Unix] {
        assert_eq!(Config::default().core_settings(os), Settings::default());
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
        [agents]
        codex_no_daemon = true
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
                max_parallel_agents: 5
            },
            agents: AgentSettings {
                codex_no_daemon: AutoBool::Fixed(true)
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
    assert!(!c.environments.is_hidden("wsl:arch"), "ids are case-sensitive");
}

// ---------------------------------------------------------------------------------------------------------------
// StdFs

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("zookeepr-config-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn std_fs_reads_stats_and_creates_without_overwriting() {
    let dir = temp_dir("stdfs");
    let path = dir.join("nested").join("config.toml");

    assert_eq!(StdFs.mtime(&path).expect("stat missing"), None);
    assert_eq!(StdFs.read(&path).expect("read missing"), None);

    StdFs
        .create_new(&path, "[ui]\nreduce_motion = true\n")
        .expect("create with parents");
    assert!(StdFs.mtime(&path).expect("stat").is_some());
    assert_eq!(
        StdFs.read(&path).expect("read").as_deref(),
        Some("[ui]\nreduce_motion = true\n")
    );

    let err = StdFs.create_new(&path, "other").expect_err("exists");
    assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(
        StdFs.read(&path).expect("read").as_deref(),
        Some("[ui]\nreduce_motion = true\n")
    );

    // A directory where a file is expected is an error, not "missing".
    assert!(StdFs.read(&dir).is_err());
    // So is a path below a regular file (ENOTDIR is not NotFound).
    #[cfg(unix)]
    {
        let below = path.join("x");
        assert!(StdFs.mtime(&below).is_err());
        assert!(StdFs.read(&below).is_err());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn loader_over_the_real_fs_writes_and_reloads() {
    let dir = temp_dir("loader");
    let paths = ConfigPaths::new(&dir.join("config"), &dir.join("state"));
    let (mut loader, first) = ConfigLoader::start(StdFs, paths.clone());
    assert!(matches!(first, Reload::Applied(_)));
    assert_eq!(
        std::fs::read_to_string(paths.file()).expect("template written"),
        TEMPLATE
    );
    assert_eq!(loader.on_focus(), Reload::Skipped);

    std::fs::write(paths.file(), "[log]\nlevel = \"debug\"\n").expect("edit");
    assert_eq!(applied(loader.reload()).diff.changed, vec![Section::Log]);
    let _ = std::fs::remove_dir_all(&dir);
}
