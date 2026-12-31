//! The small menu of what the user points at, for the tests that open one.

use zookeepr_app::ui::root::RootView;

use crate::harness::render::Driver;

/// The rows of the open menu, id and title, and the marked one's id; `None` without a menu.
pub(crate) fn open(d: &mut Driver) -> Option<(Vec<(String, String)>, String)> {
    d.cx.update_window(d.window, |view, _, cx| {
        let root = view.downcast::<RootView>().expect("a RootView");
        let menu = root.read(cx).menu()?.read(cx);
        let rows = menu.items().iter();
        let rows: Vec<_> = rows.map(|item| (item.id.to_string(), item.title.to_string())).collect();
        let marked = rows[menu.marked()].0.clone();
        Some((rows, marked))
    })
    .expect("a window")
}

pub(crate) fn ids(d: &mut Driver) -> Vec<String> {
    open(d).expect("a menu").0.into_iter().map(|(id, _)| id).collect()
}

pub(crate) fn titles(d: &mut Driver) -> Vec<String> {
    open(d).expect("a menu").0.into_iter().map(|(_, title)| title).collect()
}

/// Chooses the row `id` of the open menu.
pub(crate) fn choose(d: &mut Driver, id: &str) {
    d.click(&format!("menu.row:{id}"));
}

mod itself {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    use gpui::{AppContext as _, Context, IntoElement, MouseButton, Render, Window, div};

    use zookeepr_app::vm::palette::Mode;

    use super::{choose, ids, open, titles};
    use crate::harness::fake_core::real_id;
    use crate::harness::ids::Rect;
    use crate::harness::render::Driver;
    use crate::harness::{Backend, Scenario, Spec, case};
    use crate::narrow::resize_to;
    use crate::pal::{overlays, terminal_focused, walk_to};
    use crate::tree::root_of;

    /// Another app's window.
    struct Other;

    impl Render for Other {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    fn c3() -> Driver {
        Scenario::new("c3-main").open()
    }

    fn worktree(fixture: &str) -> String {
        format!("panel.tree.row:{}", real_id("base-c3", fixture))
    }

    fn tab(fixture: &str) -> String {
        format!("tabs.tab:{}", real_id("base-c3", fixture))
    }

    /// AC-MENU-01: the menu of a tab that its core has not told about yet is named like the tab. With a core of its own, which
    /// gets that tab.
    #[test]
    fn ac_menu_01_the_menu_of_a_new_tab_has_a_name() {
        let mut home = crate::conn::Home::new();
        let mut app = crate::conn::App::open(&home);
        app.connected(&mut home);
        app.in_project();
        let root = app.root.clone();
        let d = &mut app.driver;
        // Nothing the core answers is taken until the test lets the app run on.
        d.cx.update_window(d.window, |_, window, cx| {
            root.update(cx, |root, cx| root.hand(cx).run_action("tab.new", window, cx))
        })
        .expect("a window");
        d.cx.update(|cx| {
            root.update(cx, |root, cx| {
                let ids = root.tab_ids(cx);
                let new = ids.iter().find(|id| id.starts_with("pending:"));
                root.ask_tab_menu(new.unwrap_or_else(|| panic!("no new tab: {ids:?}")), cx);
            });
        });
        assert!(open(d).is_some());
    }

    fn place(d: &mut Driver) -> Option<Rect> {
        let shot = d.capture();
        shot.has_id("menu").then(|| shot.bounds_of("menu"))
    }

    fn marked(d: &mut Driver) -> String {
        open(d).expect("a menu").1
    }

    fn selected(d: &mut Driver) -> Option<String> {
        let root = root_of(d);
        d.cx.update(|cx| {
            let tree = root.read(cx).projects().read(cx).tree();
            tree.selected_id().map(str::to_owned)
        })
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() <= 1.0
    }

