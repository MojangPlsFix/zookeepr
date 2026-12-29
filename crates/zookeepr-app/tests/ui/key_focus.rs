//! KEY area through the real root (ACCEPTANCE §KEY): the global palette and filter chords from every focus state,
//! Escape restoring the invoker, Enter in the Edit modal and in a dialog, and chords painted only where they
//! belong. (Terminal chords and dispatch order: `key.rs`, `palette.rs`; `worktree.next/prev`: `tree_actions.rs`.)
//! Also the mouse on the overlays (rows, buttons, scrims) and overlays against a session switch (AC-MODAL-29).

use std::time::{Duration, Instant};

use gpui::MouseButton;
use zookeepr_app::ui::root::RootView;
use zookeepr_app::vm::conn_state::Phase;
use zookeepr_app::vm::tree::RowKey;

use crate::conn::Home;
use crate::harness::{Backend, Scenario, case, fake_core::real_id, render::Driver, report::untimed};
use crate::menus;
use crate::pal::{
    assert_outline, current, cursor, focus, modal_focused, overlays, palette, palette_focused, terminal_focused,
    tree_focused,
};
use crate::state::{App, cli};
use crate::tree::root_of;

/// A named step: what it is, the keys that enter it, and the check that it did.
type Step = (&'static str, &'static str, fn(&mut Driver) -> bool);

fn filter_focused(driver: &mut Driver) -> bool {
    focus(driver, |r, window, cx| r.projects().read(cx).filter_focused(window, cx))
}

/// AC-KEY-06: `Ctrl+Shift+P` opens the palette and `Ctrl+Shift+S` focuses the panel filter from the terminal, the
/// tree, the filter and the open palette.
#[test]
fn ac_key_06_palette_and_filter_chords_from_any_focus() {
    case(
        "ac_key_06_palette_and_filter_chords_from_any_focus",
        Some("AC-KEY-06"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            // Each state is entered from the terminal: (name, keys, check).
            let states: [Step; 4] = [
                ("terminal", "", terminal_focused),
                ("tree", "ctrl-shift-e", tree_focused),
                ("filter", "ctrl-shift-s", filter_focused),
                ("palette", "ctrl-shift-p", palette_focused),
            ];
            for (name, enter, check) in states {
                for (chord, want) in [("ctrl-shift-p", "palette"), ("ctrl-shift-s", "filter")] {
                    if !enter.is_empty() {
                        d.keys(enter);
                    }
                    assert!(check(&mut d), "{name}: entered");
                    d.keys(chord);
                    match want {
                        "palette" => {
                            assert!(palette(&mut d).is_some(), "{name}: {chord} opens the palette");
                            assert!(palette_focused(&mut d), "{name}: the palette has focus");
                        }
                        _ => {
                            assert_eq!(
                                overlays(&mut d),
                                (false, false, false),
                                "{name}: {chord} closes overlays"
                            );
                            assert!(filter_focused(&mut d), "{name}: {chord} focuses the filter");
                        }
                    }
                    // Back to the terminal for the next pair.
                    d.keys("escape");
                    if !terminal_focused(&mut d) {
                        d.keys("escape");
                    }
                    assert!(terminal_focused(&mut d), "{name}/{chord}: back at the terminal");
                }
            }
        },
    );
}

/// AC-KEY-17: a press on a button of the rail leaves the keys where they are, and so does what it opened once it closes, or
/// a press that slides off it: the next word typed reaches the shell and no button.
#[test]
fn ac_key_17_the_rail_by_pointer_keeps_no_keys() {
    case(
        "ac_key_17_the_rail_by_pointer_keeps_no_keys",
        Some("AC-KEY-17"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let _updates = crate::update::watch(&mut d, crate::update::offer(), None, true);
            crate::update::until(&mut d, "the update", |d| d.capture().has_id("rail.update"));
            for id in [
                "rail.env:native",
                "rail.add",
                "rail.update",
                "rail.config",
                "rail.search",
            ] {
                if id == "rail.search" {
                    d.keys("ctrl-shift-b");
                }
                d.capture();
                let (x, y) = d.hold(id);
                d.drag_to((x + 300.0, y)).release((x + 300.0, y));
                assert!(terminal_focused(&mut d), "{id}: slid off");
                d.capture();
                d.click(id);
                let opened = !terminal_focused(&mut d);
                assert_eq!(opened, id != "rail.env:native", "{id}: it opened");
                if opened {
                    d.keys("escape");
                }
                assert!(terminal_focused(&mut d), "{id}: closed");
            }
        },
    );
}

