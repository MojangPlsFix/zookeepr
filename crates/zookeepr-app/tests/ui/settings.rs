//! CONFIG area on the real root: the settings page over `config.toml` (AC-CONFIG-07 to 14); its categories and its
//! search are in `settings/shown.rs`.

mod hands;
mod hover;
mod programs;
mod servers;
mod shown;
mod sounds;
mod variables;
mod version;
mod walk;

use zookeepr_app::ui::root::RootView;
use zookeepr_app::vm::config::TEMPLATE;

use crate::config::{edit, file};
use crate::harness::{Backend, Scenario, Spec, a11y::A11yTree, case, fake_core::real_id, render::Driver};
use crate::pal;

const FONT: &str = "settings.control:terminal.font_size";
const LOGIN: &str = "settings.control:app.start_at_login";
const GEAR: &str = "rail.config";

fn read<R>(d: &mut Driver, f: impl FnOnce(&RootView, &gpui::App) -> R) -> R {
    let root = crate::tree::root_of(d);
    d.cx.update(|cx| f(root.read(cx), cx))
}

fn open(d: &mut Driver) -> bool {
    read(d, |root, _| root.settings().is_some())
}

/// The text on the control `id`.
fn label(d: &mut Driver, id: &str) -> String {
    read(d, |root, cx| {
        let page = root.settings().expect("the page").read(cx).page();
        page.cell(id).unwrap_or_else(|| panic!("no control {id}")).label.clone()
    })
}

/// No pixels: these tests press many keys and look at ids and the model.
fn scene(id: &str) -> Driver {
    Scenario::new(id).backend(Backend::NoGpu).open()
}

/// Whether the page's control `id` has the focus, asked without drawing.
fn on(d: &mut Driver, id: &str) -> bool {
    pal::focus(d, |root, window, cx| {
        let page = root.settings().map(|page| page.read(cx).focused_stop(window, cx));
        page.flatten().as_deref() == Some(id)
    })
}

fn focus(d: &mut Driver) -> Option<String> {
    d.capture().focus().map(str::to_owned)
}

/// The category `title`, by a click.
fn show(d: &mut Driver, title: &str) {
    d.click(&format!("settings.category:{title}"));
}

/// The focus on the control `id` of the category `title`, by the keyboard.
fn go_to(d: &mut Driver, title: &str, id: &str) {
    show(d, title);
    d.keys("tab home");
    for _ in 0..200 {
        if on(d, id) {
            return;
        }
        d.keys("down");
    }
    panic!("{id} is not reached with Down");
}

/// The page over the template, as after a first start.
fn over_template() -> Driver {
    let mut d = scene("s-rail-settings");
    edit(&mut d, TEMPLATE);
    d
}

#[test]
fn ac_config_07_the_gear_opens_the_page_in_the_terminals_place() {
    case(
        "ac_config_07_the_gear_opens_the_page_in_the_terminals_place",
        Some("AC-CONFIG-07"),
        "s-rail-settings",
        "layout, interact",
        || {
            let mut d = scene("s-rail-settings");
            let shot = d.capture();
            shot.assert_inside("settings.page", "term");
            assert_eq!(shot.focus(), Some(LOGIN));
            assert!(shot.has_id("tabs"), "the strip stays");
            assert!(!pal::terminal_focused(&mut d));
            // Opened with a click, Escape goes to the terminal; from the gear with the keyboard, back to the gear.
            d.keys("escape");
            assert!(!open(&mut d));
            assert!(pal::terminal_focused(&mut d));
            pal::walk_to(&mut d, GEAR);
            d.keys("enter escape");
            assert_eq!(focus(&mut d).as_deref(), Some(GEAR));
            d.keys("enter");
            assert!(open(&mut d));
            d.click(GEAR);
            assert!(!open(&mut d));

            // The palette opens it too, over it the palette works, and Escape goes to the terminal it came from.
            d.keys("escape ctrl-shift-p");
            d.type_text("open settings");
            d.keys("enter");
            assert!(open(&mut d));
            d.keys("ctrl-shift-p");
            assert!(pal::palette(&mut d).is_some());
            d.keys("escape");
            assert_eq!(focus(&mut d).as_deref(), Some(LOGIN));
            d.click("settings.close");
            assert!(pal::terminal_focused(&mut d));
        },
    );
}

