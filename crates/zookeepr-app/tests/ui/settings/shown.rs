//! What of the page is in view: its categories and its search (AC-CONFIG-13, AC-CONFIG-15, AC-CONFIG-16).

use zookeepr_app::ui::palette::NO_MATCHES;
use zookeepr_app::ui::settings::Part;
use zookeepr_app::vm::settings::sheet::Kind;

use super::*;
use crate::harness::{ids::Rect, render::Shot};

const SEARCH: &str = "settings.search";
const PALETTE: &str = "settings.control:keys.palette.open";

/// The focus stops in view, in Tab order.
pub(super) fn stops(d: &mut Driver) -> Vec<String> {
    read(d, |root, cx| {
        let page = root.settings().expect("the page").read(cx);
        let mut stops = page.shown().stops();
        // The list of the variables has stops of its own, behind the category's rows.
        for kind in Kind::ALL {
            if page.shown().sheet_place(kind).is_none() {
                continue;
            }
            let parts = [Part::Find, Part::Paste, Part::Add, Part::List].into_iter();
            // Only variables come from a file.
            let parts = parts.filter(|part| *part != Part::Paste || kind == Kind::Variables);
            let sheet = parts.map(|part| part.id(kind));
            let end = stops
                .iter()
                .position(|stop| stop == "settings.about")
                .expect("the version");
            stops.splice(end..end, sheet);
        }
        stops
    })
}

/// The keys after the prefix of the ids drawn.
fn drawn(shot: &Shot, prefix: &str) -> Vec<String> {
    let ids = shot.ids_matching(prefix).into_iter();
    ids.map(|b| b.id[prefix.len()..].to_owned()).collect()
}

/// The category in view; none during a search.
fn chosen(d: &mut Driver) -> Option<&'static str> {
    read(d, |root, cx| {
        let shown = root.settings().expect("the page").read(cx).shown();
        shown.is_chosen(shown.category()).then(|| shown.category())
    })
}

/// Whether the search field is empty: its placeholder shows.
fn cleared(d: &mut Driver) -> bool {
    d.text_dump().has("Search settings")
}

#[test]
fn ac_config_15_one_category_is_in_view() {
    case(
        "ac_config_15_one_category_is_in_view",
        Some("AC-CONFIG-15"),
        "s-rail-settings",
        "interact, layout",
        || {
            let mut d = scene("s-rail-settings");
            let shot = d.capture();
            let titles = drawn(&shot, "settings.category:");
            assert_eq!(
                titles,
                [
                    "General",
                    "Notifications",
                    "Terminal",
                    "Environment variables",
                    "Programs",
                    "Environments",
                    "Files and changes",
                    "Agents",
                    "Usage",
                    "Log",
                    "Keyboard shortcuts"
                ]
            );
            assert_eq!(drawn(&shot, "settings.section:"), ["General"]);
            // The list stands beside the rows, which begin on its line.
            let (list, body) = (shot.bounds_of("settings.categories"), shot.bounds_of("settings.body"));
            assert!(list.right() <= body.x, "{list:?} {body:?}");
            assert_eq!(shot.bounds_of(SEARCH).y, body.y);

            show(&mut d, "Terminal");
            let shot = d.capture();
            assert_eq!(shot.focus(), Some("settings.category:Terminal"));
            assert_eq!(drawn(&shot, "settings.section:"), ["Terminal"]);
            assert!(shot.has_id(FONT) && shot.id(LOGIN).is_none(), "no other row is built");
            // The keys go through the list, and only there.
            for (keys, title) in [
                ("down", "Environment variables"),
                ("end", "Keyboard shortcuts"),
                ("down", "Keyboard shortcuts"),
                ("up", "Log"),
                ("home", "General"),
                ("right", "Notifications"),
                ("left", "General"),
                ("enter", "General"),
            ] {
                d.keys(keys);
                assert_eq!(chosen(&mut d), Some(title), "{keys}");
                assert!(on(&mut d, &format!("settings.category:{title}")), "{keys}");
            }
            d.keys("tab");
            assert!(on(&mut d, LOGIN));
            d.keys("up");
            assert!(on(&mut d, LOGIN), "the rows are a list of their own");

            // Opened again, it is where it was, however it was closed.
            for close in ["escape", "ctrl-tab"] {
                show(&mut d, "Log");
                d.keys(close);
                assert!(!open(&mut d));
                d.click(GEAR);
                assert_eq!(chosen(&mut d), Some("Log"), "{close}");
                assert!(on(&mut d, "settings.choice.0:log.level"));
            }
            // An action's row runs it.
            d.click("settings.control:errors.open");
            assert!(d.capture().has_id("errors.page"));
        },
    );
}