/// AC-KEY-17: no press takes the keys from the terminal: on nothing that can be clicked in `scene`, `more` shown on hover
/// too, nor on an empty place. The press slides off, so that nothing is run.
fn no_press_takes_the_keys(name: &str, scene: &str, hover: Option<&str>, known: &[&str]) {
    case(name, Some("AC-KEY-17"), scene, "interact", || {
        let mut d = Scenario::new(scene).open();
        if let Some(row) = hover {
            d.hover(&format!("panel.tree.row:{}", real_id("base-c3", row)));
        }
        let shot = d.layout();
        let pressed: Vec<_> = shot.ids.iter().filter(|b| b.visible && b.click).collect();
        for known in known {
            assert!(
                pressed.iter().any(|b| b.id.starts_with(known)),
                "{known} is not pressed"
            );
        }
        let places = pressed.iter().map(|b| (b.id.as_str(), b.bounds.center()));
        let empty = shot.bounds_of("panel");
        let empty = [("an empty place", (empty.right() - 20.0, empty.bottom() - 6.0))];
        for (id, at) in places.chain(empty) {
            for button in [MouseButton::Left, MouseButton::Right] {
                // A right click on a row, a tab or an environment opens its menu.
                if button == MouseButton::Right
                    && (id.contains(".row") || id.starts_with("rail.env") || id.starts_with("tabs.tab"))
                {
                    continue;
                }
                d.press_and_slide_off(at, button);
                assert!(terminal_focused(&mut d), "{id} {button:?}");
            }
        }
    });
}

#[test]
fn ac_key_17_no_press_in_the_window_takes_the_keys() {
    no_press_takes_the_keys(
        "ac_key_17_no_press_in_the_window_takes_the_keys",
        "c3-main",
        Some("w_fix_pty"),
        &[
            "rail.add",
            "panel.head.more",
            "panel.head.hide",
            "panel.search",
            "panel.tree.header.add",
            "panel.tree.row.actions.more.hit",
            "panel.attention.row",
            "tabs.add",
        ],
    );
}

/// AC-KEY-17: what a press opened gives the keys back to the terminal, so the next word typed reaches the shell.
#[test]
fn ac_key_17_what_a_press_in_the_panel_opened_gives_the_keys_back() {
    case(
        "ac_key_17_what_a_press_in_the_panel_opened_gives_the_keys_back",
        Some("AC-KEY-17"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let row = format!("panel.tree.row:{}", real_id("base-c3", "w_fix_pty"));
            for id in ["panel.head.more", "panel.tree.header.add", "panel.search", &row] {
                d.capture();
                if *id == row {
                    d.right_click(id);
                } else {
                    d.click(id);
                }
                assert!(
                    palette(&mut d).is_some() || menus::open(&mut d).is_some(),
                    "{id}: it opened"
                );
                d.keys("escape");
                assert!(terminal_focused(&mut d), "{id}: closed");
            }
        },
    );
}

/// AC-KEY-07: Escape closes the palette of `s-palette-empty` and returns focus to the terminal.
#[test]
fn ac_key_07_a_palette_returns_to_the_terminal() {
    case(
        "ac_key_07_a_palette_returns_to_the_terminal",
        Some("AC-KEY-07"),
        "s-palette-empty",
        "interact",
        || {
            let mut d = Scenario::new("s-palette-empty").open();
            assert!(palette_focused(&mut d));
            d.keys("escape");
            assert_eq!(overlays(&mut d), (false, false, false));
            assert!(terminal_focused(&mut d));
        },
    );
}

