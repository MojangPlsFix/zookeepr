//! What an agent may change, how it writes it and how it reads it (AC-CLI-53, AC-CLI-54).

use std::collections::BTreeMap;

use super::*;
use crate::vm::keymap::KeyLayout;

const ACTIONS: [(&str, &str); 3] = [
    ("tab.new", "New tab…"),
    ("tab.close", "Close tab"),
    ("program.lazygit", "New lazygit tab"),
];

fn with<R>(config: &Config, ask: impl FnOnce(&Settings<'_>) -> R) -> R {
    let layout = KeyLayout::default();
    ask(&Settings {
        config,
        is_set: &|path| path == "terminal.font_size",
        problems: &[Problem {
            line: Some(3),
            key: Some("log.level".into()),
            what: "log.level must be a word".into(),
            instead: "Using \"info\"".into(),
        }],
        shortcuts: &Shortcuts {
            keys: &config.keys,
            layout: &layout,
            actions: &ACTIONS,
        },
    })
}

/// A new key needs a decision: whoever adds one to [`SETTINGS`] says here whose it is, and until then it is the user's.
#[test]
fn every_setting_has_its_class() {
    for setting in SETTINGS {
        let classes = RIGHTS.iter().filter(|(path, _)| *path == setting.path).count();
        assert_eq!(classes, 1, "{} has no class in RIGHTS", setting.path);
    }
    assert_eq!(RIGHTS.len(), SETTINGS.len());
    assert!(matches!(right("zz.future"), Right::User(_)));
}

/// What an agent may change is listed here once more: a key does not become one by a slip in the table.
#[test]
fn an_agent_changes_looks_and_amounts_alone() {
    let config = Config::default();
    let rows = with(&config, |s| s.list(None)).unwrap();
    assert_eq!(rows.len(), SETTINGS.len());
    let open: Vec<&str> = rows.iter().filter(|r| r.changeable).map(|r| r.key.as_str()).collect();
    assert_eq!(
        open,
        [
            "terminal.font_size",
            "terminal.line_height",
            "terminal.scrollback_lines",
            "terminal.scrollback_max_bytes",
            "terminal.copy_on_select",
            "terminal.closed_tabs",
            "terminal.closed_tab_days",
            "shell_integration.enabled",
            "resume.max_parallel_agents",
            "notify.os_toasts",
            "notify.asks",
            "notify.done",
            "notify.failed",
            "notify.commands",
            "notify.sound",
            "notify.sound_asks",
            "notify.sound_done",
            "notify.sound_failed",
            "notify.sound_volume",
            "usage.show_remaining",
            "ui.reduce_motion",
            "log.level",
        ]
    );
    with(&config, |s| {
        for row in &rows {
            assert_eq!(may_change(&row.key, s.shortcuts).is_ok(), row.changeable, "{}", row.key);
            assert_eq!(row.instead.is_none(), row.changeable, "{}", row.key);
        }
        let refused = |path| may_change(path, s.shortcuts).unwrap_err();
        let shell = refused("shell.unix");
        assert_eq!(shell.code, ErrorCode::NeedsUser);
        assert!(shell.message.contains("“Shell on Linux” is the user's"), "{shell:?}");
        assert!(shell.hint.unwrap().contains("under Terminal"));
        let hidden = refused("environments.hidden");
        assert_eq!(hidden.code, ErrorCode::BadRequest);
        assert!(hidden.hint.unwrap().contains("zookeepr env hide"));
        // A shortcut is an agent's, but not one that starts a program of the user's.
        assert!(may_change("keys.tab.new", s.shortcuts).is_ok());
        let program = refused("keys.program.lazygit");
        assert_eq!(program.code, ErrorCode::NeedsUser);
        assert!(program.hint.unwrap().contains("under Keyboard shortcuts"));
        for (path, hint) in [
            ("programs", "--program"),
            ("servers.box.destination", "zookeepr env"),
            ("environments.native.name", "zookeepr env"),
            ("terminal.colour", "config list"),
            ("keys.tab.none", "config list keys"),
        ] {
            let none = refused(path);
            assert_eq!(none.code, ErrorCode::BadRequest, "{path}");
            assert!(none.hint.as_ref().unwrap().contains(hint), "{path}: {none:?}");
        }
    });
}

#[test]
fn a_setting_is_listed_with_its_value_and_what_it_takes() {
    let mut config = Config::default();
    config.terminal.font_size = 15;
    config.keys = BTreeMap::from([("tab.close".into(), "none".into())]);
    with(&config, |s| {
        let font = s.get("terminal.font_size").unwrap();
        assert_eq!(
            (font.value, font.default, font.set, font.allowed),
            (json!(15), json!(13), true, json!({"min": 6, "max": 96}))
        );
        assert_eq!(font.title, "Font size");
        assert_eq!(font.problem, None);
        let level = s.get("log.level").unwrap();
        assert_eq!(level.allowed, json!(["error", "warn", "info", "debug", "trace"]));
        assert!(level.problem.is_some() && !level.set);
        assert_eq!(s.get("ui.reduce_motion").unwrap().allowed, json!([true, false]));
        assert_eq!(
            s.get("terminal.line_height").unwrap().allowed,
            json!({"min": 0.8, "max": 2.0})
        );
        let sounds = s.get("notify.sound_asks").unwrap();
        assert_eq!(
            (&sounds.value, sounds.allowed.as_array().map(Vec::len)),
            (&json!("owl"), Some(17))
        );
        let lines = s.get("terminal.scrollback_lines").unwrap();
        assert!(lines.about.ends_with("Applies to new terminals."), "{}", lines.about);

        let keys: Vec<ConfigRow> = s.list(Some("keys")).unwrap();
        let read = |row: &ConfigRow| (row.key.clone(), row.value.clone(), row.default.clone());
        assert_eq!(
            keys.iter().map(read).collect::<Vec<_>>(),
            [
                ("keys.tab.new".into(), json!("Ctrl+Shift+T"), json!("Ctrl+Shift+T")),
                ("keys.tab.close".into(), json!("none"), json!("Ctrl+Shift+W")),
                ("keys.program.lazygit".into(), json!("none"), json!("none")),
            ]
        );
        let shell = s.list(Some("shell")).unwrap();
        assert_eq!(
            shell.iter().map(|r| &r.key).collect::<Vec<_>>(),
            ["shell.windows", "shell.unix"]
        );
        let none = s.list(Some("zz")).unwrap_err();
        assert!(none.hint.unwrap().contains("app, terminal, shell,"));
    });
}

#[test]
fn a_value_is_written_as_in_the_file_or_without_quotes() {
    let config = Config::default();
    with(&config, |s| {
        let read = |path: &str, text: &str| value(path, text, s.shortcuts);
        for (path, text, want) in [
            ("terminal.font_size", " 15 ", Value::Integer(15)),
            ("terminal.line_height", "1.2", Value::Float(1.2)),
            ("terminal.line_height", "2", Value::Float(2.0)),
            ("ui.reduce_motion", "true", Value::Boolean(true)),
            ("log.level", "debug", Value::String("debug".into())),
            ("log.level", "\"debug\"", Value::String("debug".into())),
            ("notify.sound_done", "penguin", Value::String("penguin".into())),
            ("notify.sound_done", "none", Value::String("none".into())),
            ("keys.tab.new", "ctrl+shift+y", Value::String("Ctrl+Shift+Y".into())),
            ("keys.tab.new", "None", Value::String("none".into())),
        ] {
            assert_eq!(read(path, text), Ok(want), "{path} {text}");
        }
        for (path, text, why) in [
            ("terminal.font_size", "5", "terminal.font_size must be from 6 to 96"),
            ("terminal.font_size", "big", "must be a number"),
            ("terminal.font_size", "15\nother = 1", "must be a number"),
            ("terminal.line_height", "2.1", "must be from 0.8 to 2"),
            ("terminal.line_height", "nan", "must be a number"),
            ("ui.reduce_motion", "yes", "must be true or false"),
            ("log.level", "loud", "must be \"error\", \"warn\""),
            ("notify.sound_done", "moo", "must be the name of a sound"),
            (
                "notify.sound_done",
                r"\\elsewhere\x\ding.wav",
                "is the user's to choose",
            ),
            ("notify.sound_done", "/home/zk/ding.wav", "is the user's to choose"),
            ("notify.sound_volume", "101", "must be from 0 to 100"),
            ("keys.tab.new", "Y", "only Ctrl+Shift"),
            ("keys.tab.new", "hello", "Ctrl+Shift+Y"),
            ("keys.tab.new", "Ctrl+Shift+W", "the shortcut of Close tab"),
        ] {
            let said = read(path, text).unwrap_err();
            assert!(said.contains(why), "{path} {text}: {said}");
        }
    });
}

#[test]
fn the_user_reads_what_was_changed_and_what_it_was() {
    let config = Config::default();
    with(&config, |s| {
        let words = |path| words(path, &config, s.shortcuts);
        assert_eq!(words("terminal.font_size"), "13 px");
        assert_eq!(words("notify.os_toasts"), "On");
        assert_eq!(words("keys.tab.new"), "Ctrl+Shift+T");
        let told = |path, new| changed("W", path, (&words(path), new), s.shortcuts);
        assert_eq!(
            told("terminal.font_size", "15 px"),
            "W changed the setting “Font size” from 13 px to 15 px."
        );
        assert_eq!(
            told("keys.tab.new", "none"),
            "W changed the shortcut of “New tab” from Ctrl+Shift+T to none."
        );
    });
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let ours = [setting_changed, shortcut_changed].map(|said| said("{who}", "{title}", "{old}", "{new}"));
    assert_eq!(spec["copy"]["agent_settings"], Value::from(ours.to_vec()));
}