    /// AC-MENU-02, AC-MENU-06: at the pointer, over a window that is not dimmed, in its own size and the short words, with
    /// what closes last; what it belongs to stays as under the pointer.
    #[test]
    fn ac_menu_02_it_opens_at_the_pointer() {
        case(
            "ac_menu_02_it_opens_at_the_pointer",
            Some("AC-MENU-02"),
            "c3-main",
            "probe, layout",
            || {
                let mut d = c3();
                let row = worktree("w_fix_pty");
                let before = d.hover(&row).capture();
                let at = before.bounds_of(&row).center();
                d.right_click(&row);
                let shot = d.capture();
                let menu = shot.bounds_of("menu");
                assert!(near(menu.x, at.0) && near(menu.y, at.1), "{menu:?} at {at:?}");
                assert_eq!(
                    titles(&mut d),
                    [
                        "Edit…",
                        "Environment variables…",
                        "Move to group…",
                        if cfg!(windows) {
                            "Show in Explorer"
                        } else {
                            "Show in file manager"
                        },
                        "Copy path",
                        "Copy branch",
                        "New worktree…",
                        "Remove…"
                    ]
                );
                let spec = Spec::get();
                let metric = |name: &str| crate::layout::metric("menu", name);
                assert!(near(menu.w, metric("min_width")), "{menu:?}");
                shot.assert_height("menu.row:worktree.rename", metric("row_height"));
                assert!(
                    near(menu.h, 8.0 * metric("row_height") + 2.0 * (metric("padding_y") + 1.0)),
                    "{menu:?}"
                );
                if shot.backend.has_pixels() {
                    // Beside the menu nothing is darker than before.
                    let term = shot.bounds_of("term");
                    let beside = Rect {
                        x: term.right() - 300.0,
                        y: term.y + 8.0,
                        w: 200.0,
                        h: 40.0,
                    };
                    shot.probe_region(beside, spec.color("bg"));
                    let held = shot.bounds_of(&row);
                    shot.probe_px((held.x + 4.0, held.y + 3.0), spec.color("fill_hover"));
                    let first = shot.bounds_of("menu.row:worktree.rename");
                    shot.probe_px((first.right() - 4.0, first.y + 4.0), spec.color("fill_selected"));
                }
                assert_eq!(overlays(&mut d), (false, false, false));
            },
        );
    }

    /// AC-MENU-02: in a small window it turns to the other side, and never leaves it; `+` has it below itself.
    #[test]
    fn ac_menu_02_it_stays_in_the_window() {
        case(
            "ac_menu_02_it_stays_in_the_window",
            Some("AC-MENU-02"),
            "c3-main",
            "layout",
            || {
                let mut d = Scenario::new("c3-main").backend(Backend::NoGpu).open();
                let (width, height) = (640.0, 360.0);
                resize_to(&mut d, (width, height));
                let shot = d.capture();
                let prefixes = [
                    "rail.env:",
                    "panel.attention.row:",
                    "panel.tree.row:",
                    "panel.agents.row:",
                    "tabs.tab:",
                ];
                let owners: Vec<String> = prefixes
                    .iter()
                    .filter_map(|prefix| {
                        shot.ids_matching(prefix)
                            .into_iter()
                            .find(|b| b.visible)
                            .map(|b| b.id.clone())
                    })
                    .collect();
                assert_eq!(owners.len(), prefixes.len(), "{owners:?}");
                for owner in owners {
                    d.capture();
                    d.right_click(&owner);
                    let menu = place(&mut d).unwrap_or_else(|| panic!("{owner}: no menu"));
                    assert!(
                        menu.x >= 7.5 && menu.y >= 7.5 && menu.right() <= width - 7.5 && menu.bottom() <= height - 7.5,
                        "{owner}: {menu:?}"
                    );
                    d.keys("escape");
                }
            },
        );
    }