/// Whatever shows a terminal takes the page away: a tab, the current one too, a chord, a worktree.
#[test]
fn ac_config_07_showing_a_terminal_closes_the_page() {
    case(
        "ac_config_07_showing_a_terminal_closes_the_page",
        Some("AC-CONFIG-07"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = scene("s-rail-settings");
            let current = format!("tabs.tab:{}", real_id("base-c3", "t_update_ui_plan"));
            let worktree = format!("panel.tree.row:{}", real_id("base-c3", "w_fix_pty"));
            for (click, keys) in [(current.as_str(), ""), ("settings.title", "ctrl-tab"), (&worktree, "")] {
                assert!(open(&mut d));
                d.click(click);
                if !keys.is_empty() {
                    d.keys(keys);
                }
                assert!(!open(&mut d), "{click} {keys}");
                assert!(!d.capture().has_id("settings.page"));
                d.click(GEAR);
            }
        },
    );
}

#[test]
fn ac_config_08_a_control_writes_its_key_and_reset_undoes_it() {
    case(
        "ac_config_08_a_control_writes_its_key_and_reset_undoes_it",
        Some("AC-CONFIG-08"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over_template();
            let config = file(&mut d);
            d.click(LOGIN);
            assert_eq!(label(&mut d, LOGIN), "On");
            let on = TEMPLATE.replace("#start_at_login = false", "start_at_login = true");
            assert_eq!(config.text(), on);
            d.click("settings.reset:app.start_at_login");
            assert_eq!(config.text(), TEMPLATE);
            assert_eq!(label(&mut d, LOGIN), "Off");
        },
    );
}

#[test]
fn ac_config_08_a_value_is_in_force_at_once_and_its_reset_leaves_the_others() {
    case(
        "ac_config_08_a_value_is_in_force_at_once_and_its_reset_leaves_the_others",
        Some("AC-CONFIG-08"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over_template();
            let config = file(&mut d);
            d.click(LOGIN);
            let on = TEMPLATE.replace("#start_at_login = false", "start_at_login = true");
            // In force at once, for the keymap and the terminals as for the file.
            let cell = read(&mut d, |root, _| root.terminal_cell());
            show(&mut d, "Terminal");
            d.click(FONT);
            d.type_text("26");
            d.keys("enter");
            assert_eq!(label(&mut d, FONT), "26 px");
            assert_eq!(focus(&mut d).as_deref(), Some(FONT));
            let larger = read(&mut d, |root, _| root.terminal_cell());
            assert!(larger > cell, "{cell:?} {larger:?}");

            d.keys("right enter");
            // The pressed Reset is gone; its row keeps the focus.
            assert_eq!(focus(&mut d).as_deref(), Some(FONT));
            assert_eq!(config.text(), on);
        },
    );
}

/// AC-CONFIG-11: a chord that shows a tab, and the window's end, take the page away in the same step: what was typed is
/// saved as when the field is left, unless it is wrong or Escape took it back.
#[test]
fn ac_config_11_a_typed_value_is_saved_when_the_page_goes() {
    case(
        "ac_config_11_a_typed_value_is_saved_when_the_page_goes",
        Some("AC-CONFIG-11"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over_template();
            let config = file(&mut d);
            let with_size = |size: &str| TEMPLATE.replace("#font_size = 13", &format!("font_size = {size}"));
            // Opened again, the page is where it was left.
            show(&mut d, "Terminal");
            for (typed, keys, size) in [
                ("20", "ctrl-tab", "20"),
                ("200", "ctrl-tab", "20"),
                ("22", "escape ctrl-tab", "20"),
            ] {
                d.click(FONT);
                d.type_text(typed);
                d.keys(keys);
                assert!(!open(&mut d), "{typed} {keys}");
                assert_eq!(config.text(), with_size(size), "{typed} {keys}");
                d.click(GEAR);
            }

            // Not saved: the page is gone, so the window says it.
            config.set_read_only(true);
            d.click(FONT);
            d.type_text("24");
            d.keys("ctrl-tab");
            assert!(
                d.text_dump()
                    .has("terminal.font_size: Not saved: the file is read-only.")
            );
            config.set_read_only(false);

            d.click(GEAR);
            d.click(FONT);
            d.type_text("26");
            let root = crate::tree::root_of(&mut d);
            d.cx.update(|cx| root.update(cx, |root, cx| root.quitting(cx)));
            assert_eq!(config.text(), with_size("26"));
            d.keys("backspace");
            d.type_text("8");
            d.cx.update(|cx| root.update(cx, |root, cx| root.detach_window(cx)));
            assert_eq!(config.text(), with_size("28"));
        },
    );
}