/// AC-CONFIG-15: why a value is not saved, and what is wrong with a key, is never on a category out of view.
#[test]
fn ac_config_15_a_refused_value_brings_its_category_back() {
    case(
        "ac_config_15_a_refused_value_brings_its_category_back",
        Some("AC-CONFIG-15"),
        "s-settings-small",
        "interact, layout",
        || {
            let mut d = scene("s-settings-small");
            let config = file(&mut d);
            edit(&mut d, TEMPLATE);
            // Choosing a category leaves the field: a wrong text waits there, a right one is saved.
            show(&mut d, "Usage");
            assert_eq!(chosen(&mut d), Some("Usage"));
            assert_eq!(config.text(), TEMPLATE);
            show(&mut d, "Terminal");
            d.click(FONT).keys("ctrl-a");
            d.type_text("20");
            show(&mut d, "Usage");
            assert_eq!(label(&mut d, FONT), "20 px");
            assert_eq!(chosen(&mut d), Some("Usage"));

            show(&mut d, "Terminal");
            go_to(&mut d, "Terminal", "settings.control:terminal.scrollback_max_bytes");
            config.set_read_only(true);
            d.keys("enter");
            d.type_text("9");
            show(&mut d, "Usage");
            assert_eq!(chosen(&mut d), Some("Terminal"));
            d.capture()
                .assert_inside("settings.error:terminal.scrollback_max_bytes", "settings.body");
            config.set_read_only(false);

            // An edit from outside.
            show(&mut d, "Usage");
            edit(&mut d, "[log]\nlevel = \"loud\"\n");
            assert_eq!(chosen(&mut d), Some("Log"));
            d.capture().assert_inside("settings.error:log.level", "settings.body");
            // Below the fold it scrolls to it.
            let below = "settings.error:shell_integration.enabled";
            edit(&mut d, "[shell_integration]\nenabled = 3\n");
            assert_eq!(chosen(&mut d), Some("Terminal"));
            d.capture().assert_inside(below, "settings.body");
            // The next opening starts there too.
            show(&mut d, "General");
            d.keys("escape");
            d.click(GEAR);
            assert_eq!(chosen(&mut d), Some("Terminal"));
            d.capture().assert_inside(below, "settings.body");
        },
    );
}

