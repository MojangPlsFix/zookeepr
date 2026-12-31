//! The user's own programs (`[[programs]]`, AC-TABS-29, AC-TABS-30) against a real core.

use zookeepr_app::ui::window::AppConfig;
use zookeepr_app::vm::config::Trigger;
use zookeepr_proto::model::{Icon, Style};

use crate::conn::{App, Home};
use crate::harness::{Scenario, case, config::MemConfig, report::untimed};
use crate::root_wiring::through_root::config;

/// The open list, menu or palette: its rows as `id Shortcut` and the marked one's id.
fn list(app: &mut App) -> Option<(Vec<String>, String)> {
    app.read(|r, cx| {
        let (items, marked) = match (r.menu(), r.palette()) {
            (Some(menu), _) => (menu.read(cx).items(), Some(menu.read(cx).marked())),
            (None, Some(palette)) => (palette.read(cx).palette().items(), None),
            (None, None) => return None,
        };
        let chord = |c: Option<_>| c.map_or(String::new(), |c: zookeepr_app::vm::keymap::Chord| format!(" {c}"));
        let rows = items.iter().map(|i| format!("{}{}", i.id, chord(i.chord)));
        let marked = marked.map(|at| items[at].id.to_string()).unwrap_or_default();
        Some((rows.collect(), marked))
    })
}

/// A project's window over a config with the programs `Mine`, which prints `own $HOME x`, and `Gone`, which is not
/// installed. The home comes last, so the app goes before it.
fn with_own_programs() -> (App, MemConfig, Home) {
    // One word with spaces and a variable, which a shell in between would have split and replaced.
    let command = if cfg!(windows) {
        r#"["cmd.exe", "/d", "/c", "echo own $HOME x&pause"]"#
    } else {
        r#"["sh", "-c", "printf '%s\\n' \"$1\"; exec cat", "sh", "own $HOME x"]"#
    };
    let text = format!(
        "[[programs]]\nname = \"Mine\"\ncommand = {command}\n\
         [[programs]]\nname = \"Gone\"\ncommand = \"zk-no-such-program --flag\"\n\
         [keys]\n\"program.Mine\" = \"Ctrl+Shift+6\"\n"
    );
    let file = MemConfig::new(&text);
    let mut home = Home::new();
    let mut app = App::open_with_config(&home, Some(config(&file, Vec::new())));
    untimed(|| app.connected(&mut home));
    app.in_project();
    (app, file, home)
}

fn question(app: &mut App) -> String {
    app.wait("the question", |a| a.read(|r, cx| r.dialog(cx).is_some()));
    app.read(|r, cx| r.dialog(cx).expect("the question").body.clone())
}

/// AC-TABS-13, AC-TABS-39, AC-PROJ-10: a program of a tab of its own is asked about by every way that ends it, as one that
/// runs in a shell is, and not by the title it gave its tab.
#[test]
fn an_own_program_is_asked_about_before_it_ends() {
    let (mut app, _file, home) = with_own_programs();
    app.driver.keys("ctrl-shift-6");
    runs(&mut app, 1);
    let own = tabs(&mut app).remove(0);
    let asks = "Mine is still running in work. Closing the tab stops it.";
    let ways: [&dyn Fn(&mut App); 3] = [
        &|a| {
            a.driver.keys("ctrl-shift-w");
        },
        &|a| {
            a.driver.click(&format!("tabs.tab.close:{own}"));
        },
        &|a| {
            a.driver.middle_click(&format!("tabs.tab:{own}"));
        },
    ];
    for way in ways {
        way(&mut app);
        assert_eq!(question(&mut app), asks);
        app.driver.keys("escape");
        assert_eq!(tabs(&mut app).len(), 1);
    }

    // The one of a command, beside another tab, and of a project that goes.
    let cwd = app.read(|r, _| r.terminals()[0].worktree.clone());
    let more = ["terminal", "new", "--cwd", &cwd, "--"];
    let command: &[&str] = if cfg!(windows) {
        &["cmd.exe", "/d", "/k", "echo up"]
    } else {
        &["sh", "-c", "printf '\\033]0;~/s/shop\\007'; exec cat"]
    };
    app.cli(&home, &[&more[..], command].concat());
    let name = if cfg!(windows) { "cmd" } else { "sh" };
    app.wait("the command's tab", |a| tabs(a).len() == 2);
    app.new_tab_by_and_run("ctrl-shift-1", "echo shell", "shell");
    let run = |app: &mut App, action: &str| {
        let (root, window) = (app.root.clone(), app.driver.window);
        let ran = app.driver.cx.update_window(window, |_, window, cx| {
            root.update(cx, |r, cx| r.hand(cx).run_action(action, window, cx))
        });
        assert!(ran.expect("the window"), "{action}");
    };
    run(&mut app, "tab.close_others");
    assert_eq!(
        question(&mut app),
        format!("Mine and {name} are still running in work. Closing the tabs stops them.")
    );
    app.driver.keys("escape");
    run(&mut app, "project.remove");
    assert!(question(&mut app).contains("leaves the list"));
    app.driver.keys("tab enter");
    app.wait("the second question", |a| {
        a.read(|r, cx| r.dialog(cx).is_some_and(|d| d.body.contains("still running")))
    });
    assert!(question(&mut app).starts_with("Mine is still running in work."));
    app.driver.keys("escape");
    assert_eq!(tabs(&mut app).len(), 3);

    // The core that takes the terminals over has the name too, and the tab shows it.
    drop(app);
    home.restart_core();
    let list = home.cli(&["terminal", "list"], &[]);
    let of = |key: &str| list.as_array().expect("tabs")[0][key].clone();
    assert_eq!((of("running"), of("program")), (true.into(), "Mine".into()), "{list}");
    assert_eq!(of("title"), "Mine", "{list}");
    assert_eq!(of("file"), name, "{list}");
}