/// AC-CONFIG-09: nothing pretends to be saved, and an edit from outside shows on the open page.
#[test]
fn ac_config_09_a_change_that_is_not_saved_says_why() {
    case(
        "ac_config_09_a_change_that_is_not_saved_says_why",
        Some("AC-CONFIG-09"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over_template();
            let config = file(&mut d);
            config.set_read_only(true);
            d.click(LOGIN);
            assert_eq!(label(&mut d, LOGIN), "Off");
            assert_eq!(config.text(), TEMPLATE);
            let error = "settings.error:app.start_at_login";
            assert!(d.text_dump().has("Not saved: the file is read-only."));
            assert!(d.capture().has_id(error));
            config.set_read_only(false);
            d.click(LOGIN);
            assert_eq!(label(&mut d, LOGIN), "On");
            assert!(!d.capture().has_id(error));
        },
    );
}

#[test]
fn ac_config_09_a_change_is_made_to_the_file_as_it_is() {
    case(
        "ac_config_09_a_change_is_made_to_the_file_as_it_is",
        Some("AC-CONFIG-09"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over_template();
            let config = file(&mut d);
            config.put("[terminal]\nfont_size = 20\n");
            show(&mut d, "Notifications");
            d.click("settings.control:notify.asks");
            assert_eq!(config.text(), "[terminal]\nfont_size = 20\n\n[notify]\nasks = false\n");
            assert_eq!(label(&mut d, FONT), "20 px");
            assert_eq!(label(&mut d, LOGIN), "Off");

            // The switch adds to the list as the file has it, not as the page last read it.
            let arch = "settings.control:environments.hidden:wsl:Arch";
            go_to(&mut d, "Environments", arch);
            config.put("[environments]\nhidden = [\"wsl:Other\"] # mine\n");
            d.keys("enter");
            assert_eq!(
                config.text(),
                "[environments]\nhidden = [\"wsl:Other\", \"wsl:Arch\"] # mine\n"
            );
            assert_eq!(label(&mut d, arch), "Hidden");
        },
    );
}

#[test]
fn ac_config_10_a_broken_file_makes_the_page_read_only() {
    case(
        "ac_config_10_a_broken_file_makes_the_page_read_only",
        Some("AC-CONFIG-10"),
        "s-settings-broken",
        "interact",
        || {
            let mut d = scene("s-settings-broken");
            let config = file(&mut d);
            let shot = d.capture();
            assert!(shot.has_id("settings.broken") && !shot.has_id("term.banner:config"));
            assert_eq!(shot.focus(), Some("settings.control:config.open"));
            d.click(LOGIN);
            show(&mut d, "Terminal");
            d.click(FONT);
            show(&mut d, "General");
            assert_eq!(config.text(), "[terminal\n");
            edit(&mut d, "[terminal]\nfont_size = 20\n");
            assert!(!d.capture().has_id("settings.broken"));
            d.click(LOGIN);
            assert_eq!(label(&mut d, LOGIN), "On");
            // Broken while the page is open, before the app saw it.
            config.put("[terminal\n");
            d.click(LOGIN);
            assert_eq!(config.text(), "[terminal\n");
            assert!(d.capture().has_id("settings.broken"));
        },
    );
}