#[test]
fn ac_config_16_the_search_finds_settings_of_every_category() {
    case(
        "ac_config_16_the_search_finds_settings_of_every_category",
        Some("AC-CONFIG-16"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over_template();
            let config = file(&mut d);
            d.click(SEARCH);
            d.type_text("claude");
            let shot = d.capture();
            assert_eq!(shot.focus(), Some(SEARCH));
            assert_eq!(drawn(&shot, "settings.section:"), ["Usage", "Keyboard shortcuts"]);
            assert_eq!(
                drawn(&shot, "settings.row:"),
                [
                    "usage.claude.enabled",
                    "usage.claude.poll",
                    "usage.claude.statusline",
                    "keys.tab.new_claude"
                ]
            );
            assert_eq!(chosen(&mut d), None);
            // Down goes to what it found, whose controls work as ever; Space and the letters were the field's.
            d.keys("down down enter");
            assert_eq!(label(&mut d, "settings.control:usage.claude.poll"), "Off");
            assert!(config.text().contains("\npoll = false\n"));

            // A problem from outside does not take the search away.
            edit(&mut d, "[terminal]\nfont_size = \"big\"\n");
            assert!(!cleared(&mut d));

            // Escape empties the field, from a row it found too, then closes the page.
            d.keys("escape");
            assert!(cleared(&mut d));
            assert_eq!(chosen(&mut d), Some("General"));
            assert!(open(&mut d) && on(&mut d, SEARCH));
            d.type_text("no such thing");
            let shot = d.capture();
            assert!(shot.has_id("settings.no_matches") && drawn(&shot, "settings.row:").is_empty());
            assert!(d.text_dump().has(NO_MATCHES));
            d.keys("enter");
            assert!(on(&mut d, SEARCH), "nothing to go to");
            d.keys("escape escape");
            assert!(!open(&mut d));

            // A category takes the place of a search, and the field shows it.
            d.click(GEAR);
            d.click(SEARCH);
            d.type_text("claude");
            show(&mut d, "Log");
            assert!(cleared(&mut d));
            assert_eq!(chosen(&mut d), Some("Log"));

            // The Agents page is found by what it sets up.
            d.click(SEARCH);
            d.type_text("skill");
            assert_eq!(drawn(&d.capture(), "settings.row:"), ["skills.open"]);
            d.keys("escape");

            // A shortcut is found by its keys and stays while it gets others.
            d.click(SEARCH);
            d.type_text("ctrl+shift+p");
            let found = ["keys.scroll.page_up", "keys.scroll.page_down", "keys.palette.open"];
            assert_eq!(drawn(&d.capture(), "settings.row:"), found);
            d.click(PALETTE);
            d.keys("ctrl-shift-y");
            assert_eq!(label(&mut d, PALETTE), "Ctrl+Shift+Y");
            assert_eq!(focus(&mut d).as_deref(), Some(PALETTE));
            assert_eq!(drawn(&d.capture(), "settings.row:"), found);
        },
    );
}

/// The parts of the page above the rows and the rows in view stay inside it, apart from each other.
fn assert_apart(shot: &Shot, what: &str) {
    let above = ["settings.title", SEARCH];
    let ids = shot
        .ids
        .iter()
        .filter(|b| above.contains(&b.id.as_str()) || b.id.starts_with("settings.category:"));
    let mut parts: Vec<_> = ids.collect();
    parts.push(shot.id("settings.body").expect("the rows"));
    // Beside the rows or behind them, the version is in one of the two alone; behind them it scrolls with them.
    let rows = parts[parts.len() - 1].bounds;
    let behind = |about: &Rect| rows.contains(&Rect { h: 0.0, ..*about });
    parts.extend(shot.id("settings.about").filter(|b| b.visible && !behind(&b.bounds)));
    let page = shot.bounds_of("settings.page");
    // A bar above the page can make it too low for the list and the version, whose column scrolls then.
    let scrolls = shot.has_id("settings.side.scrollbar.thumb");
    let in_column = |id: &str| id.starts_with("settings.category:") || id == "settings.about";
    for (i, a) in parts.iter().enumerate() {
        let whole = a.visible && page.contains(&a.bounds);
        assert!(whole || scrolls && in_column(&a.id), "{what}: {a:?} in {page:?}");
        for b in &parts[i + 1..] {
            let (a, b) = (a.bounds, b.bounds);
            let apart = a.right() <= b.x || b.right() <= a.x || a.bottom() <= b.y || b.bottom() <= a.y;
            assert!(apart, "{what}: {a:?} {b:?}");
        }
    }
    let body = shot.bounds_of("settings.body");
    // A mistake in the file stands above both columns, or scrolls with the rows.
    if let Some(broken) = shot.id("settings.broken").map(|b| b.bounds) {
        let beside = shot.bounds_of("settings.categories").right() <= body.x;
        let above = broken.bottom() <= body.y && broken.y >= shot.bounds_of("settings.title").bottom();
        assert!(
            if beside { above } else { body.contains(&broken) },
            "{what}: {broken:?} {body:?}"
        );
    }
    let prefixes = [
        "settings.row:",
        "settings.control:",
        "settings.choice.",
        "settings.unbind:",
        "settings.reset:",
        "settings.server.",
        "settings.group:",
    ];
    for prefix in prefixes {
        for b in shot.ids_matching(prefix) {
            assert!(
                b.bounds.x >= body.x && b.bounds.right() <= body.right(),
                "{what}: {b:?}"
            );
        }
    }
    // Neither do the controls of the rows, nor the rows and the headings of their groups.
    let of = |prefixes: &[&str]| -> Vec<_> { prefixes.iter().flat_map(|prefix| shot.ids_matching(prefix)).collect() };
    for parts in [
        of(&prefixes[1..]),
        of(&["settings.row:", "settings.group:", "settings.section:"]),
    ] {
        for (i, a) in parts.iter().enumerate() {
            for b in &parts[i + 1..] {
                let (id, other, a, b) = (&a.id, &b.id, a.bounds, b.bounds);
                let apart = a.right() <= b.x || b.right() <= a.x || a.bottom() <= b.y + 0.5 || b.bottom() <= a.y + 0.5;
                assert!(apart, "{what}: {id} {a:?} {other} {b:?}");
            }
        }
    }
}

