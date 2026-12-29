//! `vm/settings.rs`: the settings page (AC-CONFIG-07, AC-CONFIG-10 to 12, AC-CONFIG-15, AC-CONFIG-16): every key has
//! its place, how values read and are typed, what a control asks for, which category shows, what a search finds, where
//! the keys move the focus, and the shortcuts.

use std::collections::{BTreeMap, BTreeSet};

use toml::Value;
use zookeepr_app::vm::about::{About, COPIED, COPY, Core, NEWS, OLD_CORE, OTHER_CORE, Own, Place, windows};
use zookeepr_app::vm::config::{Config, Edit, Environments, Unparsable, check, keys::SETTINGS};
use zookeepr_app::vm::keymap::{Chord, DEFAULT_KEYS, Key, KeyLayout, Keymap};
use zookeepr_app::vm::settings::catalog::{Item, SECTIONS};
use zookeepr_app::vm::settings::shortcuts::{GROUPS, PROGRAMS, RECORDING, REMOVE_LABEL, Shortcuts, grouped};
use zookeepr_app::vm::settings::shown::{SEARCH_PLACEHOLDER, Shown};
use zookeepr_app::vm::settings::{
    Act, Cell, Input, Look, Page, Row, ServerRow, Step, TITLE, cut_middle, entered, typed,
};
use zookeepr_app::vm::sounds::{Ask, Moment, OWN_TITLE, PLAY, SOUNDS, wav::NOT_WAV};
use zookeepr_app::vm::update::{self, Line};

#[path = "fast_settings/servers.rs"]
mod servers;
#[path = "fast_settings/shortcuts.rs"]
mod shortcuts;
#[path = "fast_settings/version.rs"]
mod version;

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
    page_with(text, &[])
}

/// [`page`] with the servers the app lists.
fn page_with(text: &str, servers: &[ServerRow]) -> Page {
    page_offering(text, servers, &[])
}

/// [`page_with`] on a computer with the distros `offered` that the user has not added.
fn page_offering(text: &str, servers: &[ServerRow], offered: &[String]) -> Page {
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
        offered,
        servers,
        pc: None,
        actions: &ACTIONS,
        keymap: &keymap,
        version: &version(),
        about: &about(),
        editor: Some("Zed"),
    })
}

fn version() -> Line {
    Line {
        version: "0.1.0-alpha.6".to_owned(),
        about: "0.1.0-alpha.7 is available.".to_owned(),
        newer: true,
        action: Some(update::Action::Update),
        checks: true,
    }
}

fn about() -> About {
    About {
        own: Own {
            version: "0.1.0-alpha.6".to_owned(),
            build: Some("583a4657".to_owned()),
            system: windows(Some("26100")),
        },
        dev: false,
        cores: vec![Core {
            env: "wsl:arch".to_owned(),
            place: Place::Wsl,
            build: "0.1.0-alpha.5+00000001".to_owned(),
            restart: true,
        }],
    }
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
    assert_eq!(copy("settings_remove_shortcut"), Value::from(REMOVE_LABEL));
    let groups: Vec<_> = GROUPS.iter().map(|(title, _)| *title).chain([PROGRAMS]).collect();
    assert_eq!(copy("settings_groups"), Value::from(groups));
    assert_eq!(copy("settings_search"), Value::from(SEARCH_PLACEHOLDER));
    assert_eq!(copy("settings_news"), Value::from(NEWS));
    assert_eq!(copy("settings_copied"), Value::from(COPIED));
    assert_eq!(copy("settings_copy_version"), Value::from(COPY));
    assert_eq!(copy("settings_other_core"), Value::from(vec![OTHER_CORE, OLD_CORE]));
    for (key, text) in [
        ("update_checking", update::CHECKING),
        ("update_none", update::NONE),
        ("update_known", update::KNOWN),
        ("update_check_failed", update::CHECK_FAILED),
        ("update_not_checked", update::NOT_CHECKED),
        ("update_development", update::DEVELOPMENT),
        ("update_not_ours", update::NOT_OURS),
    ] {
        assert_eq!(copy(key), Value::from(text), "{key}");
    }
    let reasons = [update::UNREACHABLE, update::REFUSED, update::UNUSABLE, update::LOCAL];
    assert_eq!(copy("update_check_reasons"), Value::from(reasons.to_vec()));
    let last = [update::LAST_CHECKED, update::LAST_TRIED];
    assert_eq!(copy("update_last_checked"), Value::from(last.to_vec()));
    let items = SECTIONS.iter().flat_map(|s| s.items);
    let actions: Vec<Value> = items
        .filter_map(|item| match item {
            Item::Key(_) => None,
            Item::Action(action) => Some(vec![action.title, action.button].into()),
        })
        .collect();
    assert_eq!(copy("settings_actions"), Value::from(actions));
    let sounds = SOUNDS
        .iter()
        .map(|sound| Value::from(vec![sound.id, sound.name, sound.line]));
    assert_eq!(copy("sounds"), Value::from(sounds.collect::<Vec<_>>()));
    assert_eq!(copy("settings_play"), Value::from(PLAY));
    assert_eq!(copy("settings_sound_own"), Value::from(OWN_TITLE));
    assert_eq!(copy("settings_sound_wrong"), Value::from(NOT_WAV));
}