/// AC-KEY-07: Escape closes the Edit modal of `c3-edit-project` and returns focus to the terminal.
#[test]
fn ac_key_07_b_edit_modal_returns_to_the_terminal() {
    case(
        "ac_key_07_b_edit_modal_returns_to_the_terminal",
        Some("AC-KEY-07"),
        "c3-edit-project",
        "interact",
        || {
            let mut d = Scenario::new("c3-edit-project").open();
            assert!(modal_focused(&mut d));
            d.keys("escape");
            assert_eq!(overlays(&mut d), (false, false, false));
            assert!(terminal_focused(&mut d));
        },
    );
}

/// The core's `foreground` program of terminal `tab` (`zookeepr terminal list`).
pub(crate) fn foreground(home: &Home, tab: &str) -> Option<String> {
    let out = untimed(|| {
        std::process::Command::new(crate::harness::zookeepr_bin())
            .args(["terminal", "list"])
            .env_clear()
            .envs(home.env())
            .output()
            .expect("zookeepr terminal list")
    });
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    value["result"]
        .as_array()?
        .iter()
        .find(|t| t["id"] == tab)?
        .get("foreground")?
        .as_str()
        .map(str::to_owned)
}

/// A tab of `app` running a long foreground child, so closing it asks first (`s-confirm-shell-child`); returns once
/// the core reports the child.
fn busy_tab(app: &mut App, home: &Home) -> String {
    crate::conn::add_work_project(&home.env());
    app.wait("the project's worktree", |a| a.read(crate::conn::has_worktree));
    let before = app.read(|r, cx| r.tab_ids(cx));
    app.driver.keys("ctrl-shift-t");
    // Until the core lists it the tab is pending: wait for its real id.
    app.wait("the listed tab", |a| {
        a.read(|r, _| {
            r.active_tab()
                .is_some_and(|id| !before.iter().any(|b| b == id) && r.terminals().iter().any(|t| t.id.as_str() == id))
        })
    });
    let tab = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("tab");
    let (program, busy) = if cfg!(windows) {
        ("ping", "ping -n 600 127.0.0.1")
    } else {
        ("sleep", "sleep 600")
    };
    app.driver.type_text(busy).keys("enter");
    // That program, not any: a login shell's start-up files run programs of their own, and a close asked between
    // two of them finds the shell idle and closes without the dialog.
    app.wait(&format!("{program} in the foreground"), |_| {
        foreground(home, &tab).is_some_and(|name| name.to_ascii_lowercase().starts_with(program))
    });
    tab
}

fn dialog_open(app: &mut App) -> bool {
    app.read(|r, cx| r.dialog(cx).is_some())
}

fn connected(home: &mut Home, scenario: &str) -> App {
    let mut app = App::open(scenario, home.spec());
    app.wait("the core's welcome", |a| a.phase() == Some(Phase::Connected));
    home.pids.extend(app.read(|r, _| r.core_pid()));
    app
}

/// Asks to close `tab` and waits for the dialog (the core answers whether a child runs).
fn ask_close(app: &mut App) {
    app.driver.keys("ctrl-shift-w");
    app.wait("the close dialog", dialog_open);
}

/// AC-KEY-07: Escape closes the close-tab dialog of `s-confirm-shell-child` and returns focus to the terminal.
#[test]
fn ac_key_07_c_dialog_returns_to_the_terminal() {
    case(
        "ac_key_07_c_dialog_returns_to_the_terminal",
        Some("AC-KEY-07"),
        "s-confirm-shell-child",
        "interact",
        || {
            let mut home = untimed(Home::new);
            let mut app = connected(&mut home, "s-confirm-shell-child");
            let tab = busy_tab(&mut app, &home);
            ask_close(&mut app);
            app.driver.keys("escape");
            assert!(!dialog_open(&mut app));
            assert!(terminal_focused(&mut app.driver), "back to the terminal");
            assert!(app.read(|r, cx| r.tab_ids(cx)).contains(&tab), "the tab stays");
            app.kill_bridges();
        },
    );
}