/// `scenario` in windows of `sizes`: nothing overlaps, the list stands beside the rows or above them, and a whole row
/// fits.
fn fits(scenario: &str, sizes: &[(f32, f32)], beside: bool) {
    for size in sizes {
        let mut d = Scenario::new(scenario)
            .size(size.0, size.1)
            .backend(Backend::NoGpu)
            .open();
        for title in [
            "General",
            "Notifications",
            "Terminal",
            "Environments",
            "Files and changes",
            "Log",
            "Keyboard shortcuts",
        ] {
            show(&mut d, title);
            let what = format!("{scenario} {title} {size:?}");
            let shot = d.capture();
            assert_apart(&shot, &what);
            let (list, body) = (shot.bounds_of("settings.categories"), shot.bounds_of("settings.body"));
            assert_eq!(list.right() <= body.x, beside, "{what}");
            // Room for a whole row.
            assert!(body.h >= 80.0, "{what}: {body:?}");
        }
    }
}

/// AC-CONFIG-13: beside an open panel the page can be as narrow as a tab. Every control of every category is whole in its
/// row then, and apart from the others.
#[test]
fn ac_config_13_every_control_is_whole_in_the_narrowest_page() {
    case(
        "ac_config_13_every_control_is_whole_in_the_narrowest_page",
        Some("AC-CONFIG-13"),
        "s-rail-settings",
        "layout",
        || {
            for (page, categories) in [
                (124.0, &["General", "Terminal", "Environments", "Agents"][..]),
                (124.0, &["Files and changes", "Usage", "Log", "Keyboard shortcuts"]),
                (124.0, &["Notifications"]),
                (271.0, &["General", "Notifications", "Terminal"]),
            ] {
                let mut d = Scenario::new("s-rail-settings")
                    .size(45.0 + page, 2000.0)
                    .backend(Backend::NoGpu)
                    .open();
                for title in categories {
                    show(&mut d, title);
                    let shot = d.capture();
                    let row = shot.bounds_of("settings.body").inset(16.0);
                    let cells: Vec<_> = ["settings.control:", "settings.choice.", "settings.reset:"]
                        .iter()
                        .flat_map(|prefix| shot.ids_matching(prefix))
                        .map(|b| (b.id.clone(), b.bounds))
                        .collect();
                    assert!(!cells.is_empty(), "{title}: no control");
                    for (i, (id, a)) in cells.iter().enumerate() {
                        assert!(
                            a.w >= 24.0 && a.x >= row.x - 0.5 && a.right() <= row.right() + 8.5,
                            "{title} {page}: {id} {a:?} in {row:?}"
                        );
                        for (other, b) in &cells[i + 1..] {
                            let apart = a.right() <= b.x || b.right() <= a.x || a.bottom() <= b.y || b.bottom() <= a.y;
                            assert!(apart, "{title} {page}: {id} {a:?} {other} {b:?}");
                        }
                    }
                }
            }
        },
    );
}

/// AC-CONFIG-13: the files take their part of the work column away from the page too. Every control stays whole beside them.
/// A case for each `size` of the window, which starts with cores of its own.
fn whole_beside_the_files(name: &str, size: (f32, f32)) {
    case(name, Some("AC-CONFIG-13"), "s-files", "layout", || {
        let mut d = Scenario::new("s-files")
            .size(size.0, size.1)
            .backend(Backend::NoGpu)
            .open();
        d.click("rail.config");
        for title in [
            "General",
            "Terminal",
            "Files and changes",
            "Agents",
            "Keyboard shortcuts",
        ] {
            show(&mut d, title);
            let shot = d.capture();
            let edge = shot.bounds_of("files").x;
            let ids = ["settings.control:", "settings.choice.", "settings.close"];
            let cells: Vec<_> = ids.iter().flat_map(|prefix| shot.ids_matching(prefix)).collect();
            assert!(cells.len() > 1, "{title} {size:?}");
            for cell in cells {
                assert!(
                    cell.bounds.right() <= edge,
                    "{title} {size:?}: {} at {:?}",
                    cell.id,
                    cell.bounds
                );
            }
        }
    });
}

