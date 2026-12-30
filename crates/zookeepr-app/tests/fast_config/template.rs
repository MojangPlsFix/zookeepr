//! The template and the defaults: the template parses to the defaults, documents every setting, and the sections
//! are the top-level keys.

use zookeepr_app::vm::config::{CodexNoDaemon, Config, Section, TEMPLATE, UpdateFirst, keys};
use zookeepr_app::vm::metrics::TerminalFont;
use zookeepr_app::vm::sounds::Moment;

use super::parse;

/// Dotted paths of every non-table value, skipping what the user names himself: `[keys]` and `[[programs]]`.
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
            _ if path == "programs" => {}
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

/// Every key has the values it takes: a new one without an entry is accepted whatever it holds, and is no setting of
/// the page.
#[test]
fn every_key_has_its_entry() {
    let mut in_defaults = Vec::new();
    let defaults = toml::Table::try_from(Config::default()).expect("serialise defaults");
    leaves(&defaults, "", &mut in_defaults);
    in_defaults.sort();
    let mut listed: Vec<&str> = keys::SETTINGS.iter().map(|s| s.path).collect();
    listed.sort();
    assert_eq!(listed, in_defaults);
    for setting in keys::SETTINGS {
        let value = setting
            .path
            .split('.')
            .fold(toml::Value::Table(defaults.clone()), |value, name| value[name].clone());
        assert_eq!(setting.kind.wrong(Some(&value)), None, "{}'s default", setting.path);
    }
}

#[test]
fn template_has_every_section_header_and_comments_the_settings() {
    for s in Section::ALL {
        // A list has no header without an entry: an example stands for it.
        let header = match s {
            Section::Programs => "# [[programs]]".to_owned(),
            Section::Variables => "# [variables]".to_owned(),
            Section::ProjectVariables | Section::WorktreeVariables => {
                let begin = format!("# [{}.\"", s.name());
                assert!(TEMPLATE.lines().any(|l| l.starts_with(&begin)), "{begin}");
                continue;
            }
            _ => format!("[{}]", s.name()),
        };
        assert!(TEMPLATE.lines().any(|l| l == header), "missing [{}]", s.name());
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
    assert!(!c.app.start_at_login && c.app.check_updates);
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
    assert!(c.servers.is_empty() && c.programs.is_empty());
    assert!(c.resume.enabled);
    assert_eq!(c.resume.max_parallel_agents, 2);
    assert!(c.resume.harness_hooks);
    assert_eq!(c.agents.codex_no_daemon, CodexNoDaemon::Auto);
    assert!(c.agents.check_updates);
    assert_eq!(c.agents.update_before_resume, UpdateFirst::Ask);
    assert!(
        c.notify.show == zookeepr_app::vm::config::Show::Zookeepr
            && c.notify.asks
            && c.notify.done
            && c.notify.failed
            && c.notify.commands
    );
    // The user chose the three.
    let sounds = Moment::ALL.map(|moment| c.notify.sound_for(moment));
    assert_eq!(sounds, ["owl", "zookeepers-keys", "turtle"]);
    assert_eq!(c.notify.sound_volume, 100);
    assert!(!c.usage.show_remaining);
    assert!(c.usage.claude.enabled && c.usage.claude.poll && c.usage.claude.statusline);
    assert!(c.usage.codex.enabled && c.usage.copilot.enabled);
    assert!(!c.ui.reduce_motion);
    assert_eq!(c.files.editor, "");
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
    assert_eq!(Section::ALL.len(), 18);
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
