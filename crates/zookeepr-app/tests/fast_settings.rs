//! `vm/settings.rs`: the settings page (AC-CONFIG-07, AC-CONFIG-10 to 12): every key has its place, how values read
//! and are typed, what a control asks for, where the keys move the focus, and the shortcuts.

use std::collections::{BTreeMap, BTreeSet};

use toml::Value;
use zookeepr_app::vm::config::{Config, Edit, Environments, Unparsable, check, keys::SETTINGS};
use zookeepr_app::vm::keymap::{Chord, DEFAULT_KEYS, Key, KeyLayout, Keymap};
use zookeepr_app::vm::settings::catalog::SECTIONS;
use zookeepr_app::vm::settings::shortcuts::{RECORDING, Shortcuts};
use zookeepr_app::vm::settings::{Act, Cell, Input, LINKS, Look, Page, Row, Step, TITLE, cut_middle, entered, typed};

const ACTIONS: [(&str, &str); 5] = [
    ("tab.new", "New tab…"),
    ("tab.close", "Close tab"),
    ("edit.paste", "Paste"),
    ("project.add", "Add project…"),
    ("zoom.in", "Zoom in"),
];

fn ids() -> Vec<&'static str> {
    ACTIONS.iter().map(|(id, _)| *id).collect()
}

/// The page over `text` as `config.toml` with Ubuntu and Arch found.
fn page(text: &str) -> Page {
    let checked = check(text, &Config::default(), &ids());
    let broken = checked
        .as_ref()
        .err()
        .map(|Unparsable { line, what }| zookeepr_app::vm::config::Problem {
            line: *line,
            key: None,
            what: what.clone(),
            instead: "It waits".to_owned(),
        });
    let (config, problems, set) = checked.map_or((Config::default(), Vec::new(), BTreeSet::new()), |c| {
        (c.config, c.problems, c.set)
    });
    let keymap = Keymap::from_config(&config.keys, ids()).0;
    Page::build(&Input {
        config: &config,
        is_set: &|path| set.contains(path),
        problems: &problems,
        broken: broken.as_ref(),
        distros: &["wsl:Ubuntu".to_owned(), "wsl:Arch".to_owned()],
        actions: &ACTIONS,
        keymap: &keymap,
    })
}

fn row<'a>(page: &'a Page, id: &str) -> &'a Row {
    page.rows()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("no row {id}"))
}

fn labels(row: &Row) -> Vec<&str> {
    row.cells.iter().map(|cell| cell.label.as_str()).collect()
}

fn set(path: &str, value: impl Into<Value>) -> Option<Act> {
    Some(Act::Set {
        path: path.to_owned(),
        value: Some(value.into()),
    })
}

/// `copy.settings_*` in `ui-spec.toml` is what the page says.
#[test]
fn the_page_says_what_the_spec_says() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table = std::fs::read_to_string(path).expect("ui-spec").parse().expect("parses");
    let copy = |key: &str| spec["copy"][key].clone();
    assert_eq!(copy("settings_title"), Value::from(TITLE));
    assert_eq!(copy("settings_recording"), Value::from(RECORDING));
    let links: Vec<&str> = LINKS.iter().map(|(_, label)| *label).collect();
    assert_eq!(copy("settings_links"), Value::from(links));
}

/// AC-CONFIG-07: a new key without a place on the page fails here.
#[test]
fn every_key_has_one_place_on_the_page() {
    let mut on_page: Vec<&str> = SECTIONS.iter().flat_map(|s| s.entries).map(|e| e.path).collect();
    let mut in_file: Vec<&str> = SETTINGS.iter().map(|s| s.path).collect();
    on_page.sort_unstable();
    in_file.sort_unstable();
    assert_eq!(on_page, in_file);
    let page = page("");
    for path in in_file {
        let row = row(&page, path);
        assert!(
            row.about.as_deref().is_some_and(|about| about.contains(" Default: ")),
            "{path}"
        );
        assert!(row.reset.is_none(), "{path} is at its default");
    }
    assert_eq!(page.sections.last().map(|s| s.rows.len()), Some(ACTIONS.len()));
}