fn tabs(app: &mut App) -> Vec<String> {
    app.read(|r, cx| r.tab_ids(cx))
}

/// Waits for `Mine`'s output in the shown tab, the `count`th.
fn runs(app: &mut App, count: usize) {
    app.wait("the program in a tab of its own", |a| {
        a.read(|r, cx| r.tab_ids(cx)).len() == count
            && a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == "own $HOME x"))
    });
}

/// AC-TABS-29: the menu opens for a shell and the user's programs; a row, the palette and a shortcut each start the
/// command as it is written; a program that is not there says so and leaves the tabs as they were; the file applies to
/// an open menu.
#[test]
fn ac_tabs_29_an_own_program_starts_from_the_menu() {
    case(
        "ac_tabs_29_an_own_program_starts_from_the_menu",
        Some("AC-TABS-29"),
        "s-own-programs",
        "interact",
        || {
            let (mut app, _file, _home) = with_own_programs();
            assert_eq!(tabs(&mut app).len(), 0);

            app.driver.keys("ctrl-shift-t");
            let rows = [
                "harness:shell Ctrl+Shift+1",
                "program:Mine Ctrl+Shift+6",
                "program:Gone",
            ];
            let (shown, selected) = list(&mut app).expect("the menu");
            assert_eq!(selected, "harness:shell");
            assert_eq!(shown, rows);
            app.driver.keys("down enter");
            runs(&mut app, 1);

            // The one started last is chosen.
            app.driver.keys("ctrl-shift-t");
            assert_eq!(list(&mut app).expect("the menu").1, "program:Mine");
        },
    );
}

#[test]
fn ac_tabs_29_the_shortcut_starts_an_own_program_and_a_missing_one_says_so() {
    case(
        "ac_tabs_29_the_shortcut_starts_an_own_program_and_a_missing_one_says_so",
        Some("AC-TABS-29"),
        "s-own-programs",
        "interact",
        || {
            let (mut app, _file, _home) = with_own_programs();
            app.driver.keys("ctrl-shift-6");
            assert_eq!(list(&mut app), None, "the shortcut asks nothing");
            runs(&mut app, 1);

            // The one that is not installed gives its tab up again.
            let (before, active) = (tabs(&mut app), app.read(|r, _| r.active_tab().map(str::to_owned)));
            app.driver.keys("ctrl-shift-t down down enter");
            app.wait("why it did not start", |a| a.read(|r, _| r.notice().is_some()));
            assert_eq!(
                app.read(|r, _| r.notice().map(|n| n.text.clone())).as_deref(),
                Some("Could not open the terminal: zk-no-such-program: command not found.")
            );
            assert_eq!(tabs(&mut app), before);
            assert_eq!(app.read(|r, _| r.active_tab().map(str::to_owned)), active);
        },
    );
}