#[test]
fn ac_config_13_every_control_is_whole_beside_the_files() {
    whole_beside_the_files("ac_config_13_every_control_is_whole_beside_the_files", (1280.0, 800.0));
}

#[test]
fn ac_config_13_every_control_is_whole_beside_the_files_in_a_large_window() {
    whole_beside_the_files(
        "ac_config_13_every_control_is_whole_beside_the_files_in_a_large_window",
        (1440.0, 900.0),
    );
}

#[test]
fn ac_config_13_every_control_is_whole_beside_the_files_in_a_small_window() {
    whole_beside_the_files(
        "ac_config_13_every_control_is_whole_beside_the_files_in_a_small_window",
        (870.0, 600.0),
    );
}

/// The categories stand beside the rows while a row's controls fit beside its name. Lower than 432 the column scrolls
/// (`ac_config_13_a_bar_above_the_page_puts_nothing_out_of_reach`).
fn fits_wide_windows(scenario: &str) {
    fits(scenario, &[(1280.0, 800.0), (1029.0, 500.0), (1029.0, 432.0)], true);
}

/// Above the rows in a narrower window, down to the smallest.
fn fits_a_narrow_window(scenario: &str) {
    fits(scenario, &[(1028.0, 500.0)], false);
}

fn fits_the_smallest_window(scenario: &str) {
    let min = zookeepr_app::ui::titlebar::min_size();
    fits(scenario, &[(f32::from(min.width), f32::from(min.height))], false);
}

#[test]
fn ac_config_13_the_page_fits_wide_windows() {
    case(
        "ac_config_13_the_page_fits_wide_windows",
        Some("AC-CONFIG-13"),
        "s-rail-settings",
        "layout",
        || fits_wide_windows("s-rail-settings"),
    );
}

#[test]
fn ac_config_13_the_page_fits_narrow_windows() {
    case(
        "ac_config_13_the_page_fits_narrow_windows",
        Some("AC-CONFIG-13"),
        "s-rail-settings",
        "layout",
        || fits_a_narrow_window("s-rail-settings"),
    );
}

#[test]
fn ac_config_13_the_page_fits_the_smallest_window() {
    case(
        "ac_config_13_the_page_fits_the_smallest_window",
        Some("AC-CONFIG-13"),
        "s-rail-settings",
        "layout",
        || fits_the_smallest_window("s-rail-settings"),
    );
}

#[test]
fn ac_config_13_the_page_fits_wide_windows_over_a_broken_file() {
    case(
        "ac_config_13_the_page_fits_wide_windows_over_a_broken_file",
        Some("AC-CONFIG-13"),
        "s-settings-broken",
        "layout",
        || fits_wide_windows("s-settings-broken"),
    );
}

#[test]
fn ac_config_13_the_page_fits_narrow_windows_over_a_broken_file() {
    case(
        "ac_config_13_the_page_fits_narrow_windows_over_a_broken_file",
        Some("AC-CONFIG-13"),
        "s-settings-broken",
        "layout",
        || fits_a_narrow_window("s-settings-broken"),
    );
}

#[test]
fn ac_config_13_the_page_fits_the_smallest_window_over_a_broken_file() {
    case(
        "ac_config_13_the_page_fits_the_smallest_window_over_a_broken_file",
        Some("AC-CONFIG-13"),
        "s-settings-broken",
        "layout",
        || fits_the_smallest_window("s-settings-broken"),
    );
}