/// AC-KEY-07: in `s-invoker-tree` every overlay opened from the focused row `w_fix_pty` (the palette; Edit project
/// through the palette; the remove dialog through Delete) returns focus to that row, with its cursor outline, on
/// Escape; nothing is renamed or removed.
#[test]
fn ac_key_07_d_overlays_return_to_the_tree_row() {
    case(
        "ac_key_07_d_overlays_return_to_the_tree_row",
        Some("AC-KEY-07"),
        "s-invoker-tree",
        "interact",
        || {
            let fix = real_id("base-c3", "w_fix_pty");
            let row = RowKey::Worktree(fix.clone());
            let mut d = Scenario::new("c3-keyboard").open();
            let name = |d: &mut Driver| {
                let root = root_of(d);
                d.cx.update(|cx| {
                    let tree = root.read(cx).projects().read(cx).tree();
                    (
                        tree.projects().len(),
                        tree.worktrees().len(),
                        tree.projects()[0].project.name.to_string(),
                    )
                })
            };
            let before = name(&mut d);
            let steps: [Step; 3] = [
                ("palette", "ctrl-shift-p", palette_focused),
                ("edit project", "ctrl-shift-p", modal_focused),
                ("remove dialog", "delete", |d| overlays(d).2),
            ];
            for (what, open, opened) in steps {
                d.keys(open);
                if what == "edit project" {
                    d.type_text("edit project").keys("enter");
                }
                assert!(opened(&mut d), "{what} opened from the row");
                d.keys("escape");
                assert_eq!(overlays(&mut d), (false, false, false), "{what}: closed");
                assert!(tree_focused(&mut d), "{what}: focus back on the tree");
                assert_eq!(cursor(&mut d), Some(row.clone()), "{what}: on w_fix_pty");
                assert_outline(&d.capture(), &fix);
            }
            assert_eq!(name(&mut d), before, "no rename and no remove reached the core");
            assert!(current(&mut d).is_some());
        },
    );
}

/// AC-KEY-08: Enter saves the Edit modal (`c3-edit-project`): the new name reaches the core.
#[test]
fn ac_key_08_a_enter_saves_the_edit_modal() {
    case(
        "ac_key_08_a_enter_saves_the_edit_modal",
        Some("AC-KEY-08"),
        "c3-edit-project",
        "interact",
        || {
            let mut home = untimed(Home::new);
            let mut app = connected(&mut home, "c3-edit-project");
            let dir = home.root.join("zookeepr");
            std::fs::create_dir_all(&dir).expect("project dir");
            cli(&home, &["project", "add", dir.to_str().expect("utf-8"), "--folder"]);
            app.wait("the project", |a| {
                a.read(|r, cx| !r.projects().read(cx).tree().projects().is_empty())
            });
            let project = app.read(|r, cx| r.projects().read(cx).tree().projects()[0].project.id.to_string());
            let root = app.root.clone();
            let opened = app
                .driver
                .cx
                .update_window(app.driver.window, |_, window, cx| {
                    root.update(cx, |r: &mut RootView, cx| {
                        r.open_edit("project.rename", &RowKey::Project(project.clone()), window, cx)
                    })
                })
                .expect("window open");
            assert!(opened, "the Edit modal opened");
            assert!(modal_focused(&mut app.driver));
            app.driver.keys("ctrl-a").type_text("owl-nest").keys("enter");
            assert_eq!(
                overlays(&mut app.driver),
                (false, false, false),
                "Enter closed the modal"
            );
            app.wait("the saved name", |a| {
                a.read(|r, cx| r.projects().read(cx).tree().projects()[0].project.alias.as_deref() == Some("owl-nest"))
            });
            app.kill_bridges();
        },
    );
}