#[test]
fn values_read_as_words_and_a_change_offers_the_default_back() {
    let page = page(
        "[app]\nstart_at_login = false\n[terminal]\nfont_size = 15\nline_height = 1.25\nscrollback_max_bytes = 1572864\n\
         [shell]\nunix = \"/nix/store/abcdefghijklmnop-fish-4.0/bin/fish\"\n[agents]\ncodex_no_daemon = false\n\
         [log]\nlevel = \"info\"\n",
    );
    for (path, shown) in [
        ("app.start_at_login", &["Off"][..]),
        ("notify.os_toasts", &["On"]),
        ("terminal.font_size", &["15 px"]),
        ("terminal.line_height", &["1.25"]),
        ("terminal.scrollback_lines", &["10000"]),
        ("terminal.scrollback_max_bytes", &["1.5 MiB"]),
        ("shell.windows", &["Automatic", "Path"]),
        ("shell.unix", &["Automatic", "/nix/st…h-4.0/bin/fish"]),
        ("agents.codex_no_daemon", &["Automatic", "On", "Off"]),
        ("log.level", &["Error", "Warn", "Info", "Debug", "Trace"]),
    ] {
        assert_eq!(labels(row(&page, path)), shown, "{path}");
    }
    for (path, about) in [
        (
            "terminal.font_size",
            "Size of the terminal text, before zooming. Default: 13 px.",
        ),
        (
            "terminal.scrollback_max_bytes",
            "The most memory the kept lines of a terminal take. Default: 8 MiB. Applies to new terminals.",
        ),
        (
            "usage.claude.poll",
            "Asks Anthropic with your saved Claude login. When off, the numbers come from Claude while it runs. \
             Default: On.",
        ),
        (
            "agents.codex_no_daemon",
            "Runs Codex on its own. Automatic does so where Codex can. Default: Automatic. \
             Applies to agents started from now on.",
        ),
        (
            "environments.hidden",
            "The WSL distros the rail shows. Default: all shown.",
        ),
    ] {
        assert_eq!(row(&page, path).about.as_deref(), Some(about));
    }
    // Written in the file but the default all the same: nothing to reset.
    let resets: Vec<&str> = page
        .rows()
        .filter(|row| row.reset.is_some())
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(
        resets,
        [
            "app.start_at_login",
            "terminal.font_size",
            "terminal.line_height",
            "terminal.scrollback_max_bytes",
            "shell.unix",
            "agents.codex_no_daemon",
        ]
    );
    let reset = row(&page, "terminal.font_size").reset.as_ref().expect("reset");
    assert_eq!(reset.id, "settings.reset:terminal.font_size");
    assert_eq!(reset.name, "Reset Font size");
    assert_eq!(
        reset.act,
        Some(Act::Set {
            path: "terminal.font_size".to_owned(),
            value: None
        })
    );
}

#[test]
fn a_control_asks_for_its_change() {
    let page = page("[shell]\nunix = \"/bin/fish\"\n[terminal]\nline_height = 1.5\n");
    let acts = |id: &str| -> Vec<Option<Act>> { row(&page, id).cells.iter().map(|c| c.act.clone()).collect() };
    let edit = |path, text: &str| {
        Some(Act::Edit {
            path,
            text: text.to_owned(),
        })
    };
    assert_eq!(acts("app.start_at_login"), [set("app.start_at_login", false)]);
    assert_eq!(acts("ui.reduce_motion"), [set("ui.reduce_motion", true)]);
    assert_eq!(acts("terminal.line_height"), [edit("terminal.line_height", "1.5")]);
    assert_eq!(
        acts("terminal.scrollback_max_bytes"),
        [edit("terminal.scrollback_max_bytes", "8")]
    );
    assert_eq!(
        acts("shell.unix"),
        [set("shell.unix", "auto"), edit("shell.unix", "/bin/fish")]
    );
    assert_eq!(acts("shell.windows"), [Some(Act::Keep), edit("shell.windows", "")]);
    assert_eq!(
        acts("agents.codex_no_daemon"),
        [
            Some(Act::Keep),
            set("agents.codex_no_daemon", true),
            set("agents.codex_no_daemon", false)
        ]
    );
    let looks: Vec<Look> = row(&page, "shell.unix").cells.iter().map(|c| c.look).collect();
    assert_eq!(looks, [Look::Word { chosen: false }, Look::Field { set: true }]);
    // The whole path for a screen reader, whatever the field shows.
    assert_eq!(row(&page, "shell.unix").cells[1].name, "Shell on Linux path: /bin/fish");
    assert_eq!(row(&page, "shell.windows").cells[1].look, Look::Field { set: false });
    assert_eq!(row(&page, "app.start_at_login").cells[0].look, Look::Switch(true));
}