/// AC-CONFIG-20: the keys are one column, below the close button, whether a shortcut has a cross and `Reset` or not.
fn one_column(name: &str, windows: &[((f32, f32), f32)]) {
    case(name, Some("AC-CONFIG-20"), "s-settings", "layout", || {
        for &(size, scale) in windows {
            let mut d = Scenario::new("s-settings")
                .size(size.0, size.1)
                .scale(scale)
                .backend(Backend::NoGpu)
                .open();
            show(&mut d, "Keyboard shortcuts");
            let shot = d.capture();
            assert!(shot.has_id("settings.reset:keys.tab.new"));
            let what = format!("{size:?} at {scale}");
            let end = shot.bounds_of("settings.control:keys.tab.new").right();
            for b in shot.ids_matching("settings.control:keys.") {
                assert!((b.bounds.right() - end).abs() <= 1.0, "{what}: {b:?} {end}");
            }
            // The glyph of the close button is 12 px wide in the middle of 24.
            let close = shot.bounds_of("settings.close").right() - 6.0;
            assert!((close - end).abs() <= 1.0, "{what}: {close} {end}");
            let groups = drawn(&shot, "settings.group:");
            assert_eq!(groups.first().map(String::as_str), Some("Tabs"), "{what}");
        }
    });
}

#[test]
fn ac_config_20_the_keys_are_one_column() {
    one_column(
        "ac_config_20_the_keys_are_one_column",
        &[((1568.0, 853.0), 1.0), ((1029.0, 700.0), 1.0)],
    );
}

#[test]
fn ac_config_20_the_keys_are_one_column_at_twice_the_scale() {
    one_column(
        "ac_config_20_the_keys_are_one_column_at_twice_the_scale",
        &[((1280.0, 700.0), 2.0)],
    );
}

/// The cross shows with the pointer or the focus on its row, takes the shortcut away, and leaves the focus there.
#[test]
fn ac_config_20_the_cross_takes_the_shortcut_away() {
    case(
        "ac_config_20_the_cross_takes_the_shortcut_away",
        Some("AC-CONFIG-20"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over_template();
            let config = file(&mut d);
            show(&mut d, "Keyboard shortcuts");
            d.hover("settings.row:keys.tab.close");
            d.click("settings.unbind:keys.tab.close");
            assert!(config.text().contains("\n\"tab.close\" = \"none\"\n"));
            let shot = d.capture();
            assert_eq!(shot.focus(), Some("settings.control:keys.tab.close"));
            assert!(!shot.has_id("settings.unbind:keys.tab.close"));
        },
    );
}

/// The cross is not drawn on a row nobody is at.
#[test]
fn ac_config_20_the_cross_shows_at_its_row_alone() {
    case(
        "ac_config_20_the_cross_shows_at_its_row_alone",
        Some("AC-CONFIG-20"),
        "s-rail-settings",
        "interact, probe",
        || {
            let mut d = Scenario::new("s-rail-settings").open();
            show(&mut d, "Keyboard shortcuts");
            let crosses = |d: &mut Driver| -> Vec<String> {
                let shot = d.capture();
                let all = shot.ids_matching("settings.unbind:").into_iter();
                let inked = all.filter(|b| {
                    let glyph = [(b.id.as_str(), zookeepr_app::icons::Icon::Close, 12.0)];
                    b.visible && shot.icons_inked(&glyph, crate::harness::Spec::get().color("muted"))
                });
                inked.map(|b| b.id.clone()).collect()
            };
            d.hover("settings.title");
            assert!(crosses(&mut d).is_empty());
            d.hover("settings.row:keys.tab.close");
            assert_eq!(crosses(&mut d), ["settings.unbind:keys.tab.close"]);
            d.hover("settings.title");
            d.keys("tab down");
            assert_eq!(crosses(&mut d), ["settings.unbind:keys.tab.new_shell"]);
        },
    );
}

/// AC-CONFIG-20: every action has its place in one group of the shortcuts.
#[test]
fn every_action_is_in_one_group() {
    let listed: Vec<&str> = zookeepr_app::vm::settings::shortcuts::GROUPS
        .iter()
        .flat_map(|(_, ids)| ids.iter().copied())
        .collect();
    let known: std::collections::BTreeSet<&str> = zookeepr_app::ui::actions::ids().collect();
    assert_eq!(listed.iter().copied().collect::<std::collections::BTreeSet<_>>(), known);
    assert_eq!(listed.len(), known.len(), "none twice");
}