/// AC-KEY-08: Enter in a dialog activates the focused button: `Cancel` by default (the tab stays), the red
/// button once focus moved to it (the tab closes).
#[test]
fn ac_key_08_b_enter_activates_the_focused_dialog_button() {
    case(
        "ac_key_08_b_enter_activates_the_focused_dialog_button",
        Some("AC-KEY-08"),
        "s-confirm-shell-child",
        "interact",
        || {
            let mut home = untimed(Home::new);
            let mut app = connected(&mut home, "s-confirm-shell-child");
            let tab = busy_tab(&mut app, &home);
            ask_close(&mut app);
            app.driver.keys("enter");
            assert!(!dialog_open(&mut app), "Enter resolved the dialog");
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(50) {
                app.driver.frame();
            }
            assert!(
                app.read(|r, cx| r.tab_ids(cx)).contains(&tab),
                "Cancel was the default: the tab stays"
            );
            ask_close(&mut app);
            app.driver.keys("tab enter");
            assert!(!dialog_open(&mut app));
            app.wait("the tab closed", |a| !a.read(|r, cx| r.tab_ids(cx)).contains(&tab));
            app.kill_bridges();
        },
    );
}

/// `[A-Za-z]+\+…`: a chord such as `Ctrl+Shift+N`.
fn is_chord(text: &str) -> bool {
    ["Ctrl+", "Alt+", "Shift+", "Super+", "Cmd+", "Win+"]
        .iter()
        .any(|m| text.contains(m))
}

