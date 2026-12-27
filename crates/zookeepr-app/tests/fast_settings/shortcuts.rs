//! The shortcuts on the settings page (AC-CONFIG-12, AC-CONFIG-20): their groups, how they read, and what is refused.

use super::*;

#[test]
fn shortcuts_show_their_chords_and_what_was_the_default() {
    let page =
        page("[keys]\n\"tab.new\" = \"Ctrl+Shift+Y\"\n\"tab.close\" = \"none\"\n\"edit.paste\" = \"Ctrl+Shift+V\"\n");
    let of = |action: &str| {
        let row = row(&page, &format!("keys.{action}"));
        (
            labels(row).join("|"),
            row.about.clone().unwrap_or_default(),
            row.reset.is_some(),
        )
    };
    let is = |label: &str, about: &str, reset| (label.to_owned(), about.to_owned(), reset);
    assert_eq!(
        of("tab.new"),
        is("Ctrl+Shift+Y|Remove shortcut", "Default: Ctrl+Shift+T.", true)
    );
    assert_eq!(of("tab.close"), is("None", "Default: Ctrl+Shift+W.", true));
    assert_eq!(
        of("edit.paste"),
        is("Ctrl+Shift+V|Remove shortcut", "Default: Ctrl+Shift+V, Ctrl+V.", true)
    );
    assert_eq!(of("project.add"), is("None", "", false));
    assert_eq!(of("zoom.in"), is("Ctrl+=, Ctrl++|Remove shortcut", "", false));
    let new_tab = row(&page, "keys.tab.new");
    assert_eq!(new_tab.title, "New tab");
    assert_eq!(new_tab.cells[0].name, "New tab: Ctrl+Shift+Y");
    assert_eq!(new_tab.cells[0].act, Some(Act::Record("tab.new")));
    assert_eq!(new_tab.cells[1].act, set("keys.tab.new", "none"));
    assert_eq!(new_tab.cells[1].name, "Remove shortcut of New tab");
    assert_eq!(row(&page, "keys.tab.close").cells[0].name, "Close tab: no shortcut");
}

/// AC-CONFIG-20: every action has its place in one group, which exists on the page; what the user added comes last.
#[test]
fn every_action_is_in_one_group() {
    let listed: Vec<&str> = GROUPS.iter().flat_map(|(_, ids)| ids.iter().copied()).collect();
    let known: BTreeSet<&str> = zookeepr_app::ui::actions::ids().collect();
    assert_eq!(listed.iter().copied().collect::<BTreeSet<_>>(), known);
    assert_eq!(listed.len(), known.len(), "none twice");

    let actions = [
        ("program.lazygit", "New lazygit tab"),
        ("zoom.in", "Zoom in"),
        ("tab.close", "Close tab"),
        ("tab.new", "New tab…"),
    ];
    assert_eq!(
        grouped(&actions),
        [
            ("Tabs", "tab.new", "New tab…"),
            ("Tabs", "tab.close", "Close tab"),
            ("Terminal", "zoom.in", "Zoom in"),
            (PROGRAMS, "program.lazygit", "New lazygit tab"),
        ]
    );
    let mut shown = Shown::new(page(""), None);
    shown.search("projects and groups");
    assert_eq!(in_view(&shown), ["keys.project.add"]);
}

/// Ctrl+Shift with a digit or a symbol as US keys and German ones arrive.
fn layout() -> KeyLayout {
    KeyLayout::new([
        ('1', Chord::ctrl(Key::Char('!'))),
        ('0', Chord::ctrl(Key::Char('='))),
        ('-', Chord::ctrl(Key::Char('_'))),
    ])
}

fn chord(text: &str) -> Chord {
    Chord::parse(text).expect(text)
}

#[test]
fn a_pressed_chord_is_checked_before_it_is_saved() {
    let mut keys = BTreeMap::from([("project.add".to_owned(), "Ctrl+Shift+Y".to_owned())]);
    let layout = layout();
    let press = |keys: &BTreeMap<String, String>, action: &str, arrived: &str| {
        let shortcuts = Shortcuts {
            keys,
            layout: &layout,
            actions: &ACTIONS,
        };
        shortcuts.pressed(action, chord(arrived))
    };
    let ok = |text: &str| Ok(Some(text.to_owned()));
    assert_eq!(press(&keys, "tab.new", "Ctrl+Shift+J"), ok("Ctrl+Shift+J"));
    // Its own already.
    assert_eq!(press(&keys, "project.add", "Ctrl+Shift+Y"), Ok(None));
    // One of its two chords: that one alone from now on.
    assert_eq!(press(&keys, "edit.paste", "Ctrl+V"), ok("Ctrl+V"));

    for refused in ["Alt+F", "Ctrl+J", "Enter", "Ctrl+_"] {
        let error = press(&keys, "tab.new", refused).expect_err(refused);
        assert!(
            error.ends_with("cannot be a shortcut: only Ctrl+Shift with a key, Ctrl+Tab and the zoom keys can"),
            "{error}"
        );
    }
    assert!(press(&keys, "tab.new", "Ctrl+_").is_err_and(|e| e.starts_with("Ctrl+Shift+- ")));

    // Another action's default, its own setting, and the zoom key a German Ctrl+Shift+0 is.
    for (arrived, error) in [
        (
            "Ctrl+Shift+W",
            "Ctrl+Shift+W is the shortcut of Close tab. Press another one, or remove that one first",
        ),
        (
            "Ctrl+Shift+Y",
            "Ctrl+Shift+Y is the shortcut of Add project. Press another one, or remove that one first",
        ),
        // The key as it is written, not as the layout types it.
        (
            "Ctrl+!",
            "Ctrl+Shift+1 is the shortcut of tab.new_shell. Press another one, or remove that one first",
        ),
        (
            "Ctrl+=",
            "Ctrl+= is the shortcut of Zoom in. Press another one, or remove that one first",
        ),
    ] {
        assert_eq!(press(&keys, "tab.new", arrived), Err(error.to_owned()));
    }
    keys.insert("tab.close".to_owned(), "none".to_owned());
    assert_eq!(press(&keys, "tab.new", "Ctrl+Shift+W"), ok("Ctrl+Shift+W"));
}

/// Back to a default that another action has taken meanwhile.
#[test]
fn a_reset_that_would_clash_is_refused() {
    let keys = BTreeMap::from([
        ("tab.new".to_owned(), "Ctrl+Shift+J".to_owned()),
        ("tab.close".to_owned(), "Ctrl+Shift+T".to_owned()),
    ]);
    let layout = KeyLayout::default();
    let shortcuts = Shortcuts {
        keys: &keys,
        layout: &layout,
        actions: &ACTIONS,
    };
    assert_eq!(
        shortcuts.reset_clash("tab.new").as_deref(),
        Some("Its default is now the shortcut of Close tab. Change that one first")
    );
    assert_eq!(shortcuts.reset_clash("tab.close"), None);
    assert!(DEFAULT_KEYS.iter().any(|(id, _)| *id == "tab.new"));
}
