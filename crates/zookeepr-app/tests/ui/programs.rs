//! The user's own programs (`[[programs]]`, AC-TABS-29, AC-TABS-30) against a real core.

use zookeepr_app::ui::window::AppConfig;
use zookeepr_app::vm::config::Trigger;
use zookeepr_app::vm::palette::Mode;

use crate::conn::{App, Home};
use crate::harness::{Scenario, case, config::MemConfig};
use crate::root_wiring::through_root::config;

/// The open list: its mode, its rows as `id Shortcut` and the selected one's id.
fn list(app: &mut App) -> Option<(Mode, Vec<String>, String)> {
    app.read(|r, cx| {
        let palette = r.palette()?.read(cx).palette().clone();
        let chord = |c: Option<_>| c.map_or(String::new(), |c: zookeepr_app::vm::keymap::Chord| format!(" {c}"));
        let rows = palette.items().iter().map(|i| format!("{}{}", i.id, chord(i.chord)));
        let selected = palette.selected().map(|i| i.id.to_string()).unwrap_or_default();
        Some((palette.mode().clone(), rows.collect(), selected))
    })
}

/// AC-TABS-29: the menu opens for a shell and the user's programs; a row, the palette and a shortcut each start the
/// command as it is written; a program that is not there says so and leaves the tabs as they were; the file applies to
/// an open menu.
#[test]
fn ac_tabs_29_own_programs_start_from_the_menu_the_palette_and_a_shortcut() {
    case(
        "ac_tabs_29_own_programs_start_from_the_menu_the_palette_and_a_shortcut",
        Some("AC-TABS-29"),
        "s-own-programs",
        "interact",
        || {
            // Quotes, a variable and a pipe that a shell in between would have changed.
            let command = if cfg!(windows) {
                r#"["powershell.exe", "-NoLogo", "-NoProfile", "-Command", "Write-Output ('own ' + '$HOME | x'); $null = Read-Host"]"#
            } else {
                r#"["sh", "-c", "printf '%s\\n' \"$1\"; exec cat", "sh", "own $HOME | x"]"#
            };
            let text = format!(
                "[[programs]]\nname = \"Mine\"\ncommand = {command}\n\
                 [[programs]]\nname = \"Gone\"\ncommand = \"zk-no-such-program --flag\"\n\
                 [keys]\n\"program.Mine\" = \"Ctrl+Shift+6\"\n"
            );
            let file = MemConfig::new(&text);
            let mut home = Home::new();
            let mut app = App::open_with_config(&home, Some(config(&file, Vec::new())));
            app.connected(&mut home);
            app.in_project();
            let tabs = |app: &mut App| app.read(|r, cx| r.tab_ids(cx));
            let runs = |app: &mut App, count: usize| {
                app.wait("the program in a tab of its own", |a| {
                    a.read(|r, cx| r.tab_ids(cx)).len() == count
                        && a.screen()
                            .is_some_and(|s| s.lines().any(|l| l.trim() == "own $HOME | x"))
                });
            };
            assert_eq!(tabs(&mut app).len(), 0);

            app.driver.keys("ctrl-shift-t");
            let rows = [
                "harness:shell Ctrl+Shift+1",
                "program:Mine Ctrl+Shift+6",
                "program:Gone",
            ];
            let (mode, shown, selected) = list(&mut app).expect("the menu");
            assert_eq!((mode, selected.as_str()), (Mode::NewTab, "harness:shell"));
            assert_eq!(shown, rows);
            app.driver.keys("down enter");
            runs(&mut app, 1);

            app.driver.keys("ctrl-shift-6");
            assert_eq!(list(&mut app), None, "the shortcut asks nothing");
            runs(&mut app, 2);

            // The one started last is chosen; the one that is not installed gives its tab up again.
            app.driver.keys("ctrl-shift-t");
            assert_eq!(list(&mut app).expect("the menu").2, "program:Mine");
            let (before, active) = (tabs(&mut app), app.read(|r, _| r.active_tab().map(str::to_owned)));
            app.driver.keys("down enter");
            app.wait("why it did not start", |a| a.read(|r, _| r.notice().is_some()));
            assert_eq!(
                app.read(|r, _| r.notice().map(|n| n.text.clone())).as_deref(),
                Some("Could not open the terminal: zk-no-such-program: command not found")
            );
            assert_eq!(tabs(&mut app), before);
            assert_eq!(app.read(|r, _| r.active_tab().map(str::to_owned)), active);

            app.driver.keys("ctrl-shift-p");
            let (_, shown, _) = list(&mut app).expect("the palette");
            let shell = shown.iter().position(|row| row == "tab.new_shell Ctrl+Shift+1");
            let own = &shown[shell.expect("the shell's action") + 1..][..2];
            assert_eq!(own, ["program.Mine Ctrl+Shift+6", "program.Gone"]);
            app.driver.type_text("New Mine tab").keys("enter");
            runs(&mut app, 3);

            app.driver.keys("ctrl-shift-t");
            let other = "[[programs]]\nname = \"Other\"\ncommand = \"x\"\n";
            file.put(&format!("{other}[keys]\n\"program.Other\" = \"Ctrl+Shift+7\"\n"));
            app.driver.cx.update(|cx| AppConfig::reload(cx, Trigger::Focus));
            app.driver.cx.run_until_parked();
            app.driver.frame();
            let (_, shown, selected) = list(&mut app).expect("the menu stays open");
            assert_eq!(shown, ["harness:shell Ctrl+Shift+1", "program:Other Ctrl+Shift+7"]);
            assert_eq!(selected, "harness:shell");

            // The settings page changes its shortcut like any action's.
            app.driver.keys("escape");
            let (root, window) = (app.root.clone(), app.driver.window);
            let opened = app.driver.cx.update_window(window, |_, window, cx| {
                root.update(cx, |r, cx| r.run_action("settings.open", window, cx))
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