/// The environments found, and those the list still names, each with its own switch. A distro goes by its name in any
/// case, as in the rail.
#[test]
fn environments_show_as_switches() {
    let page = page("[environments]\nhidden = [\"wsl:Gone\", \"wsl:arch\", \"wsl:gone\"]\n");
    let rows: Vec<_> = page
        .rows()
        .filter_map(|row| Some((row.id.strip_prefix("environments.hidden:")?, row)))
        .collect();
    let ids: Vec<&str> = rows.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, ["wsl:Ubuntu", "wsl:Arch", "wsl:Gone"]);
    let missing = Some("Not found on this computer.");
    for ((id, row), (title, shown, about)) in
        rows.into_iter()
            .zip([("Ubuntu", true, None), ("Arch", false, None), ("Gone", false, missing)])
    {
        let cell = &row.cells[0];
        assert_eq!((row.title.as_str(), row.about.as_deref()), (title, about));
        assert_eq!(cell.label, if shown { "Shown" } else { "Hidden" });
        assert_eq!(cell.look, Look::Switch(shown));
        assert_eq!(cell.name, format!("Show {title}"));
        let act = Act::Show {
            id: id.to_owned(),
            shown: !shown,
        };
        assert_eq!(cell.act, Some(act));
    }
    assert!(row(&page, "environments.hidden").reset.is_some());
}

/// Shown, a distro leaves the list however often and in whatever case it is there; hidden, it is there once.
#[test]
fn showing_an_environment_takes_every_way_it_is_listed() {
    let listed = |ids: &[&str]| Environments {
        hidden: ids.iter().map(|id| (*id).to_owned()).collect(),
    };
    let set = |ids: &[&str]| Edit::Set(ids.to_vec().into());
    let hidden = listed(&["wsl:ubuntu", "Ubuntu", "wsl:Ubuntu", "wsl:Arch"]);
    assert_eq!(hidden.show("wsl:Ubuntu", true), set(&["Ubuntu", "wsl:Arch"]));
    assert_eq!(hidden.show("wsl:UBUNTU", false), Edit::Keep);
    assert_eq!(
        hidden.show("ubuntu", true),
        Edit::Keep,
        "no distro id: as it is written"
    );
    assert_eq!(
        listed(&["wsl:Arch"]).show("wsl:Ubuntu", false),
        set(&["wsl:Arch", "wsl:Ubuntu"])
    );
}

#[test]
fn a_wrong_value_shows_at_its_row_and_can_be_reset() {
    let page = page("[terminal]\nfont_size = \"big\"\n[keys]\n\"tab.new\" = \"Alt+1\"\n");
    let font = row(&page, "terminal.font_size");
    assert_eq!(
        font.problem.as_deref(),
        Some("font_size must be a number, not \"big\". Using 13.")
    );
    assert!(font.reset.is_some());
    let keys = row(&page, "keys.tab.new");
    assert!(keys.problem.is_some() && keys.reset.is_some());
    assert_eq!(row(&page, "terminal.line_height").problem, None);
}

