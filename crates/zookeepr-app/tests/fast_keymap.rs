//! `vm/keymap.rs` against ui-spec.toml (M1.U19): AC-KEY-01 (defaults equal `[keys]`), AC-KEY-02 (global rules),
//! AC-KEY-04 (rebinding and `"none"` through a parsed config.toml), AC-PAL-07 (chord labels follow `[keys]`).

use std::collections::BTreeMap;

use zookeepr_app::vm::{
    config,
    keymap::{Chord, DEFAULT_KEYS, Focus, Key, KeyLayout, Keymap, Route, dispatch},
    palette::{Mode, Palette, PaletteItem},
};

fn spec() -> toml::Table {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/ui/ui-spec.toml");
    toml::from_str(&std::fs::read_to_string(path).expect("read ui-spec.toml")).expect("parse ui-spec.toml")
}

fn keys_table(spec: &toml::Table) -> &toml::Table {
    spec.get("keys").and_then(toml::Value::as_table).expect("[keys]")
}

fn c(text: &str) -> Chord {
    Chord::parse(text).unwrap_or_else(|| panic!("chord {text}"))
}

/// The README names every default shortcut in its key table and its action in the list of ids, so neither falls behind.
#[test]
fn the_readme_names_every_default_key_and_its_action() {
    let readme = include_str!("../../../README.md");
    let part = |from: &str, to: &str| {
        let (_, rest) = readme.split_once(from).expect(from);
        rest.split_once(to).expect(to).0
    };
    let table = part("## Keyboard", "Without a mouse");
    let ids = part("The ids of the keys above are", "the palette actions without a key");
    for (id, chords) in DEFAULT_KEYS.iter().filter(|(_, chords)| !chords.is_empty()) {
        assert!(ids.contains(&format!("`{id}`")), "the README's list of ids lacks {id}");
        // The new tabs share one row, which gives their digits as a range.
        for chord in chords.iter().filter(|_| !id.starts_with("tab.new_")) {
            // A row with several keys of one kind writes what they share once.
            let key = chord.strip_prefix("Ctrl+Shift+").unwrap_or(chord);
            let named = [chord, &key].iter().any(|text| table.contains(&format!("`{text}`")));
            assert!(named, "the README's key table lacks {chord} ({id})");
        }
    }
}

#[test]
fn ac_key_01_defaults_equal_spec_keys() {
    let spec = spec();
    // An action's chords: one string, a list of strings, or "none" (no chord).
    let flat: BTreeMap<String, Vec<String>> = keys_table(&spec)
        .iter()
        .filter_map(|(k, v)| {
            let chords = match v {
                toml::Value::String(s) if s == "none" => Vec::new(),
                toml::Value::String(s) => vec![s.clone()],
                toml::Value::Array(a) => a.iter().filter_map(|c| c.as_str().map(String::from)).collect(),
                _ => return None,
            };
            Some((k.clone(), chords))
        })
        .collect();
    let ours: BTreeMap<String, Vec<String>> = DEFAULT_KEYS
        .iter()
        .map(|(id, chords)| (id.to_string(), chords.iter().map(|c| c.to_string()).collect()))
        .collect();
    assert_eq!(ours, flat);
    // The keymap built from the defaults binds exactly those chords; the palette shows the first.
    let map = Keymap::defaults();
    let mut bound = 0;
    for (id, chords) in &flat {
        assert_eq!(map.chord_for(id), chords.first().and_then(|c| Chord::parse(c)), "{id}");
        for chord in chords {
            assert_eq!(map.action_for(c(chord)), Some(id.as_str()), "{id} {chord}");
            bound += 1;
        }
    }
    assert_eq!(map.bindings().count(), bound);
}

/// Quick launch (user decision 2026-12-14, AC-TABS-25) from the digit row on US and French AZERTY layouts: GPUI
/// reports `Ctrl+Shift+1` … `Ctrl+Shift+5` as `Ctrl+!` … `Ctrl+%` on US (Shift dropped from the symbol) and as
/// `Ctrl+1` … `Ctrl+5` on French (the digits are the shifted characters there), as the platform mappers report.
#[test]
fn quick_launch_follows_the_digit_row_on_us_and_french() {
    let ids = [
        "tab.new_shell",
        "tab.new_claude",
        "tab.new_codex",
        "tab.new_omp",
        "tab.new_pi",
    ];
    let us = KeyLayout::new(
        ['1', '2', '3', '4', '5', '6']
            .into_iter()
            .zip("!@#$%^".chars())
            .map(|(digit, symbol)| (digit, Chord::ctrl(Key::Char(symbol)))),
    );
    let fr = KeyLayout::new(['1', '2', '3', '4', '5', '6'].map(|digit| (digit, Chord::ctrl(Key::Char(digit)))));
    for (layout, arrivals) in [(us, "!@#$%"), (fr, "12345")] {
        let (map, warnings) = Keymap::defaults().with_layout(layout);
        assert!(warnings.is_empty(), "{warnings:?}");
        for (symbol, id) in arrivals.chars().zip(ids) {
            let chord = Chord::ctrl(Key::Char(symbol));
            assert_eq!(map.action_for(chord), Some(id), "{chord}");
            assert_eq!(
                dispatch(&map, false, Focus::Terminal, chord),
                Route::Global(id),
                "{chord}"
            );
        }
        // The sixth key is unbound and stays the terminal's, and so does the chord as written.
        for free in ["Ctrl+^", "Ctrl+6", "Ctrl+Shift+1"] {
            assert_eq!(
                dispatch(&map, false, Focus::Terminal, c(free)),
                Route::Terminal,
                "{free}"
            );
        }
    }
}