#[test]
fn ac_config_11_a_typed_value_is_checked_and_saved_by_enter_or_by_leaving() {
    case(
        "ac_config_11_a_typed_value_is_checked_and_saved_by_enter_or_by_leaving",
        Some("AC-CONFIG-11"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over_template();
            let config = file(&mut d);
            let error = "settings.error:terminal.font_size";
            go_to(&mut d, "Terminal", FONT);
            d.keys("enter");
            d.type_text("200");
            d.keys("enter");
            assert!(d.capture().has_id(error));
            assert_eq!(config.text(), TEMPLATE);
            // The arrows and Space are the field's; Escape leaves only the field.
            d.keys("up escape");
            assert!(open(&mut d) && !d.capture().has_id(error));
            assert_eq!(focus(&mut d).as_deref(), Some(FONT));
            assert_eq!(label(&mut d, FONT), "13 px");

            let integration = "settings.control:shell_integration.enabled";
            d.keys("space");
            d.type_text("20");
            d.click(integration);
            assert_eq!(label(&mut d, FONT), "20 px");
            assert_eq!(label(&mut d, integration), "Off");
            // Left with a wrong text: as it was.
            d.click(FONT);
            d.type_text("x");
            d.click(integration);
            assert_eq!(label(&mut d, FONT), "20 px");

            let shell = "settings.control:shell.unix";
            go_to(&mut d, "Terminal", "settings.choice.0:shell.unix");
            d.keys("right enter");
            d.type_text("/opt/a/very/long/way/to/bin/fish");
            d.keys("enter");
            assert_eq!(label(&mut d, shell), "/opt/a/…ay/to/bin/fish");
            assert!(
                config
                    .text()
                    .contains("\nunix = \"/opt/a/very/long/way/to/bin/fish\"\n")
            );
            d.keys("left enter");
            assert!(config.text().contains("\nunix = \"auto\"\n"));
        },
    );
}

#[test]
fn ac_config_12_a_shortcut_is_recorded_without_running_anything() {
    case(
        "ac_config_12_a_shortcut_is_recorded_without_running_anything",
        Some("AC-CONFIG-12"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = over_template();
            let config = file(&mut d);
            let palette = "settings.control:keys.palette.open";
            let error = "settings.error:keys.palette.open";
            go_to(&mut d, "Keyboard shortcuts", palette);
            let tabs = read(&mut d, |root, cx| root.tab_ids(cx).len());
            d.keys("enter");
            // Another action's chord names it; one no action may have says so. Neither runs nor is saved.
            for refused in ["ctrl-shift-t", "alt-f", "f5", "tab"] {
                d.keys(refused);
                assert!(d.capture().has_id(error), "{refused}");
                assert!(open(&mut d));
            }
            assert_eq!(read(&mut d, |root, cx| root.tab_ids(cx).len()), tabs);
            assert_eq!(config.text(), TEMPLATE);
            // Escape cancels the recording alone.
            d.keys("escape");
            assert!(open(&mut d) && !d.capture().has_id(error));
            assert_eq!(label(&mut d, palette), "Ctrl+Shift+P");
            d.keys("enter ctrl-shift-y");
            assert_eq!(label(&mut d, palette), "Ctrl+Shift+Y");
            assert!(pal::palette(&mut d).is_none());
            assert!(config.text().contains("\n\"palette.open\" = \"Ctrl+Shift+Y\"\n"));
            d.keys("ctrl-shift-p");
            assert!(pal::palette(&mut d).is_none(), "the old chord is free");
            d.keys("ctrl-shift-y");
            assert!(pal::palette(&mut d).is_some());
            d.keys("escape");

            d.keys("right enter");
            assert_eq!(label(&mut d, palette), "None");
            assert_eq!(focus(&mut d).as_deref(), Some(palette), "the pressed cross is gone");
            d.keys("right enter");
            assert_eq!(config.text(), TEMPLATE);
            assert_eq!(label(&mut d, palette), "Ctrl+Shift+P");

            // Another action got the chord in the file, which the app has not read since: refused, by a chord pressed and
            // by a reset, and the page waits for another one.
            let taken = "[keys]\n\"tab.new\" = \"Ctrl+Shift+J\"\n";
            d.keys("enter");
            config.put(taken);
            d.keys("ctrl-shift-j");
            assert!(d.capture().has_id(error));
            assert_eq!(config.text(), taken);
            d.keys("ctrl-shift-y");
            assert_eq!(label(&mut d, palette), "Ctrl+Shift+Y");
            let taken = "[keys]\n\"palette.open\" = \"Ctrl+Shift+Y\"\n\"tab.new\" = \"Ctrl+Shift+P\"\n";
            config.put(taken);
            d.click("settings.reset:keys.palette.open");
            assert!(d.capture().has_id(error));
            assert_eq!(config.text(), taken);
            edit(&mut d, TEMPLATE);

            // Moving away ends it: the next chord is the app's again.
            d.keys("enter");
            d.click("settings.title");
            d.click(GEAR);
            d.keys("ctrl-shift-p");
            assert!(pal::palette(&mut d).is_some());
            assert_eq!(config.text(), TEMPLATE);
        },
    );
}