/// AC-CONFIG-10: with a broken file only the links and the way out are left.
#[test]
fn a_broken_file_leaves_nothing_to_change() {
    let page = page("[terminal\n");
    let broken = page.broken.as_deref().expect("broken");
    assert!(broken.starts_with("config.toml, line 1: "), "{broken}");
    assert_eq!(
        page.stops(),
        [
            "settings.close",
            "settings.link:config.open",
            "settings.link:skills.open",
            "settings.link:errors.open",
            "settings.link:logs.open"
        ]
    );
    assert_eq!(page.first_stop(), Some("settings.link:config.open"));
    let links: Vec<_> = page
        .links
        .iter()
        .map(|link| (link.label.as_str(), link.act.clone()))
        .collect();
    assert_eq!(
        links,
        [
            ("Open config", Some(Act::Run("config.open"))),
            ("Agents", Some(Act::Run("skills.open"))),
            ("Errors", Some(Act::Run("errors.open"))),
            ("Open logs folder", Some(Act::Run("logs.open"))),
        ]
    );
    assert_eq!(page.close.act, Some(Act::Close));
    assert_eq!(labels(row(&page, "app.start_at_login")), ["On"], "still readable");
}

#[test]
fn the_keys_move_by_line_and_within_one() {
    let page = page("[terminal]\nfont_size = 15\n[shell]\nwindows = \"C:\\\\a.exe\"\n");
    assert_eq!(page.first_stop(), Some("settings.control:app.start_at_login"));
    for (from, key, to) in [
        ("settings.link:config.open", Step::Up, Some("settings.close")),
        ("settings.close", Step::Up, None),
        ("settings.link:config.open", Step::Left, None),
        (
            "settings.link:config.open",
            Step::Right,
            Some("settings.link:skills.open"),
        ),
        ("settings.close", Step::Right, None),
        (
            "settings.link:logs.open",
            Step::Down,
            Some("settings.control:app.start_at_login"),
        ),
        (
            "settings.control:app.start_at_login",
            Step::Up,
            Some("settings.link:config.open"),
        ),
        (
            "settings.control:terminal.font_size",
            Step::Right,
            Some("settings.reset:terminal.font_size"),
        ),
        (
            "settings.reset:terminal.font_size",
            Step::Left,
            Some("settings.control:terminal.font_size"),
        ),
        (
            "settings.reset:terminal.font_size",
            Step::Down,
            Some("settings.control:terminal.line_height"),
        ),
        (
            "settings.control:shell.windows",
            Step::Left,
            Some("settings.choice.0:shell.windows"),
        ),
        // The list's own line has no control: its environments do.
        (
            "settings.control:shell_integration.enabled",
            Step::Down,
            Some("settings.control:environments.hidden:wsl:Ubuntu"),
        ),
        (
            "settings.control:terminal.font_size",
            Step::First,
            Some("settings.close"),
        ),
        (
            "settings.control:terminal.font_size",
            Step::Last,
            Some("settings.control:keys.zoom.in"),
        ),
        ("settings.none:keys.zoom.in", Step::Down, None),
        ("nowhere", Step::Down, None),
    ] {
        assert_eq!(page.moved(from, key), to, "{key:?} from {from}");
    }
    for (stop, stand_in) in [
        (
            "settings.reset:terminal.font_size",
            "settings.control:terminal.font_size",
        ),
        ("settings.none:keys.tab.new", "settings.control:keys.tab.new"),
        (
            "settings.reset:environments.hidden",
            "settings.control:environments.hidden:wsl:Ubuntu",
        ),
        ("settings.reset:unknown", "settings.control:app.start_at_login"),
        ("nowhere", "settings.control:app.start_at_login"),
    ] {
        assert_eq!(page.stand_in(stop), Some(stand_in), "{stop}");
    }
    let id = |stop| page.cell(stop).map(|cell: &Cell| cell.id.as_str());
    assert_eq!(id("settings.close"), Some("settings.close"));
    assert_eq!(id("nowhere"), None);
    for (key, step) in [
        ("up", Some(Step::Up)),
        ("down", Some(Step::Down)),
        ("left", Some(Step::Left)),
        ("right", Some(Step::Right)),
        ("home", Some(Step::First)),
        ("end", Some(Step::Last)),
        ("a", None),
    ] {
        assert_eq!(Step::parse(key, true), step, "{key}");
        assert_eq!(Step::parse(key, false), None, "{key}");
    }
}

