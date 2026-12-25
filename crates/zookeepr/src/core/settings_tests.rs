//! Unit tests of the pushed settings and display facts: change detection (an unchanged push is not written),
//! the `core.json` keys and their read-back with unreadable values skipped (AC-PROTO-41, AC-PROTO-42 and
//! AC-PERSIST-23 decision parts).

use serde_json::json;
use zookeepr_proto::msg::{AutoBool, Rgb, Scrollback};

use super::*;

fn settings(lines: u32) -> Settings {
    Settings {
        scrollback: Scrollback {
            lines,
            ..Scrollback::default()
        },
        ..Settings::default()
    }
}

fn display(bg: [u8; 3]) -> Display {
    Display {
        fg: Rgb([0xd0, 0xd0, 0xd0]),
        bg: Rgb(bg),
        cursor: Rgb([0xd0, 0xd0, 0xd0]),
        palette: Vec::new(),
        cell: [8, 15],
        grid: [130, 48],
    }
}

#[test]
fn only_a_changed_push_counts() {
    let mut prefs = Prefs::default();
    assert!(prefs.apply(Push::Settings(Box::new(settings(1000)))));
    assert!(!prefs.apply(Push::Settings(Box::new(settings(1000)))));
    assert!(prefs.apply(Push::Settings(Box::new(settings(2000)))));
    assert_eq!(prefs.effective_settings().scrollback.lines, 2000);

    assert!(prefs.apply(Push::Display(Box::new(display([0, 0, 0])))));
    assert!(!prefs.apply(Push::Display(Box::new(display([0, 0, 0])))));
    assert!(prefs.apply(Push::Display(Box::new(display([1, 1, 1])))));
    assert_eq!(prefs.display.as_ref().map(|d| d.bg), Some(Rgb([1, 1, 1])));
    assert_eq!(prefs.settings.as_ref().map(|s| s.scrollback.lines), Some(2000));
}

/// AC-SSH-89: the settings follow the user from one computer to the other; an app that pushed only one kind, or none, leaves
/// the rest as it is.
#[test]
fn another_apps_pushes_replace_only_what_it_pushed() {
    let mut in_force = Prefs {
        settings: Some(settings(1000)),
        display: Some(display([0, 0, 0])),
    };
    assert!(!in_force.adopt(Prefs::default()));
    assert!(!in_force.adopt(in_force.clone()));
    let laptop = Prefs {
        settings: Some(settings(2000)),
        display: None,
    };
    assert!(in_force.adopt(laptop.clone()));
    assert_eq!(
        (&in_force.settings, in_force.display.is_some()),
        (&laptop.settings, true)
    );
    let both = Prefs {
        settings: Some(settings(3000)),
        display: Some(display([1, 1, 1])),
    };
    assert!(in_force.adopt(both.clone()));
    assert_eq!(in_force, both);
}

/// AC-SSH-89: with the user at no app, only who set what is in force changes it, each kind by itself.
#[test]
fn a_push_of_an_app_nobody_is_at_only_revises_its_own() {
    let lines = |n| Push::Settings(Box::new(settings(n)));
    let colours = |n| Push::Display(Box::new(display([n; 3])));
    let of = |n| Prefs {
        settings: Some(settings(n)),
        display: Some(display([1; 3])),
    };
    let mut in_force = Prefs::default();
    assert!(in_force.revise(&Prefs::default(), lines(1000)) && in_force.revise(&Prefs::default(), colours(1)));
    assert_eq!(in_force, of(1000));
    assert!(!in_force.revise(&Prefs::default(), lines(2000)) && !in_force.revise(&Prefs::default(), colours(2)));
    assert!(!in_force.revise(&of(2000), lines(3000)));
    assert_eq!(in_force, of(1000));
    assert!(!in_force.revise(&of(1000), lines(1000)), "the same again");
    assert!(in_force.revise(&of(1000), lines(1500)) && in_force.revise(&of(1500), colours(3)));
    assert_eq!(in_force.display, Some(display([3; 3])));
}

#[test]
fn defaults_apply_before_the_first_push() {
    let prefs = Prefs::default();
    assert_eq!(prefs.effective_settings(), Settings::default());
    assert_eq!(prefs.effective_settings().scrollback.lines, 10_000);
}