/// The ids of the rows in view.
fn in_view(shown: &Shown) -> Vec<&str> {
    let sections = shown.sections().into_iter();
    sections.flat_map(|(_, rows)| rows).map(|row| row.id.as_str()).collect()
}

/// AC-CONFIG-07: a new key without a place on the page fails here.
#[test]
fn every_key_has_one_place_on_the_page() {
    let items = SECTIONS.iter().flat_map(|s| s.items);
    let mut on_page: Vec<&str> = items
        .filter_map(|item| match item {
            Item::Key(entry) => Some(entry.path),
            Item::Action(_) => None,
        })
        .collect();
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

/// AC-CONFIG-15, AC-CONFIG-16: whatever is on the page is in one category, and a search for its title finds it.
#[test]
fn every_row_is_in_a_category_and_found_by_its_title() {
    let page = page("");
    let mut shown = Shown::new(page.clone(), None);
    let mut seen = Vec::new();
    for section in &page.sections {
        shown.choose(section.title);
        assert!(shown.is_chosen(section.title));
        assert_eq!(shown.sections().len(), 1);
        seen.extend(in_view(&shown).into_iter().map(str::to_owned));
    }
    assert!(page.rows().map(|row| &row.id).eq(&seen));
    for row in page.rows() {
        shown.search(&row.title);
        assert!(in_view(&shown).contains(&row.id.as_str()), "{}", row.title);
    }
    let run: Vec<_> = page
        .rows()
        .filter_map(|row| match row.cells.first()?.act {
            Some(Act::Run(action)) => Some((action, row.id.as_str(), row.cells[0].id.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        run,
        [
            ("config.open", "config.open", "settings.control:config.open"),
            ("variables.open", "variables.open", "settings.control:variables.open"),
            ("server.add", "server.add", "settings.control:server.add"),
            ("skills.open", "skills.open", "settings.control:skills.open"),
            ("errors.open", "errors.open", "settings.control:errors.open"),
            ("logs.open", "logs.open", "settings.control:logs.open"),
        ]
    );
    assert_eq!(page.sections[5].rows[0].id, "skills.open", "first of Agents");
}

/// AC-CONFIG-16: a search goes by title, explanation, category, action and keys, in any case, as one run.
#[test]
fn a_search_finds_rows_of_every_category() {
    let mut shown = Shown::new(page(""), Some("Log"));
    let usage = [
        "usage.show_remaining",
        "usage.claude.enabled",
        "usage.claude.poll",
        "usage.claude.statusline",
        "usage.codex.enabled",
        "usage.copilot.enabled",
    ];
    let environments = [
        "environments.hidden",
        "environments.hidden:wsl:Ubuntu",
        "environments.hidden:wsl:Arch",
    ];
    let updates = ["app.check_updates", "app.check_updates:version"];
    for (text, rows) in [
        ("  FONT size ", &["terminal.font_size"][..]),
        ("sizefont", &[]),
        ("app.log", &["log.level"]),
        ("usage", &usage),
        ("ctrl+shift+t", &["keys.tab.new"]),
        ("add proj", &["keys.project.add"]),
        // The switch and the version belong together, whichever is found; the row goes by its buttons too.
        ("check for updates", &updates),
        ("check now", &updates),
        ("alpha.6", &updates),
        // The list and its switches belong together; one distro does not bring the others.
        ("the rail shows", &environments),
        ("arch", &["environments.hidden", "environments.hidden:wsl:Arch"]),
    ] {
        shown.search(text);
        assert!(shown.searching() && !shown.is_chosen("Log"));
        assert_eq!(in_view(&shown), rows, "{text}");
    }
    shown.search("resume");
    let titles: Vec<&str> = shown.sections().iter().map(|(section, _)| section.title).collect();
    assert_eq!(titles, ["Agents"]);
    // Nothing to look for: the category again.
    shown.search("  ");
    assert!(!shown.searching() && shown.is_chosen("Log"));
    assert_eq!(in_view(&shown), ["log.level", "errors.open", "logs.open"]);
    shown.search("arch");
    assert_eq!(shown.query(), "arch");
    shown.choose("Usage");
    assert_eq!((shown.query(), shown.category()), ("", "Usage"));
    assert_eq!(in_view(&shown), usage);
}

/// AC-CONFIG-16: a shortcut found by its keys is still there once they are others.
#[test]
fn a_found_row_stays_when_its_change_takes_the_text_away() {
    let mut shown = Shown::new(page(""), None);
    shown.search("ctrl+shift+t");
    assert!(!shown.set_page(
        page("[keys]\n\"tab.new\" = \"none\"\n\"zoom.in\" = \"Ctrl+Shift+T\"\n"),
        false
    ));
    assert_eq!(in_view(&shown), ["keys.tab.new", "keys.zoom.in"]);
    shown.search("ctrl+shift+t");
    assert_eq!(in_view(&shown), ["keys.tab.new", "keys.zoom.in"], "by its default");
}

/// AC-CONFIG-15: the page starts at the category last shown, and at one with a problem before that.
#[test]
fn a_problem_brings_its_category_into_view() {
    const FONT: &str = "[terminal]\nfont_size = \"big\"\n";
    let starts = |text: &str, last| Shown::new(page(text), last).category();
    assert_eq!(starts("", None), "General");
    assert_eq!(starts("", Some("Usage")), "Usage");
    assert_eq!(starts(FONT, None), "Terminal");
    assert_eq!(starts(FONT, Some("Usage")), "Terminal");
    let two = "[terminal]\nfont_size = \"big\"\n[usage]\nshow_remaining = 3\n";
    assert_eq!(starts(two, Some("Usage")), "Usage", "it has one itself");
    assert_eq!(starts("[terminal\n", Some("Usage")), "General", "the file's own row");

    let mut shown = Shown::new(page(""), Some("Usage"));
    assert!(!shown.set_page(page(FONT), true), "not from under the user's hands");
    assert_eq!(shown.category(), "Usage");
    shown.set_page(page(""), false);
    shown.search("claude");
    assert_eq!(shown.problem(), None);
    assert!(shown.set_page(page(FONT), false));
    assert_eq!(shown.problem(), Some("terminal.font_size"));
    assert_eq!((shown.query(), shown.category()), ("", "Terminal"));
    // Known by now: the user may go on.
    shown.choose("Log");
    assert!(!shown.set_page(page(&format!("{FONT}[log]\nlevel = \"warn\"\n")), false));
    // One of two new ones is in view already.
    shown.choose("Usage");
    shown.set_page(page(""), false);
    assert!(!shown.set_page(page(two), false));
    assert_eq!(shown.category(), "Usage");

    assert!(!shown.reveal("usage.show_remaining") && !shown.reveal("no.such.row"));
    shown.search("claude");
    assert!(shown.reveal("usage.show_remaining"));
    assert_eq!(shown.query(), "");
    assert_eq!(shown.place(|row| row.id == "usage.show_remaining"), Some(1));
    shown.search("font size");
    shown.search("codex");
    // Agents, its one row, Usage and its row: the headings are lines too.
    assert_eq!(in_view(&shown), ["agents.codex_no_daemon", "usage.codex.enabled"]);
    assert_eq!(shown.place(|row| row.id == "usage.codex.enabled"), Some(3));
    assert_eq!(shown.place(|row| row.id == "terminal.font_size"), None);
}

#[test]
fn values_read_as_words_and_a_change_offers_the_default_back() {
    let page = page(
        "[app]\nstart_at_login = true\n[terminal]\nfont_size = 15\nline_height = 1.25\nscrollback_max_bytes = 1572864\n\
         [shell]\nunix = \"/nix/store/abcdefghijklmnop-fish-4.0/bin/fish\"\n[agents]\ncodex_no_daemon = false\n\
         [notify]\nsound_done = \"none\"\nsound_failed = \"/home/zk/ding.wav\"\n[log]\nlevel = \"info\"\n",
    );
    for (path, shown) in [
        ("app.start_at_login", &["On"][..]),
        ("notify.os_toasts", &["On"]),
        ("notify.sound", &["Off"]),
        ("notify.sound_asks", &["Owl", "Play"]),
        ("notify.sound_done", &["None", "Play"]),
        ("notify.sound_failed", &["ding.wav", "Play"]),
        ("notify.sound_volume", &["100%"]),
        ("terminal.font_size", &["15 px"]),
        ("terminal.line_height", &["1.25"]),
        ("terminal.scrollback_lines", &["10000"]),
        ("terminal.scrollback_max_bytes", &["1.5 MB"]),
        ("shell.windows", &["Automatic", "Path"]),
        ("shell.unix", &["Automatic", "/nix/st…h-4.0/bin/fish"]),
        ("agents.codex_no_daemon", &["Automatic", "On", "Off"]),
        ("agents.update_before_resume", &["Ask", "Always", "Never"]),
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
            "The most memory the kept lines of a terminal take. Default: 8 MB. Applies to new terminals.",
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
            "notify.sound_done",
            "For agents and commands. Default: Zookeeper's keys.",
        ),
        (
            "environments.hidden",
            "The WSL distros the rail shows. Default: all shown.",
        ),
    ] {
        assert_eq!(row(&page, path).about.as_deref(), Some(about));
    }
    // Written in the file but the default all the same: nothing to reset. An environment has its `Remove` there.
    let resets: Vec<&str> = page
        .rows()
        .filter(|row| row.reset.is_some() && !row.entry())
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(
        resets,
        [
            "app.start_at_login",
            "notify.sound_done",
            "notify.sound_failed",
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
    assert_eq!(acts("app.start_at_login"), [set("app.start_at_login", true)]);
    assert_eq!(acts("ui.reduce_motion"), [set("ui.reduce_motion", true)]);
    for moment in Moment::ALL {
        let [Some(Act::Select(choices)), Some(play)] = &acts(moment.path())[..] else {
            panic!("a select box and the button that plays");
        };
        assert_eq!(play, &Act::Sound(Ask::Play(moment)));
        let chosen: Vec<&Act> = choices.iter().filter(|c| c.chosen).map(|c| &c.act).collect();
        let now = Config::default().notify.sound_for(moment).to_owned();
        assert_eq!(chosen, [&Act::Sound(Ask::Use(moment, now))]);
        let last = choices.last().expect("the last entry");
        assert_eq!(
            (last.label.as_str(), &last.act),
            (OWN_TITLE, &Act::Sound(Ask::File(moment)))
        );
    }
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
    assert_eq!(row(&page, "app.start_at_login").cells[0].look, Look::Switch(false));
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
    // The core of Arch is of another version.
    let old = Some("Runs zookeepr 0.1.0-alpha.5 until Restart core.");
    for ((id, row), (title, shown, about)) in
        rows.into_iter()
            .zip([("Ubuntu", true, None), ("Arch", false, old), ("Gone", false, missing)])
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
        looks: Default::default(),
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

/// AC-CONFIG-10: with a broken file only the actions and the way out are left.
#[test]
fn a_broken_file_leaves_nothing_to_change() {
    let page = page("[terminal\n");
    let broken = page.broken.as_deref().expect("broken");
    assert!(broken.starts_with("config.toml, line 1: "), "{broken}");
    let mut shown = Shown::new(page.clone(), None);
    for (title, controls) in [
        (
            "General",
            &[
                "settings.update:app.check_updates:version",
                "settings.control:app.check_updates:version",
                "settings.control:config.open",
            ][..],
        ),
        ("Terminal", &["settings.control:variables.open"]),
        ("Agents", &["settings.control:skills.open"]),
        ("Log", &["settings.control:errors.open", "settings.control:logs.open"]),
        ("Keyboard shortcuts", &[]),
    ] {
        shown.choose(title);
        let always = ["settings.about", "settings.close"];
        assert!(shown.controls().eq(controls.iter().copied().chain(always)), "{title}");
        // In `General` the file itself comes first.
        let first = controls
            .iter()
            .find(|id| id.ends_with("config.open"))
            .or(controls.first());
        assert_eq!(shown.first_control(), first.copied());
    }
    assert_eq!(page.close.act, Some(Act::Close));
    assert_eq!(labels(row(&page, "app.start_at_login")), ["Off"], "still readable");
}

#[test]
fn the_keys_move_by_line_and_within_one() {
    let page = page("[terminal]\nfont_size = 15\n[shell]\nwindows = \"C:\\\\a.exe\"\n");
    let mut shown = Shown::new(page.clone(), None);
    assert_eq!(shown.first_control(), Some("settings.control:app.start_at_login"));
    let font = "settings.control:terminal.font_size";
    let reset = "settings.reset:terminal.font_size";
    let integration = "settings.control:shell_integration.enabled";
    let variables = "settings.control:variables.open";
    shown.choose("Terminal");
    for (from, key, to) in [
        (font, Step::Up, None),
        (font, Step::Left, None),
        (font, Step::Right, Some(reset)),
        (reset, Step::Left, Some(font)),
        (reset, Step::Right, None),
        (reset, Step::Down, Some("settings.control:terminal.line_height")),
        (
            "settings.control:shell.windows",
            Step::Left,
            Some("settings.choice.0:shell.windows"),
        ),
        (integration, Step::Up, Some("settings.choice.0:shell.unix")),
        (integration, Step::Down, Some(variables)),
        (variables, Step::Down, None),
        (integration, Step::First, Some(font)),
        (font, Step::Last, Some(variables)),
        ("settings.close", Step::Down, None),
        ("nowhere", Step::Down, None),
    ] {
        assert_eq!(shown.moved(from, key), to, "{key:?} from {from}");
    }
    // Through what a search found, from one category to the next.
    shown.search("size");
    shown.search("shell");
    let paste = "settings.control:keys.edit.paste";
    assert_eq!(shown.moved(paste, Step::Up), None, "not found");
    let stops = shown.stops();
    assert_eq!(stops[..2], ["settings.search", "settings.category:Terminal"]);
    assert!(stops[2..].iter().map(String::as_str).eq(shown.controls()));
    assert_eq!(stops.last().map(String::as_str), Some("settings.close"));

    shown.choose("General");
    for (key, to) in [
        (Step::Up, None),
        (Step::Left, None),
        (Step::Down, Some("Notifications")),
        (Step::Right, Some("Notifications")),
        (Step::First, Some("General")),
        (Step::Last, Some("Keyboard shortcuts")),
    ] {
        assert_eq!(shown.next_category(key), to, "{key:?}");
    }
    shown.choose("Keyboard shortcuts");
    assert_eq!(shown.next_category(Step::Down), None);
    assert_eq!(shown.next_category(Step::Up), Some("Log"));

    for (title, stop, stand_in) in [
        ("Terminal", reset, font),
        (
            "Keyboard shortcuts",
            "settings.unbind:keys.tab.new",
            "settings.control:keys.tab.new",
        ),
        (
            "Environments",
            "settings.reset:environments.hidden",
            "settings.control:environments.hidden:wsl:Ubuntu",
        ),
        ("General", reset, "settings.control:app.start_at_login"),
        ("General", "nowhere", "settings.control:app.start_at_login"),
    ] {
        shown.choose(title);
        assert_eq!(shown.stand_in(stop), Some(stand_in), "{stop}");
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

/// AC-CONFIG-22: a distro the user has not added has `Add` alone, under the sentence that says what adding does; an added one
/// has its switch and `Remove`. Both work while the file is broken, which does not hold them, and the focus stays on the row
/// whose button did it.
#[test]
fn distros_are_added_and_removed_on_the_page() {
    let debian = ["wsl:Debian".to_owned()];
    let act = |page: &Page, stop: &str| page.cell(stop).and_then(|cell| cell.act.clone());
    let distro = |id: &str, add| Some(Act::Distro { id: id.into(), add });
    for text in [
        "[environments]\nhidden = [\"wsl:Debian\", \"wsl:Gone\"]\n",
        "[environments",
    ] {
        let page = page_offering(text, &[], &debian);
        assert_eq!(act(&page, "settings.distro.add:wsl:Debian"), distro("wsl:Debian", true));
        assert_eq!(act(&page, "settings.distro.remove:wsl:Arch"), distro("wsl:Arch", false));
        assert_eq!(act(&page, "settings.distro.add:wsl:Arch"), None);
    }
    let page = page_offering(
        "[environments]\nhidden = [\"wsl:Debian\", \"wsl:Gone\"]\n",
        &[],
        &debian,
    );
    let offered = row(&page, "environments.hidden:wsl:Debian");
    assert_eq!((offered.about.as_deref(), offered.cells.len()), (Some("Not added."), 1));
    assert_eq!(offered.reset, None);
    let gone = row(&page, "environments.hidden:wsl:Gone");
    assert_eq!(gone.about.as_deref(), Some("Not found on this computer."));
    assert_eq!(gone.reset, None, "nothing of it is there to remove");
    // The row that comes in its place has the same id.
    let shown = Shown::new(page, Some("Environments"));
    for (gone, there) in [
        ("settings.distro.remove:wsl:Debian", "settings.distro.add:wsl:Debian"),
        (
            "settings.distro.add:wsl:Ubuntu",
            "settings.control:environments.hidden:wsl:Ubuntu",
        ),
    ] {
        assert_eq!(shown.stand_in(gone), Some(there));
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

/// AC-FILES-38: automatic names what it found; a program is typed with its options.
#[test]
fn the_editor_is_found_or_typed() {
    let cells = |text| labels(row(&page(text), "files.editor")).join("|");
    assert_eq!(cells(""), "Automatic: Zed|Program");
    assert_eq!(cells("[files]\neditor = \"code -n\"\n"), "Automatic: Zed|code -n");
    let typed = |text: &str| entered("files.editor", "code", text);
    assert_eq!(typed(" gvim -f "), Ok(set("files.editor", "gvim -f")));
    assert_eq!(typed(""), Ok(set("files.editor", "")));
    assert_eq!(typed("a 'b"), Err("It has a quote that is not closed".to_owned()));
    assert_eq!(
        typed("bin/code"),
        Err("It must be the name of a program or its whole path".to_owned())
    );
    let wrong = check("[files]\neditor = \"./x\"\n", &Config::default(), &[]).expect("parses");
    assert_eq!(wrong.config.files.editor, "");
    assert_eq!(wrong.problems.len(), 1);
}