/// AC-KEY-14 on `scenario`: every painted string with a chord is the chord of a palette action row. Returns the
/// painted strings.
fn chords_only_on_palette_rows(scenario: &str) -> Vec<String> {
    // A scene another case rendered without a palette allows no chord: its shot's text is read as is. Otherwise the
    // allowed chords are the open palette's rows'.
    let shared = Scenario::new(scenario)
        .cached()
        .filter(|shot| !shot.ids.iter().any(|b| b.id.starts_with("palette.")));
    let (allowed, painted): (Vec<String>, _) = match shared {
        Some(shot) => (Vec::new(), shot.text().strings()),
        None => {
            let mut d = Scenario::new(scenario).open();
            let allowed = palette(&mut d)
                .map(|p| {
                    p.items()
                        .iter()
                        .filter_map(|i| i.chord.map(|c| c.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            (allowed, d.text_dump().strings())
        }
    };
    let stray: Vec<&String> = painted.iter().filter(|s| is_chord(s) && !allowed.contains(s)).collect();
    assert!(
        stray.is_empty(),
        "{scenario}: chords outside palette rows and tooltips: {stray:?}"
    );
    painted
}

#[test]
fn ac_key_14_a_no_stray_chords_in_c3_scenes() {
    case(
        "ac_key_14_a_no_stray_chords_in_c3_scenes",
        Some("AC-KEY-14"),
        "c3-main, c3-filter, c3-collapsed, c3-keyboard",
        "text",
        || {
            for scenario in ["c3-main", "c3-filter", "c3-collapsed", "c3-keyboard"] {
                chords_only_on_palette_rows(scenario);
            }
        },
    );
}

#[test]
fn ac_key_14_b_no_stray_chords_in_edit_scenes() {
    case(
        "ac_key_14_b_no_stray_chords_in_edit_scenes",
        Some("AC-KEY-14"),
        "c3-rename, c3-edit-project, c3-edit-worktree",
        "text",
        || {
            for scenario in ["c3-rename", "c3-edit-project", "c3-edit-worktree"] {
                chords_only_on_palette_rows(scenario);
            }
        },
    );
}

#[test]
fn ac_key_14_d_no_stray_chords_in_custom_edit_scenes() {
    case(
        "ac_key_14_d_no_stray_chords_in_custom_edit_scenes",
        Some("AC-KEY-14"),
        "c3-edit-custom-icon, c3-edit-custom-color",
        "text",
        || {
            for scenario in ["c3-edit-custom-icon", "c3-edit-custom-color"] {
                chords_only_on_palette_rows(scenario);
            }
        },
    );
}

#[test]
fn ac_key_14_c_chords_only_on_palette_action_rows_in_f3_scenes() {
    case(
        "ac_key_14_c_chords_only_on_palette_action_rows_in_f3_scenes",
        Some("AC-KEY-14"),
        "f3-palette, f3-empty",
        "text",
        || {
            // The f3-palette chords are painted (the allowance is used, not vacuous).
            let painted = chords_only_on_palette_rows("f3-palette");
            assert!(painted.iter().any(|s| s == "Ctrl+Shift+N"), "{painted:?}");
            chords_only_on_palette_rows("f3-empty");
        },
    );
}

#[test]
fn ac_key_14_e_no_stray_chords_in_f3_new_worktree() {
    // One test per palette scene: each opens its own app for the palette's rows (`limits.max_test_ms`).
    case(
        "ac_key_14_e_no_stray_chords_in_f3_new_worktree",
        Some("AC-KEY-14"),
        "f3-new-worktree",
        "text",
        || {
            chords_only_on_palette_rows("f3-new-worktree");
        },
    );
}

#[test]
fn ac_key_14_f_no_stray_chords_in_f3_reuse() {
    case(
        "ac_key_14_f_no_stray_chords_in_f3_reuse",
        Some("AC-KEY-14"),
        "f3-reuse",
        "text",
        || {
            chords_only_on_palette_rows("f3-reuse");
        },
    );
}

/// AC-MODAL-29 (derived), AC-A11Y-06: the mouse works on the real root's overlays. A click on a palette row chooses
/// it as Enter does (`Remove worktree…` opens its dialog), a dialog button resolves the dialog, and a press on a
/// scrim only closes its overlay: `panel.search` under it does not open the search.
#[test]
fn ac_modal_29_d_overlays_take_the_mouse() {
    case(
        "ac_modal_29_d_overlays_take_the_mouse",
        Some("AC-MODAL-29"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").backend(Backend::NoGpu).open();
            let remove_dialog = |d: &mut Driver| {
                d.keys("ctrl-shift-p").type_text("remove worktree");
                d.click("palette.row:worktree.remove");
                assert_eq!(
                    overlays(d),
                    (false, false, true),
                    "the row click opened the remove dialog"
                );
            };
            remove_dialog(&mut d);
            d.click("dialog.btn:cancel");
            assert_eq!(overlays(&mut d), (false, false, false), "Cancel closed the dialog");
            d.keys("ctrl-shift-p");
            d.click("panel.search");
            assert_eq!(
                overlays(&mut d),
                (false, false, false),
                "the palette scrim took the press"
            );
            remove_dialog(&mut d);
            d.click("panel.search");
            assert_eq!(
                overlays(&mut d),
                (false, false, false),
                "the dialog scrim took the press"
            );
        },
    );
}

/// AC-MODAL-29 (derived): a dialog belongs to the session it was opened in. A command (`zookeepr terminal new --focus`)
/// changes neither; when its tab closes, it closes as Cancel and sends nothing.
#[test]
fn ac_modal_29_e_a_session_switch_cancels_the_dialog() {
    case(
        "ac_modal_29_e_a_session_switch_cancels_the_dialog",
        Some("AC-MODAL-29"),
        "s-confirm-shell-child",
        "interact",
        || {
            let mut home = untimed(Home::new);
            let mut app = connected(&mut home, "s-confirm-shell-child");
            let tab = busy_tab(&mut app, &home);
            ask_close(&mut app);
            // Re-adding the project returns it unchanged (AC-CLI-19); the new tab opens in its worktree.
            let work = crate::conn::add_work_project(&home.env());
            app.driver.advance(std::time::Duration::from_secs(2));
            // The command waits for the app's answer, so the app goes on meanwhile.
            std::thread::scope(|scope| {
                let asked = scope.spawn(|| cli(&home, &["terminal", "new", "--focus", "--cwd", &work]));
                app.wait("the command's answer", |_| asked.is_finished());
            });
            app.wait("the new tab", |a| a.read(|r, cx| r.tab_ids(cx).len() == 2));
            app.driver.advance(std::time::Duration::from_secs(2));
            assert!(dialog_open(&mut app), "the question stays");
            assert_eq!(app.read(|r, _| r.active_tab().map(str::to_owned)).as_ref(), Some(&tab));
            cli(&home, &["terminal", "close", &tab]);
            app.wait("the closed tab", |a| !a.read(|r, cx| r.tab_ids(cx)).contains(&tab));
            assert!(!dialog_open(&mut app), "the dialog went with its tab");
            app.kill_bridges();
        },
    );
}