#[test]
fn store_writes_only_pushed_keys_and_reads_back() {
    let mut rest = Map::new();
    rest.insert("other".to_owned(), json!(1));
    Prefs::default().store(&mut rest).expect("store");
    assert_eq!(rest.keys().collect::<Vec<_>>(), ["other"]);

    let mut prefs = Prefs::default();
    prefs.apply(Push::Display(Box::new(display([0, 0, 0]))));
    prefs.store(&mut rest).expect("store");
    assert_eq!(rest[DISPLAY_KEY]["bg"], "#000000");
    assert!(!rest.contains_key(SETTINGS_KEY));

    prefs.apply(Push::Settings(Box::new(settings(1000))));
    prefs.store(&mut rest).expect("store");
    assert_eq!(rest[SETTINGS_KEY]["scrollback"]["lines"], 1000);
    assert_eq!(rest["other"], 1);

    let (back, warnings) = Prefs::from_record(&rest);
    assert_eq!((back, warnings), (prefs, Vec::new()));
}

/// A newer build's word for a switch reads as `auto` and stays on disk through this build's writes, until a push
/// sets the switch to something this build can say.
#[test]
fn a_newer_builds_switch_word_is_written_back_as_it_is() {
    let mut rest = Map::new();
    rest.insert(
        SETTINGS_KEY.to_owned(),
        json!({"agents":{"codex_no_daemon":"sometimes"}}),
    );
    let (mut prefs, warnings) = Prefs::from_record(&rest);
    assert_eq!(
        (prefs.effective_settings(), warnings),
        (Settings::default(), Vec::new())
    );
    let stored = |prefs: &Prefs, rest: &mut Map<String, Value>| {
        prefs.store(rest).expect("store");
        rest[SETTINGS_KEY]["agents"]["codex_no_daemon"].clone()
    };

    prefs.apply(Push::Display(Box::new(display([0, 0, 0]))));
    assert_eq!(stored(&prefs, &mut rest), "sometimes", "a display push");
    prefs.apply(Push::Settings(Box::new(settings(1000))));
    assert_eq!(stored(&prefs, &mut rest), "sometimes", "settings that say auto");
    assert_eq!(rest[SETTINGS_KEY]["scrollback"]["lines"], 1000);

    let mut off = settings(1000);
    off.agents.codex_no_daemon = AutoBool::Fixed(false);
    prefs.apply(Push::Settings(Box::new(off)));
    assert_eq!(stored(&prefs, &mut rest), false);
    prefs.apply(Push::Settings(Box::new(settings(1000))));
    assert_eq!(stored(&prefs, &mut rest), "auto", "a known value goes back to auto");
}

/// Whatever a newer build added to the stored settings and display, at any depth, stays through this build's writes;
/// what a push changes is still changed.
#[test]
fn a_newer_builds_nested_keys_survive_every_rewrite() {
    let mut rest = Map::new();
    Prefs {
        settings: Some(settings(1000)),
        display: Some(display([0, 0, 0])),
    }
    .store(&mut rest)
    .expect("store");
    let added = [
        (SETTINGS_KEY, "", "theme"),
        (SETTINGS_KEY, "/agents", "claude_mode"),
        (SETTINGS_KEY, "/usage/claude", "budget"),
        (DISPLAY_KEY, "", "font"),
    ];
    for (key, at, name) in added {
        let object = rest[key].pointer_mut(at).and_then(Value::as_object_mut).expect(at);
        object.insert(name.to_owned(), json!({"new": [name]}));
    }
    let (mut prefs, warnings) = Prefs::from_record(&rest);
    assert_eq!(warnings, Vec::<String>::new());
    let mut polled = settings(2000);
    polled.usage.claude.poll = !polled.usage.claude.poll;
    for push in [
        Push::Display(Box::new(display([1, 1, 1]))),
        Push::Settings(Box::new(polled.clone())),
    ] {
        assert!(prefs.apply(push));
        prefs.store(&mut rest).expect("store");
        for (key, at, name) in added {
            assert_eq!(
                rest[key].pointer(&format!("{at}/{name}")),
                Some(&json!({"new": [name]})),
                "{at}/{name}"
            );
        }
    }
    let (back, _) = Prefs::from_record(&rest);
    assert_eq!((back.settings, back.display), (Some(polled), Some(display([1, 1, 1]))));
}