#[test]
fn ac_config_13_every_control_is_reached_and_named() {
    case(
        "ac_config_13_every_control_is_reached_and_named",
        Some("AC-CONFIG-13"),
        "s-settings-small",
        "interact, a11y",
        || {
            let mut d = scene("s-settings-small");
            d.keys("escape");
            let titles = read(&mut d, |root, cx| {
                let page = root.settings().expect("the page").read(cx).page();
                page.sections.iter().map(|s| s.title).collect::<Vec<_>>()
            });
            for title in titles {
                show(&mut d, title);
                let stops = shown::stops(&mut d);
                d.click("settings.search");
                // Tab visits all of them in order, and the list follows the focus.
                for (i, stop) in stops.iter().enumerate() {
                    assert!(on(&mut d, stop), "{stop}");
                    // Laying out for a look costs more than the key: every few rows are enough to see it follow.
                    if i % 8 == 2 && stop != "settings.close" {
                        d.capture().assert_inside(stop, "settings.body");
                    }
                    d.keys("tab");
                }
            }
        },
    );
}

#[gpui::test]
fn ac_config_13_the_controls_have_roles_and_names(cx: &mut gpui::TestAppContext) {
    use std::collections::BTreeSet;
    use zookeepr_app::ui::{actions, settings::SettingsView};
    use zookeepr_app::vm::about::{About, Own, windows};
    use zookeepr_app::vm::update::{Action, Line};
    use zookeepr_app::vm::{config::Config, keymap::Keymap, settings};
    use zookeepr_proto::variables::{Secret, Variables};

    let spot = zookeepr_app::vm::variables::Spot::default();
    let titles: Vec<_> = actions::ACTIONS.iter().map(|a| (a.id, a.title)).collect();
    let page = settings::Page::build(&settings::Input {
        config: &Config::default(),
        is_set: &|_| false,
        problems: &[],
        broken: None,
        servers: &[],
        pc: Some(&[None, None]),
        distros: &["wsl:Arch".to_owned()],
        offered: &["wsl:Debian".to_owned()],
        actions: &titles,
        keymap: &Keymap::defaults(),
        version: &Line {
            newer: true,
            action: Some(Action::Update),
            checks: true,
            ..Line::development("0.1.0-alpha.6")
        },
        editor: None,
        os: zookeepr_app::vm::rail::NativeOs::Windows,
        own_notices: true,
        places: std::slice::from_ref(&spot),
        place: "",
        variables: spot.data(
            &Variables {
                everywhere: [("MY_TOKEN".to_owned(), Secret::new("hunter2"))].into(),
                ..Variables::default()
            },
            false,
        ),
        about: &About {
            own: Own {
                version: "0.1.0-alpha.6".into(),
                build: None,
                system: windows(Some("26100")),
            },
            dev: false,
            cores: Vec::new(),
        },
    });
    let named: [(&str, &[(&str, &str)]); 11] = [
        (
            "General",
            &[
                ("Start at login", "Switch"),
                ("Update now", "Button"),
                ("Check now for a newer zookeepr", "Button"),
                ("Open config file", "Button"),
            ],
        ),
        (
            "Notifications",
            &[
                ("A long command ended", "Switch"),
                ("When an agent waits for you", "ComboBox"),
                ("Play: When an agent waits for you", "Button"),
                ("Volume: 100%", "Button"),
                ("Notifications", "ComboBox"),
            ],
        ),
        ("Terminal", &[("Font size: 13 px", "Button")]),
        (
            "Environment variables",
            &[
                ("Environment variables for All terminals", "ComboBox"),
                ("Find a variable", "TextInput"),
                ("Environment variables", "ListBox"),
                ("Paste .env", "Button"),
                ("Add", "Button"),
            ],
        ),
        (
            "Programs",
            &[
                ("Find a program", "TextInput"),
                ("Programs", "ListBox"),
                ("Add", "Button"),
            ],
        ),
        ("Environments", &[("Show Arch", "Switch")]),
        (
            "Files and changes",
            &[
                ("Editor for files: Automatic", "RadioButton"),
                ("Editor for files program", "Button"),
            ],
        ),
        ("Agents", &[("Open Agents page", "Button")]),
        ("Usage", &[("Claude", "Switch")]),
        ("Log", &[("Log detail: Info", "RadioButton"), ("Show errors", "Button")]),
        (
            "Keyboard shortcuts",
            &[
                ("New tab: Ctrl+Shift+T", "Button"),
                ("Remove shortcut of New tab", "Button"),
            ],
        ),
    ];
    assert!(
        named
            .iter()
            .map(|(title, _)| *title)
            .eq(page.sections.iter().map(|s| s.title))
    );
    for (title, controls) in named {
        let page = page.clone();
        let (_, cx) = cx.add_window_view(|_, cx| SettingsView::new(page, Some(title), Default::default(), cx));
        cx.simulate_accessibility_activation();
        cx.run_until_parked();
        let json = cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window.debug_a11y_tree_json()
        });
        let json = json.expect("a tree");
        assert!(!json.contains("hunter2"), "a secret is told");
        assert_eq!(json.contains("\"hidden\""), title == "Environment variables");
        let tree = A11yTree::parse(&json).expect("parses");
        let find = |name: &str, role: &str| {
            tree.nodes
                .values()
                .any(|n| n.role == role && n.label.as_deref() == Some(name))
        };
        let page = [
            (title, "Heading"),
            ("Search settings", "TextInput"),
            ("Categories", "ListBox"),
            ("Copy version info: zookeepr 0.1.0-alpha.6 · Windows 11 26100", "Button"),
            ("Close settings", "Button"),
        ];
        for (name, role) in controls.iter().copied().chain(page) {
            assert!(find(name, role), "{title}: {role} {name}");
        }
        let options = tree.walk().into_iter().filter(|n| n.role == "ListBoxOption");
        // The page's own list of variables has one too, chosen as it is the first.
        let options: Vec<_> = options.filter(|n| n.label.as_deref() != Some("MY_TOKEN")).collect();
        assert!(
            options
                .iter()
                .filter_map(|n| n.label.as_deref())
                .eq(named.map(|(title, _)| title))
        );
        let selected: Vec<_> = options
            .iter()
            .filter(|n| n.selected)
            .map(|n| n.label.as_deref())
            .collect();
        assert_eq!(selected, [Some(title)]);
        let roles = ["Button", "Switch", "RadioButton"];
        assert!(tree.unnamed(&roles).is_empty());
        let names: Vec<_> = tree
            .walk()
            .iter()
            .filter(|n| roles.contains(&n.role.as_str()))
            .map(|n| n.label.clone())
            .collect();
        assert_eq!(
            names.iter().collect::<BTreeSet<_>>().len(),
            names.len(),
            "each name once"
        );
    }
}

