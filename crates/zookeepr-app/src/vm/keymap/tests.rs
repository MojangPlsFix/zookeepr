use super::*;

fn keys(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

fn c(text: &str) -> Chord {
    Chord::parse(text).unwrap_or_else(|| panic!("chord {text}"))
}

#[test]
fn chord_parse_and_label_round_trip() {
    for text in [
        "Ctrl+Shift+P",
        "Ctrl+Tab",
        "Ctrl+Shift+Tab",
        "Ctrl+Shift+]",
        "Ctrl+Shift+[",
        "Alt+1",
        "Ctrl+Shift+-",
        "Ctrl+Shift+Up",
        "F5",
        "F24",
        "Escape",
        "Shift+Tab",
        "Ctrl+Shift+Alt+PageDown",
    ] {
        assert_eq!(c(text).to_string(), text);
    }
    assert_eq!(c("ctrl+shift+p"), c("Shift+Ctrl+P"));
    assert_eq!(c("Esc"), Chord::bare(Key::Escape));
    assert_eq!(c(" Ctrl+Shift+Y "), Chord::ctrl_shift(Key::Char('y')));
    assert_eq!(
        c("Ctrl++"),
        Chord {
            ctrl: true,
            ..Chord::bare(Key::Char('+'))
        }
    );
    // A key is neither whitespace (`Ctrl+ `, U+3000) nor a control char (U+0001), and `\t` is both.
    for bad in [
        "",
        "Ctrl+",
        "Hyper+P",
        "Ctrl+Ctrl+P",
        "F0",
        "F25",
        "F100",
        "Fx",
        "Ctrl+Shift+Bogus",
        "\t",
        "Ctrl+ ",
        "Ctrl+\u{3000}",
        "\u{1}",
    ] {
        assert_eq!(Chord::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn global_rule_is_d29() {
    for g in [
        "Ctrl+Shift+P",
        "Ctrl+Tab",
        "Ctrl+Shift+Tab",
        "Ctrl+Shift+]",
        "Ctrl+Shift+Up",
        "Ctrl+Shift+1",
        "Ctrl+V",
    ] {
        assert!(c(g).is_global(), "{g}");
    }
    for t in [
        "Ctrl+P",
        "Ctrl+C",
        "Ctrl+1",
        "Alt+F",
        "Alt+1",
        "Escape",
        "Shift+Tab",
        "F5",
        "Ctrl+Shift+-",
        "Ctrl+Alt+Tab",
        "Ctrl+Shift+Alt+P",
        "Shift+P",
        "Tab",
    ] {
        assert!(!c(t).is_global(), "{t}");
    }
}

#[test]
fn defaults_are_the_plan_table() {
    let map = Keymap::defaults();
    assert_eq!(map.action_for(c("Ctrl+Shift+P")), Some("palette.open"));
    assert_eq!(map.action_for(c("Ctrl+Tab")), Some("tab.next"));
    assert_eq!(map.action_for(c("Ctrl+Shift+Tab")), Some("tab.prev"));
    assert_eq!(map.chord_for("worktree.next"), Some(c("Ctrl+Shift+]")));
    assert_eq!(map.chord_for("project.add"), None);
    assert_eq!(map.action_for(c("Ctrl+Shift+1")), Some("tab.new_shell"));
    assert_eq!(map.action_for(c("Ctrl+Shift+5")), Some("tab.new_pi"));
    assert_eq!(map.action_for(c("Ctrl+Shift+F")), Some("edit.find"));
    assert_eq!(map.action_for(c("Ctrl+Shift+S")), Some("panel.search"));
    assert_eq!(map.action_for(c("Ctrl+Shift+G")), Some("files.toggle"));
    assert_eq!(map.action_for(c("Ctrl+Shift+R")), Some("tab.reopen"));
    assert_eq!(map.action_for(c("Ctrl+Shift+L")), Some("terminal.clear"));
    assert_eq!(map.action_for(c("Ctrl+Shift+J")), Some("agent.next_blocked"));
    assert_eq!(map.action_for(c("F11")), Some("window.full_screen"));
    assert_eq!(map.bindings().count(), 37);
    // Ctrl+V pastes beside Ctrl+Shift+V (D29 exception); the palette row shows Ctrl+Shift+V.
    assert_eq!(map.action_for(c("Ctrl+V")), Some("edit.paste"));
    assert_eq!(map.chord_for("edit.paste"), Some(c("Ctrl+Shift+V")));
    assert_eq!(Keymap::default(), map);
    for (chord, _) in map.bindings() {
        assert!(chord.is_global(), "{chord}");
    }
}

#[test]
fn zoom_chords_are_global_by_default() {
    let map = Keymap::defaults();
    for (chord, id) in [
        ("Ctrl+=", "zoom.in"),
        ("Ctrl++", "zoom.in"),
        ("Ctrl+-", "zoom.out"),
        ("Ctrl+0", "zoom.reset"),
    ] {
        assert!(c(chord).is_global(), "{chord}");
        for focus in [Focus::Terminal, Focus::List, Focus::Field] {
            assert_eq!(dispatch(&map, false, focus, c(chord)), Route::Global(id), "{chord}");
        }
    }
    // The palette row shows the first of zoom.in's two chords.
    assert_eq!(map.chord_for("zoom.in"), Some(c("Ctrl+=")));
    assert_eq!(map.chord_for("zoom.out"), Some(c("Ctrl+-")));
    assert_eq!(map.chord_for("zoom.reset"), Some(c("Ctrl+0")));
    // Only those exact chords: with Shift or Alt, or another digit, D29 still gives them to the terminal.
    for t in [
        "Ctrl+Shift+-",
        "Ctrl+_",
        "Ctrl+Alt+=",
        "Ctrl+Alt+0",
        "Ctrl+1",
        "Ctrl+9",
        "Alt+-",
        "Shift+=",
        "-",
        "=",
        "0",
    ] {
        assert!(!c(t).is_global(), "{t}");
        assert_eq!(dispatch(&map, false, Focus::Terminal, c(t)), Route::Terminal, "{t}");
    }
}

#[test]
fn zoom_chords_rebind_and_unbind() {
    // "none" gives Ctrl+- back to the terminal; a rebind moves both of zoom.in's chords.
    let (map, warnings) = Keymap::from_config(&keys(&[("zoom.out", "none"), ("zoom.in", "Ctrl+Shift+=")]), []);
    assert!(warnings.is_empty(), "{warnings:?}");
    for freed in ["Ctrl+-", "Ctrl+=", "Ctrl++"] {
        assert_eq!(
            dispatch(&map, false, Focus::Terminal, c(freed)),
            Route::Terminal,
            "{freed}"
        );
    }
    assert_eq!(
        dispatch(&map, false, Focus::Terminal, c("Ctrl+Shift+=")),
        Route::Global("zoom.in")
    );
    assert_eq!(map.chord_for("zoom.out"), None);
    assert_eq!(map.action_for(c("Ctrl+0")), Some("zoom.reset"));

    // A zoom chord is global for any action; the user binding wins.
    let (map, warnings) = Keymap::from_config(&keys(&[("tab.new", "Ctrl+0")]), []);
    assert_eq!(map.action_for(c("Ctrl+0")), Some("tab.new"));
    assert_eq!(map.chord_for("zoom.reset"), None);
    assert_eq!(
        warnings,
        vec![KeymapWarning::Conflict {
            chord: c("Ctrl+0"),
            kept: "tab.new",
            dropped: "zoom.reset"
        }]
    );
    // Losing one of two chords keeps the other.
    let (map, warnings) = Keymap::from_config(&keys(&[("tab.new", "Ctrl++")]), []);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(map.chord_for("zoom.in"), Some(c("Ctrl+=")));
    assert_eq!(map.action_for(c("Ctrl+=")), Some("zoom.in"));
    assert_eq!(map.action_for(c("Ctrl++")), Some("tab.new"));
    let (map, _) = Keymap::from_config(&keys(&[("tab.new", "Ctrl+=")]), []);
    assert_eq!(map.chord_for("zoom.in"), Some(c("Ctrl++")));
}

/// German, as the vendored platform mappers report it (Windows `§`, Linux `section` typing `§`).
fn german() -> KeyLayout {
    KeyLayout::new([
        ('1', c("Ctrl+!")),
        ('2', c("Ctrl+\"")),
        ('3', c("Ctrl+§")),
        ('4', c("Ctrl+$")),
        ('5', c("Ctrl+%")),
        ('0', c("Ctrl+=")),
        ('[', c("Ctrl+Ü")),
        (']', c("Ctrl+*")),
    ])
}

#[test]
fn positional_chords_arrive_as_the_layout_delivers_them() {
    let de = german();
    assert_eq!(de.arrival(c("Ctrl+Shift+3")), c("Ctrl+§"));
    assert_eq!(de.arrival(c("Ctrl+Shift+]")), c("Ctrl+*"));
    // Only `Ctrl+Shift+<key>` of a listed key moves; letters, named keys and other modifiers stay as written.
    for same in [
        "Ctrl+3",
        "Shift+3",
        "3",
        "Ctrl+Shift+Alt+3",
        "Ctrl+Alt+3",
        "Ctrl+Shift+9",
        "Ctrl+Shift+Z",
        "Ctrl+Shift+Up",
        "Ctrl+=",
    ] {
        assert_eq!(de.arrival(c(same)), c(same), "{same}");
    }
    assert_eq!(KeyLayout::default().arrival(c("Ctrl+Shift+1")), c("Ctrl+Shift+1"));
}

#[test]
fn german_layout_matches_quick_launch_zoom_and_letters() {
    let (map, warnings) = Keymap::defaults().with_layout(german());
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(map.layout(), &german());
    for (arrives, id) in [
        ("Ctrl+!", "tab.new_shell"),
        ("Ctrl+\"", "tab.new_claude"),
        ("Ctrl+§", "tab.new_codex"),
        ("Ctrl+$", "tab.new_omp"),
        ("Ctrl+%", "tab.new_pi"),
        ("Ctrl+Ü", "worktree.prev"),
        ("Ctrl+*", "worktree.next"),
        // Zoom by character: the `+` key, `Ctrl+Shift+0` (`=`), `-` and `0`.
        ("Ctrl++", "zoom.in"),
        ("Ctrl+=", "zoom.in"),
        ("Ctrl+-", "zoom.out"),
        ("Ctrl+0", "zoom.reset"),
        // Letters by character.
        ("Ctrl+Shift+W", "tab.close"),
    ] {
        assert_eq!(map.action_for(c(arrives)), Some(id), "{arrives}");
    }
    // The chords as written no longer match, and labels keep the US names.
    assert_eq!(map.action_for(c("Ctrl+Shift+1")), None);
    assert_eq!(map.action_for(c("Ctrl+Shift+]")), None);
    assert_eq!(map.chord_for("tab.new_codex"), Some(c("Ctrl+Shift+3")));
    assert_eq!(map.bindings().count(), Keymap::defaults().bindings().count());
    // A config reload keeps the layout.
    let (again, _) = Keymap::defaults().with_layout(map.layout().clone());
    assert_eq!(again, map);
}

/// The `Ü` key on Linux: the platform keeps no `ü` key name, so GPUI reports the US guess `{` (Shift dropped).
#[test]
fn german_linux_u_umlaut_key_is_worktree_prev() {
    let linux = KeyLayout::new([('[', c("Ctrl+{")), (']', c("Ctrl+*"))]);
    let (map, warnings) = Keymap::defaults().with_layout(linux);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(map.action_for(c("Ctrl+{")), Some("worktree.prev"));
    assert_eq!(map.action_for(c("Ctrl+Shift+[")), None);
    assert_eq!(map.chord_for("worktree.prev"), Some(c("Ctrl+Shift+[")));
}

#[test]
fn a_positional_chord_wins_the_arrival_it_shares() {
    // German `Ctrl+Shift+0` arrives as `Ctrl+=`, zoom in's chord: the positional binding keeps it.
    let (map, _) = Keymap::from_config(&keys(&[("tab.rename", "Ctrl+Shift+0")]), ["tab.rename"]);
    let (map, warnings) = map.with_layout(german());
    assert_eq!(map.action_for(c("Ctrl+=")), Some("tab.rename"));
    assert_eq!(map.action_for(c("Ctrl++")), Some("zoom.in"));
    assert_eq!(
        warnings,
        vec![KeymapWarning::Conflict {
            chord: c("Ctrl+="),
            kept: "tab.rename",
            dropped: "zoom.in"
        }]
    );
    // Two positional chords arriving alike: the first in chord order keeps it.
    let both = KeyLayout::new([('1', c("Ctrl+!")), ('2', c("Ctrl+!"))]);
    let (map, warnings) = Keymap::defaults().with_layout(both);
    assert_eq!(map.action_for(c("Ctrl+!")), Some("tab.new_shell"));
    assert_eq!(
        warnings,
        vec![KeymapWarning::Conflict {
            chord: c("Ctrl+Shift+2"),
            kept: "tab.new_shell",
            dropped: "tab.new_claude"
        }]
    );
}

#[test]
fn platform_key_names() {
    let k = |name, text| Key::from_platform(name, text);
    for (name, c) in [("add", '+'), ("subtract", '-'), ("multiply", '*'), ("divide", '/')] {
        assert_eq!(k(name, Some("x")), Some(Key::Char(c)), "{name}");
    }
    assert_eq!(k("p", Some("P")), Some(Key::Char('p')));
    assert_eq!(k("enter", None), Some(Key::Enter));
    // A keysym name types its character; without exactly one character it is no key.
    assert_eq!(k("section", Some("§")), Some(Key::Char('§')));
    assert_eq!(k("Section", Some("A")), Some(Key::Char('a')));
    assert_eq!(k("dead_acute", None), None);
    assert_eq!(k("dead_acute", Some("´´")), None);
    assert_eq!(k("dead_acute", Some("")), None);
    assert_eq!(k("ctrl_char", Some("\u{1}")), None);
}

#[test]
fn rebind_none_and_collisions() {
    let known = ["palette.open", "worktree.rename"];
    // Harness collision (Pi on Linux): move the palette off Ctrl+Shift+P, unbind Go to session.
    let (map, warnings) = Keymap::from_config(
        &keys(&[("palette.open", "Ctrl+Shift+K"), ("session.goto", "none")]),
        known,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(map.action_for(c("Ctrl+Shift+K")), Some("palette.open"));
    assert_eq!(map.action_for(c("Ctrl+Shift+P")), None);
    assert_eq!(map.action_for(c("Ctrl+Shift+O")), None);
    assert_eq!(map.chord_for("session.goto"), None);
    assert_eq!(
        dispatch(&map, false, Focus::Terminal, c("Ctrl+Shift+P")),
        Route::Terminal
    );

    // A palette-only action gains a chord; "NONE" is case-insensitive.
    let (map, warnings) = Keymap::from_config(
        &keys(&[("worktree.rename", "Ctrl+Shift+Y"), ("tab.new", " NONE ")]),
        known,
    );
    assert!(warnings.is_empty());
    assert_eq!(map.chord_for("worktree.rename"), Some(c("Ctrl+Shift+Y")));
    assert_eq!(map.chord_for("tab.new"), None);

    // A user binding takes a default chord; the displaced action is unbound and reported.
    let (map, warnings) = Keymap::from_config(&keys(&[("worktree.rename", "Ctrl+Shift+N")]), known);
    assert_eq!(map.action_for(c("Ctrl+Shift+N")), Some("worktree.rename"));
    assert_eq!(map.chord_for("worktree.create"), None);
    assert_eq!(
        warnings,
        vec![KeymapWarning::Conflict {
            chord: c("Ctrl+Shift+N"),
            kept: "worktree.rename",
            dropped: "worktree.create"
        }]
    );

    // An entry for find or the project filter wins over the other's default: the two swapped theirs (2026-12-24).
    for (id, chord, other) in [
        ("panel.search", "Ctrl+Shift+F", "edit.find"),
        ("edit.find", "Ctrl+Shift+S", "panel.search"),
    ] {
        let (map, warnings) = Keymap::from_config(&keys(&[(id, chord)]), known);
        assert_eq!(map.action_for(c(chord)), Some(id));
        assert_eq!((map.chord_for(id), map.chord_for(other)), (Some(c(chord)), None));
        let conflict = KeymapWarning::Conflict {
            chord: c(chord),
            kept: id,
            dropped: other,
        };
        assert_eq!(warnings, [conflict]);
        let both = keys(&[("panel.search", "Ctrl+Shift+F"), ("edit.find", "Ctrl+Shift+S")]);
        let (map, warnings) = Keymap::from_config(&both, known);
        assert_eq!(map.action_for(c(chord)), Some(id), "both as they were");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    // Bad entries are reported and leave the default in force.
    let (map, warnings) = Keymap::from_config(
        &keys(&[
            ("bogus.action", "Ctrl+Shift+Q"),
            ("tab.close", "Ctrl+W"),
            ("tab.new", "Ctrl+Shift+Nope"),
        ]),
        known,
    );
    assert_eq!(map, Keymap::defaults());
    assert_eq!(
        warnings,
        vec![
            KeymapWarning::UnknownAction("bogus.action".into()),
            KeymapWarning::NotGlobal {
                action: "tab.close".into(),
                chord: c("Ctrl+W")
            },
            KeymapWarning::BadChord {
                action: "tab.new".into(),
                value: "Ctrl+Shift+Nope".into()
            },
        ]
    );
}

#[test]
fn dispatch_order() {
    let map = Keymap::defaults();
    let up = Chord::bare(Key::Up);
    // Palette first for its four keys, in any focus.
    for focus in [Focus::Terminal, Focus::List, Focus::Field] {
        assert_eq!(dispatch(&map, true, focus, up), Route::Palette(PaletteKey::Up));
        assert_eq!(dispatch(&map, true, focus, c("Down")), Route::Palette(PaletteKey::Down));
        assert_eq!(
            dispatch(&map, true, focus, c("Enter")),
            Route::Palette(PaletteKey::Enter)
        );
        assert_eq!(
            dispatch(&map, true, focus, c("Escape")),
            Route::Palette(PaletteKey::Escape)
        );
        assert_eq!(
            dispatch(&map, true, focus, c("Ctrl+Shift+N")),
            Route::Global("worktree.create")
        );
        assert_eq!(dispatch(&map, true, focus, c("W")), Route::PaletteQuery);
        assert_eq!(dispatch(&map, true, focus, c("Shift+Up")), Route::PaletteQuery);
        assert_eq!(
            dispatch(&map, false, focus, c("Ctrl+Shift+P")),
            Route::Global("palette.open")
        );
    }
    // Then the focused list.
    let list = |k: &str| dispatch(&map, false, Focus::List, c(k));
    assert_eq!(list("Up"), Route::List(ListKey::Up));
    assert_eq!(list("Down"), Route::List(ListKey::Down));
    assert_eq!(list("Left"), Route::List(ListKey::Left));
    assert_eq!(list("Right"), Route::List(ListKey::Right));
    assert_eq!(list("Enter"), Route::List(ListKey::Activate));
    assert_eq!(list("Escape"), Route::List(ListKey::Leave));
    assert_eq!(list("["), Route::List(ListKey::EnvPrev));
    assert_eq!(list("]"), Route::List(ListKey::EnvNext));
    assert_eq!(list("Delete"), Route::List(ListKey::Remove));
    assert_eq!(list("Ctrl+Shift+Up"), Route::List(ListKey::ReorderUp));
    assert_eq!(list("Ctrl+Shift+Down"), Route::List(ListKey::ReorderDown));
    assert_eq!(list("Shift+Up"), Route::Ignore);
    assert_eq!(list("Ctrl+Up"), Route::Ignore);
    assert_eq!(list("Ctrl+Shift+Left"), Route::Ignore);
    assert_eq!(list("X"), Route::Ignore);
    assert_eq!(dispatch(&map, false, Focus::Field, c("X")), Route::Field);
    // Then the terminal: AC-KEY-03 chords trigger no app action.
    for k in [
        "Ctrl+C",
        "Ctrl+P",
        "Alt+1",
        "Alt+F",
        "Escape",
        "Shift+Tab",
        "F5",
        "Ctrl+Shift+-",
        "Up",
    ] {
        assert_eq!(dispatch(&map, false, Focus::Terminal, c(k)), Route::Terminal, "{k}");
    }
}