/// Settings this build cannot read at all are replaced field by field by the next push, which they then read back.
#[test]
fn a_push_over_unreadable_settings_reads_back() {
    let mut rest = Map::new();
    rest.insert(
        SETTINGS_KEY.to_owned(),
        json!({"scrollback":{"lines":"lots","added":1},"shell":"auto"}),
    );
    let (mut prefs, _) = Prefs::from_record(&rest);
    prefs.apply(Push::Settings(Box::default()));
    prefs.store(&mut rest).expect("store");
    assert_eq!(rest[SETTINGS_KEY]["scrollback"]["added"], 1);
    assert_eq!(Prefs::from_record(&rest).0.settings, Some(Settings::default()));
}

#[test]
fn unreadable_keys_are_skipped_with_a_warning() {
    let mut rest = Map::new();
    rest.insert(SETTINGS_KEY.to_owned(), json!({"scrollback":{"lines":"lots"}}));
    rest.insert(
        DISPLAY_KEY.to_owned(),
        json!({"fg":"#d0d0d0","bg":"#000000","cursor":"#d0d0d0",
                                               "cell":[8,15],"grid":[130,48]}),
    );
    let (prefs, warnings) = Prefs::from_record(&rest);
    assert_eq!(prefs.settings, None);
    assert_eq!(prefs.display, Some(display([0, 0, 0])));
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("core.json settings"), "{warnings:?}");

    let (empty, none) = Prefs::from_record(&Map::new());
    assert_eq!((empty, none), (Prefs::default(), Vec::new()));
}

#[test]
fn configured_shell_is_none_for_auto_and_empty() {
    let with = |shell: &str| Settings {
        shell: shell.to_owned(),
        ..Settings::default()
    };
    assert_eq!(configured_shell(&Settings::default()), None);
    assert_eq!(configured_shell(&with("")), None);
    assert_eq!(
        configured_shell(&with("/bin/fish")),
        Some(std::path::Path::new("/bin/fish"))
    );
    assert_eq!(configured_shell(&with("autox")), Some(std::path::Path::new("autox")));
}

#[test]
fn new_terminals_take_the_apps_valid_grid_and_cell() {
    const NONE: (Option<u16>, Option<u16>) = (None, None);
    const D: (u16, u16) = DEFAULT_GRID;
    assert_eq!(DEFAULT_GRID, (80, 24));
    assert_eq!(new_grid(NONE, None, D), (80, 24));
    assert_eq!(new_grid(NONE, Some(&display([0; 3])), D), (130, 48));
    let mut bad = display([0; 3]);
    bad.grid = [0, 48];
    assert_eq!(new_grid(NONE, Some(&bad), D), DEFAULT_GRID);
    bad.grid = [130, 0];
    assert_eq!(new_grid(NONE, Some(&bad), D), DEFAULT_GRID);
    // The size `terminal.new` asks for wins when valid; half of one, or an invalid one, falls back.
    assert_eq!(new_grid((Some(122), Some(41)), Some(&display([0; 3])), D), (122, 41));
    assert_eq!(new_grid((Some(122), Some(41)), None, D), (122, 41));
    assert_eq!(new_grid((Some(122), None), Some(&display([0; 3])), D), (130, 48));
    assert_eq!(new_grid((None, Some(41)), None, D), DEFAULT_GRID);
    assert_eq!(new_grid((Some(0), Some(41)), Some(&display([0; 3])), D), (130, 48));
    assert_eq!(new_grid((Some(122), Some(0)), None, D), DEFAULT_GRID);
    // M3.A10: an agent spawned headless takes the app's last grid, else 120×32.
    assert_eq!(AGENT_GRID, (120, 32));
    assert_eq!(new_grid(NONE, None, AGENT_GRID), (120, 32));
    assert_eq!(new_grid(NONE, Some(&display([0; 3])), AGENT_GRID), (130, 48));
    assert_eq!(new_grid(NONE, Some(&bad), AGENT_GRID), AGENT_GRID);
    assert_eq!(cell_px(None), (0, 0));
    assert_eq!(cell_px(Some(&display([0; 3]))), (8, 15));
}