fn golden(name: &str, scenario: &str) {
    case(name, Some("AC-CONFIG-14"), scenario, "golden", || {
        Scenario::new(scenario).render().golden();
    });
}

#[test]
fn ac_config_14_golden_s_settings() {
    golden("ac_config_14_golden_s_settings", "s-settings");
}

#[test]
fn ac_config_14_golden_s_settings_search() {
    golden("ac_config_14_golden_s_settings_search", "s-settings-search");
}

#[test]
fn ac_config_14_golden_s_settings_small() {
    golden("ac_config_14_golden_s_settings_small", "s-settings-small");
}

#[test]
fn ac_config_14_golden_s_settings_broken() {
    golden("ac_config_14_golden_s_settings_broken", "s-settings-broken");
}

#[test]
fn ac_config_14_golden_s_settings_record() {
    golden("ac_config_14_golden_s_settings_record", "s-settings-record");
}

#[test]
fn ac_config_14_golden_s_settings_notifications() {
    golden(
        "ac_config_14_golden_s_settings_notifications",
        "s-settings-notifications",
    );
}

#[test]
fn ac_config_14_golden_s_settings_sounds() {
    golden("ac_config_14_golden_s_settings_sounds", "s-settings-sounds");
}

/// The close button keeps its glyph under the pointer, on the hover fill.
#[test]
fn ac_config_07_the_close_button_shows_its_glyph_under_the_pointer() {
    case(
        "ac_config_07_the_close_button_shows_its_glyph_under_the_pointer",
        Some("AC-CONFIG-07"),
        "s-rail-settings",
        "interact, probe",
        || {
            let mut d = Scenario::new("s-rail-settings").open();
            d.hover("settings.close");
            let shot = d.capture();
            let glyph = [("settings.close", zookeepr_app::icons::Icon::Close, 12.0)];
            assert!(shot.icons_inked(&glyph, Spec::get().color("muted")));
        },
    );
}