    /// AC-MENU-03: down, move and up on a row chooses it, up where it went down only opens; a press beside it closes it and does
    /// nothing else, and the right button there opens the menu of what is there.
    #[test]
    fn ac_menu_03_the_pointer() {
        case(
            "ac_menu_03_the_pointer",
            Some("AC-MENU-03"),
            "c3-main",
            "interact",
            || {
                let mut d = c3();
                let (fix, above) = (worktree("w_fix_pty"), worktree("w_zk_main"));
                let before = selected(&mut d);
                let shot = d.right_click(&fix).capture();
                let (copy, from) = (
                    shot.bounds_of("menu.row:worktree.copy_path").center(),
                    shot.bounds_of(&fix).center(),
                );
                d.keys("escape");
                d.press_and_slide(from, copy, MouseButton::Right);
                assert!(open(&mut d).is_none(), "the row under the released button was chosen");
                assert!(d.layout().has_id("term.copied"));

                // The same row by a second press of the right button, as by the left one.
                d.right_click(&fix).right_click("menu.row:worktree.copy_branch");
                assert!(open(&mut d).is_none());

                // Beside it.
                d.right_click(&fix).click(&above);
                assert!(open(&mut d).is_none());
                assert_eq!(selected(&mut d), before, "the press did nothing else");
                assert!(terminal_focused(&mut d));

                // Another one's.
                d.right_click(&fix).right_click(&tab("t_zsh"));
                assert_eq!(ids(&mut d).last().map(String::as_str), Some("tab.close"));
                d.keys("escape");
                assert!(terminal_focused(&mut d), "back where the keys were before the first");

                // Under the pointer a row is marked, for Enter too.
                d.right_click(&fix).hover("menu.row:worktree.copy_branch");
                assert_eq!(marked(&mut d), "worktree.copy_branch");
                // The wheel does not reach the list below.
                let there = d.capture().bounds_of(&fix);
                d.wheel("menu", -200.0).wheel(&above, -200.0);
                assert_eq!(d.capture().bounds_of(&fix), there);
            },
        );
    }

    /// AC-MENU-04: the keyboard opens it at the row, walks it and chooses; nothing typed reaches the terminal, and the focus goes
    /// back.
    #[test]
    fn ac_menu_04_the_keyboard() {
        case(
            "ac_menu_04_the_keyboard",
            Some("AC-MENU-04"),
            "c3-keyboard",
            "interact",
            || {
                let mut d = Scenario::new("c3-keyboard").open();
                let row = worktree("w_fix_pty");
                d.keys("shift-f10");
                let shot = d.capture();
                let (menu, of) = (shot.bounds_of("menu"), shot.bounds_of(&row));
                assert!(near(menu.y, of.bottom()) && near(menu.x, of.x), "{menu:?} under {of:?}");
                for (key, at) in [
                    ("down", "variables.open"),
                    ("down", "worktree.move"),
                    ("end", "worktree.remove"),
                    ("down", "worktree.remove"),
                    ("home", "worktree.rename"),
                    ("up", "worktree.rename"),
                    ("c", "worktree.copy_path"),
                    ("c", "worktree.copy_branch"),
                    ("c", "worktree.copy_path"),
                    ("x", "worktree.copy_path"),
                ] {
                    d.keys(key);
                    assert_eq!(marked(&mut d), at, "{key}");
                }
                d.keys("enter");
                assert!(d.layout().has_id("term.copied"));
                assert_eq!(d.capture().focus(), Some(row.as_str()));
                d.keys("shift-f10 escape");
                assert!(open(&mut d).is_none());
                assert_eq!(d.capture().focus(), Some(row.as_str()));

                // A shortcut of the app is still one.
                d.keys("shift-f10 ctrl-shift-p");
                assert!(open(&mut d).is_none());
                assert_eq!(overlays(&mut d), (true, false, false));
                d.keys("escape");

                // The rail's button, by its own key.
                let env = d.layout().ids_matching("rail.env:")[0].id.clone();
                walk_to(&mut d, &env);
                d.keys("menu");
                assert!(ids(&mut d).contains(&"env.edit".to_owned()));
            },
        );
    }