#[test]
fn typed_text_is_a_value_in_range_or_says_the_range() {
    let whole = |text| typed("terminal.font_size", text);
    for (text, n) in [("6", 6), (" 96 ", 96)] {
        assert_eq!(whole(text), Ok(Value::Integer(n)));
    }
    for text in ["5", "97", "13.5", "", "big"] {
        assert_eq!(
            whole(text),
            Err("Enter a whole number from 6 to 96".to_owned()),
            "{text}"
        );
    }
    let memory = |text| typed("terminal.scrollback_max_bytes", text);
    for (text, n) in [("0", 0), ("8", 8 << 20), ("1,5", 3 << 19), ("4096", 4 << 30)] {
        assert_eq!(memory(text), Ok(Value::Integer(n)), "{text}");
    }
    for text in ["-1", "4097", "x", "nan"] {
        assert_eq!(memory(text), Err("Enter a number from 0 to 4096".to_owned()), "{text}");
    }
    let height = |text| typed("terminal.line_height", text);
    for (text, n) in [("0.8", 0.8), ("1,2", 1.2), ("2", 2.0)] {
        assert_eq!(height(text), Ok(Value::Float(n)), "{text}");
    }
    for text in ["0.7", "2.1", "inf", ""] {
        assert_eq!(height(text), Err("Enter a number from 0.8 to 2".to_owned()), "{text}");
    }
    let shell = |text| typed("shell.unix", text);
    assert_eq!(shell(" /bin/fish "), Ok(Value::String("/bin/fish".to_owned())));
    assert_eq!(shell(" "), Ok(Value::String("auto".to_owned())));

    // Left as it was: nothing, though the file may say 8388607.
    assert_eq!(entered("terminal.scrollback_max_bytes", "8", " 8 "), Ok(None));
    assert_eq!(
        entered("terminal.font_size", "13", "14"),
        Ok(set("terminal.font_size", 14))
    );
    assert!(entered("terminal.font_size", "13", "x").is_err());
}

#[test]
fn a_long_path_is_cut_in_its_middle() {
    assert_eq!(cut_middle("/bin/bash", 9), "/bin/bash");
    assert_eq!(cut_middle("/bin/bash", 8), "/b…/bash");
    assert_eq!(cut_middle("C:\\äöü\\ßßß\\pwsh.exe", 13), "C:\\ä…pwsh.exe");
    assert_eq!(cut_middle("abc", 0), "…");
}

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
    assert_eq!(of("tab.new"), is("Ctrl+Shift+Y|None", "Default: Ctrl+Shift+T.", true));
    assert_eq!(of("tab.close"), is("None", "Default: Ctrl+Shift+W.", true));
    assert_eq!(
        of("edit.paste"),
        is("Ctrl+Shift+V|None", "Default: Ctrl+Shift+V, Ctrl+V.", true)
    );
    assert_eq!(of("project.add"), is("None", "", false));
    assert_eq!(of("zoom.in"), is("Ctrl+=, Ctrl++|None", "", false));
    let new_tab = row(&page, "keys.tab.new");
    assert_eq!(new_tab.title, "New tab");
    assert_eq!(new_tab.cells[0].name, "New tab: Ctrl+Shift+Y");
    assert_eq!(new_tab.cells[0].act, Some(Act::Record("tab.new")));
    assert_eq!(new_tab.cells[1].act, set("keys.tab.new", "none"));
    assert_eq!(row(&page, "keys.tab.close").cells[0].name, "Close tab: no shortcut");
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
            "Ctrl+Shift+W is the shortcut of Close tab. Press another one, or set that one to None first",
        ),
        (
            "Ctrl+Shift+Y",
            "Ctrl+Shift+Y is the shortcut of Add project. Press another one, or set that one to None first",
        ),
        // The key as it is written, not as the layout types it.
        (
            "Ctrl+!",
            "Ctrl+Shift+1 is the shortcut of tab.new_shell. Press another one, or set that one to None first",
        ),
        (
            "Ctrl+=",
            "Ctrl+= is the shortcut of Zoom in. Press another one, or set that one to None first",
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