/// `Ctrl+Shift+*` style patterns from `keys.rules`.
fn matches(pattern: &str, chord: Chord) -> bool {
    let label = chord.to_string();
    let key = label.rsplit('+').next().expect("rsplit yields at least one part");
    match pattern {
        "Ctrl+Shift+*" => label.starts_with("Ctrl+Shift+") && !chord.alt,
        "Ctrl+<letter>" => label == format!("Ctrl+{key}") && key.len() == 1 && key.chars().all(char::is_alphabetic),
        "Ctrl+<digit>" => label == format!("Ctrl+{key}") && key.len() == 1 && key.chars().all(|c| c.is_ascii_digit()),
        "Alt+<letter>" => chord.alt && key.len() == 1 && key.chars().all(char::is_alphabetic),
        "Alt+<digit>" => chord.alt && key.len() == 1 && key.chars().all(|c| c.is_ascii_digit()),
        "F1-F24" => key.starts_with('F') && key.len() > 1 && key[1..].parse::<u8>().is_ok(),
        exact => label == exact,
    }
}

#[test]
fn ac_key_02_defaults_follow_global_rules() {
    let spec = spec();
    let rules = keys_table(&spec)
        .get("rules")
        .and_then(toml::Value::as_table)
        .expect("[keys.rules]");
    let list = |name: &str| -> Vec<String> {
        rules[name]
            .as_array()
            .expect(name)
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect()
    };
    let (global, forbidden) = (list("global_patterns"), list("forbidden_global"));
    // The zoom chords, Ctrl+V and F11: global by the D29 exceptions, although `Ctrl+<digit>`, `Ctrl+<letter>` and `F1-F24`
    // forbid `Ctrl+0`, `Ctrl+V` and `F11`.
    let exceptions = list("global_exceptions");
    assert_eq!(exceptions, ["Ctrl+=", "Ctrl++", "Ctrl+-", "Ctrl+0", "Ctrl+V", "F11"]);
    let map = Keymap::defaults();
    assert!(map.bindings().count() > 0);
    for (chord, id) in map.bindings() {
        if exceptions.contains(&chord.to_string()) {
            assert!(
                id.starts_with("zoom.") || ["edit.paste", "window.full_screen"].contains(&id),
                "{id} {chord}"
            );
        } else {
            assert!(global.iter().any(|p| matches(p, chord)), "{id} {chord}");
            assert!(!forbidden.iter().any(|p| matches(p, chord)), "{id} {chord}");
        }
        assert!(chord.is_global());
    }
    for e in &exceptions {
        assert!(c(e).is_global(), "{e}");
    }
    // The vm rule agrees with the spec's forbidden list on representative chords.
    for f in [
        "Ctrl+P",
        "Ctrl+1",
        "Alt+F",
        "Alt+1",
        "Escape",
        "Shift+Tab",
        "F5",
        "Ctrl+Shift+-",
    ] {
        assert!(forbidden.iter().any(|p| matches(p, c(f))), "{f}");
        assert!(!c(f).is_global(), "{f}");
    }
    let order = list("dispatch_order");
    assert_eq!(order, ["palette", "global", "focused_list", "terminal"]);
}

#[test]
fn ac_key_04_rebind_and_none_from_config_toml() {
    // Pi on Linux owns Ctrl+Shift+P and Ctrl+Shift+O: rebinding under [keys] is the only fix (keys.rules.known_collisions).
    let text = "[keys]\n\"palette.open\" = \"Ctrl+Shift+Y\"\n\"session.goto\" = \"none\"\n";
    let read = config::check(text, &config::Config::default(), &[]).expect("config parses");
    assert!(read.problems.is_empty(), "{:?}", read.problems);
    let cfg = read.config;
    let (map, warnings) = Keymap::from_config(&cfg.keys, DEFAULT_KEYS.iter().map(|(id, _)| *id));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        dispatch(&map, false, Focus::Terminal, c("Ctrl+Shift+Y")),
        Route::Global("palette.open")
    );
    for freed in ["Ctrl+Shift+P", "Ctrl+Shift+O"] {
        assert_eq!(
            dispatch(&map, false, Focus::Terminal, c(freed)),
            Route::Terminal,
            "{freed}"
        );
    }
}

#[test]
fn ac_pal_07_chord_labels_follow_keys() {
    let mut keys = BTreeMap::new();
    keys.insert("worktree.create".to_string(), "Ctrl+Shift+Y".to_string());
    keys.insert("tab.new".to_string(), "none".to_string());
    let (map, _) = Keymap::from_config(&keys, []);
    let row = |id: &'static str| PaletteItem::new(id, id).chord(map.chord_for(id));
    let palette = Palette::open(
        Mode::Commands,
        vec![row("worktree.create"), row("tab.new"), row("tab.close")],
    );
    let labels: Vec<Option<String>> = palette.items().iter().map(|i| i.chord.map(|c| c.to_string())).collect();
    assert_eq!(labels, [Some("Ctrl+Shift+Y".into()), None, Some("Ctrl+Shift+W".into())]);
}