/// AC-TABS-49: the tab of a program has its look from the first frame on, and keeps it when the entry goes.
#[test]
fn a_tab_looks_as_its_program_did_when_it_started() {
    let (mut app, file, _home) = with_own_programs();
    let looked = file.text().replacen(
        "name = \"Mine\"",
        "name = \"Mine\"\nicon = \"md-rocket\"\ncolor = \"teal\"",
        1,
    );
    file.put(&looked);
    app.driver.cx.update(|cx| AppConfig::reload(cx, Trigger::Focus));
    app.driver.cx.run_until_parked();
    let teal = Style {
        icon: Some(Icon::Nf("md-rocket".to_owned())),
        color: Some("teal".to_owned()),
    };
    let strip = |app: &mut App| {
        let tabs = app.read(|r, cx| r.strip_tabs(cx));
        tabs.into_iter().map(|tab| tab.style).collect::<Vec<_>>()
    };
    app.driver.keys("ctrl-shift-6");
    assert_eq!(strip(&mut app), std::slice::from_ref(&teal), "before the core answered");
    runs(&mut app, 1);
    file.put("");
    app.driver.cx.update(|cx| AppConfig::reload(cx, Trigger::Focus));
    app.driver.cx.run_until_parked();
    app.driver.frame();
    assert_eq!(strip(&mut app), [teal]);
}

#[test]
fn ac_tabs_29_the_palette_starts_an_own_program() {
    case(
        "ac_tabs_29_the_palette_starts_an_own_program",
        Some("AC-TABS-29"),
        "s-own-programs",
        "interact",
        || {
            let (mut app, _file, _home) = with_own_programs();
            app.driver.keys("ctrl-shift-p");
            let (shown, _) = list(&mut app).expect("the palette");
            let shell = shown.iter().position(|row| row == "tab.new_shell Ctrl+Shift+1");
            let own = &shown[shell.expect("the shell's action") + 1..][..2];
            assert_eq!(own, ["program.Mine Ctrl+Shift+6", "program.Gone"]);
            app.driver.type_text("New Mine tab").keys("enter");
            runs(&mut app, 1);
        },
    );
}

#[test]
fn ac_tabs_29_the_file_applies_to_an_open_menu_and_the_settings_page() {
    case(
        "ac_tabs_29_the_file_applies_to_an_open_menu_and_the_settings_page",
        Some("AC-TABS-29"),
        "s-own-programs",
        "interact",
        || {
            let (mut app, file, _home) = with_own_programs();
            // Another row than the first is chosen, and it is one that goes.
            app.driver.keys("ctrl-shift-t down");
            assert_eq!(list(&mut app).expect("the menu").1, "program:Mine");
            let other = "[[programs]]\nname = \"Other\"\ncommand = \"x\"\n";
            file.put(&format!("{other}[keys]\n\"program.Other\" = \"Ctrl+Shift+7\"\n"));
            app.driver.cx.update(|cx| AppConfig::reload(cx, Trigger::Focus));
            app.driver.cx.run_until_parked();
            app.driver.frame();
            let (shown, selected) = list(&mut app).expect("the menu stays open");
            assert_eq!(shown, ["harness:shell Ctrl+Shift+1", "program:Other Ctrl+Shift+7"]);
            assert_eq!(selected, "harness:shell");

            // The settings page changes its shortcut like any action's.
            app.driver.keys("escape");
            let (root, window) = (app.root.clone(), app.driver.window);
            let opened = app.driver.cx.update_window(window, |_, window, cx| {
                root.update(cx, |r, cx| r.hand(cx).run_action("settings.open", window, cx))
            });
            assert!(opened.expect("window open"));
            let row = app.read(|r, cx| {
                let page = r.settings().expect("the page").read(cx).page().clone();
                let row = page.rows().find(|row| row.id == "keys.program.Other").cloned();
                row.map(|row| (row.title, row.keys))
            });
            assert_eq!(row, Some(("New Other tab".to_owned(), Some("Ctrl+Shift+7".to_owned()))));
        },
    );
}

#[test]
fn ac_tabs_30_golden_s_own_programs() {
    case(
        "ac_tabs_30_golden_s_own_programs",
        Some("AC-TABS-30"),
        "s-own-programs",
        "golden",
        || {
            Scenario::new("s-own-programs").render().golden();
        },
    );
}