    /// AC-PAL-24: the search is a step of the palette, and takes the place of an open menu.
    #[test]
    fn ac_pal_24_the_search_takes_the_place_of_a_menu() {
        case(
            "ac_pal_24_the_search_takes_the_place_of_a_menu",
            Some("AC-PAL-24"),
            "c3-main",
            "interact",
            || {
                let mut d = c3();
                d.capture();
                d.right_click(&worktree("w_fix_pty")).keys("ctrl-shift-o");
                assert!(open(&mut d).is_none());
                let step = crate::pal::palette(&mut d).map(|palette| palette.mode().clone());
                assert_eq!(step, Some(Mode::Search));
                d.keys("escape");
                assert!(terminal_focused(&mut d));
            },
        );
    }

    /// AC-MENU-05: it goes with the size of the window, its focus, and with what it belongs to.
    #[test]
    fn ac_menu_05_it_goes_with_what_it_belongs_to() {
        case(
            "ac_menu_05_it_goes_with_what_it_belongs_to",
            Some("AC-MENU-05"),
            "c3-main",
            "interact",
            || {
                let mut d = Scenario::new("c3-main").backend(Backend::NoGpu).open();
                let row = worktree("w_fix_pty");
                d.capture();
                d.right_click(&row);
                d.advance(Duration::from_secs(2));
                assert!(place(&mut d).is_some(), "it stays");
                resize_to(&mut d, (900.0, 600.0));
                assert!(open(&mut d).is_none(), "another size");

                d.cx.update_window(d.window, |_, window, _| window.activate_window())
                    .expect("a window");
                d.cx.run_until_parked();
                d.capture();
                d.right_click(&row);
                let other = Driver::open_view(&mut d.cx, (200.0, 200.0), Rc::new(Cell::new(0)), |_, cx| {
                    cx.new(|_| Other)
                });
                d.cx.update_window(other, |_, window, _| window.activate_window())
                    .expect("a window");
                d.cx.run_until_parked();
                assert!(open(&mut d).is_none(), "another window");
                d.cx.update_window(d.window, |_, window, _| window.activate_window())
                    .expect("a window");
                d.cx.run_until_parked();

                d.capture();
                d.right_click(&row);
                let project = real_id("base-c3", "p_zookeepr");
                let root = root_of(&mut d);
                d.cx.update(|cx| {
                    root.update(cx, |root, cx| {
                        let projects: Vec<_> = root.projects().read(cx).tree().projects().to_vec();
                        let left: Vec<_> = projects
                            .into_iter()
                            .filter(|p| p.project.id.as_str() != project)
                            .collect();
                        root.set_tree(&left, &[], cx);
                    });
                });
                d.cx.run_until_parked();
                d.capture();
                assert!(open(&mut d).is_none(), "its row is gone");
                assert!(terminal_focused(&mut d));
            },
        );
    }

    /// AC-MENU-01: `+` has its programs below itself, and a choice from the menu takes the menu's place.
    #[test]
    fn ac_menu_01_a_button_has_it_below() {
        case(
            "ac_menu_01_a_button_has_it_below",
            Some("AC-MENU-01"),
            "s-own-programs",
            "layout, interact",
            || {
                let mut d = Scenario::new("s-own-programs").open();
                let shot = d.capture();
                let (menu, add) = (shot.bounds_of("menu"), shot.bounds_of("tabs.add"));
                assert!(
                    near(menu.y, add.bottom()) && near(menu.x, add.x),
                    "{menu:?} under {add:?}"
                );
                assert_eq!(shot.ids_matching("menu.row:").len(), 3);
                assert!(shot.has_id("menu.row.end:program:lazygit") && !shot.has_id("menu.row.end:program:Dev server"));
                d.keys("escape");
                assert!(terminal_focused(&mut d));

                let row = worktree("w_fix_pty");
                d.capture();
                d.right_click(&row);
                choose(&mut d, "worktree.create");
                assert_eq!(overlays(&mut d), (true, false, false), "a text is typed in the palette");
            },
        );
    }
}
