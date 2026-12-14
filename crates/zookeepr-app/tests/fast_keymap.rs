//! `vm/keymap.rs` against ui-spec.toml (M1.U19): AC-KEY-01 (defaults equal `[keys]`), AC-KEY-02 (global rules),
//! AC-KEY-04 (rebinding and `"none"` through a parsed config.toml), AC-PAL-07 (chord labels follow `[keys]`).

use std::collections::BTreeMap;

use zookeepr_app::vm::{
    config,
    keymap::{Chord, DEFAULT_KEYS, Focus, Keymap, Route, dispatch},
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

#[test]
fn ac_key_01_defaults_equal_spec_keys() {
    let spec = spec();
    let flat: BTreeMap<String, String> = keys_table(&spec)
        .iter()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
        .collect();
    let ours: BTreeMap<String, String> = DEFAULT_KEYS
        .iter()
        .map(|(id, chord)| (id.to_string(), chord.unwrap_or("none").to_string()))
        .collect();
    assert_eq!(ours, flat);
    // The keymap built from the defaults binds exactly the chorded entries.
    let map = Keymap::defaults();
    for (id, value) in &flat {
        assert_eq!(map.chord_for(id), Chord::parse(value), "{id}");
    }
}

/// `Ctrl+Shift+*` style patterns from `keys.rules`.
fn matches(pattern: &str, chord: Chord) -> bool {
    let label = chord.to_string();
    let key = label.rsplit('+').next().unwrap_or_default();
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
    let map = Keymap::defaults();
    assert!(map.bindings().count() > 0);
    for (chord, id) in map.bindings() {
        assert!(global.iter().any(|p| matches(p, chord)), "{id} {chord}");
        assert!(!forbidden.iter().any(|p| matches(p, chord)), "{id} {chord}");
        assert!(chord.is_global());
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
    let (cfg, warnings) = config::parse(text).expect("config parses");
    assert!(warnings.is_empty(), "{warnings:?}");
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
    let row = |id: &'static str| PaletteItem {
        id,
        title: id.into(),
        chord: map.chord_for(id),
    };
    let palette = Palette::open(
        Mode::Commands,
        vec![row("worktree.create"), row("tab.new"), row("tab.close")],
    );
    let labels: Vec<Option<String>> = palette.items().iter().map(|i| i.chord.map(|c| c.to_string())).collect();
    assert_eq!(labels, [Some("Ctrl+Shift+Y".into()), None, Some("Ctrl+Shift+W".into())]);
}
