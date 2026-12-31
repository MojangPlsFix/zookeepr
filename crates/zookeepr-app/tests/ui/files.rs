//! FILES area: the sidebar "Files and changes" and its tab, on the worktree of `s-files` in which an agent put in promo
//! codes. What needs a repository that changes, a shell or the CLI is in `files/live.rs`.

use zookeepr_app::conn::{Item, StreamFrame};
use zookeepr_app::ui::root::RootView;
use zookeepr_app::vm::files::state::Page;
use zookeepr_proto::files::Against;

use crate::harness::{
    Scenario, case,
    fake_core::{real_id, settle},
    render::{Driver, Shot},
};
use crate::narrow::resize_to;
use crate::splitter;

mod asks;
mod boxes;
mod diagrams;
mod folds;
mod front;
mod hands;
mod kept;
pub(crate) mod live;
mod logged;
mod moving;
mod nested;
pub(crate) mod papers;
mod pictured;
mod places;
mod rendered;
mod sought;
mod start;
mod strange;
mod tabled;
mod talk;
mod tray;

const BASE: &str = "s-files";
/// The core of [`BASE`] and the scenarios on it.
const CORE: &str = "base-c3~s-files";

fn golden(name: &str, ac: &str, scenario: &'static str) {
    case(name, Some(ac), scenario, "golden", move || {
        Scenario::new(scenario).render().golden();
    });
}

#[test]
fn ac_files_14_golden_s_files() {
    golden("ac_files_14_golden_s_files", "AC-FILES-14", "s-files");
}

#[test]
fn ac_files_15_golden_s_changes() {
    golden("ac_files_15_golden_s_changes", "AC-FILES-15", "s-changes");
}

#[test]
fn ac_files_98_golden_s_changes_list() {
    golden("ac_files_98_golden_s_changes_list", "AC-FILES-98", "s-changes-list");
}

#[test]
fn ac_files_16_golden_s_changes_split() {
    golden("ac_files_16_golden_s_changes_split", "AC-FILES-16", "s-changes-split");
}

#[test]
fn ac_files_17_golden_s_file() {
    golden("ac_files_17_golden_s_file", "AC-FILES-17", "s-file");
}

#[test]
fn ac_files_18_golden_s_files_narrow() {
    golden("ac_files_18_golden_s_files_narrow", "AC-FILES-18", "s-files-narrow");
}

#[test]
fn ac_files_25_golden_s_comments() {
    golden("ac_files_25_golden_s_comments", "AC-FILES-25", "s-comments");
}

#[test]
fn ac_files_26_golden_s_comments_box() {
    golden("ac_files_26_golden_s_comments_box", "AC-FILES-26", "s-comments-box");
}

#[test]
fn ac_files_27_golden_s_comments_send() {
    golden("ac_files_27_golden_s_comments_send", "AC-FILES-27", "s-comments-send");
}

#[test]
fn ac_files_30_golden_s_changes_none() {
    golden("ac_files_30_golden_s_changes_none", "AC-FILES-30", "s-changes-none");
}

#[test]
fn ac_files_31_golden_s_changes_bases() {
    golden("ac_files_31_golden_s_changes_bases", "AC-FILES-31", "s-changes-bases");
}

#[test]
fn ac_files_77_golden_s_changes_old_base() {
    golden(
        "ac_files_77_golden_s_changes_old_base",
        "AC-FILES-77",
        "s-changes-old-base",
    );
}

#[test]
fn ac_files_32_golden_s_changes_menu() {
    golden("ac_files_32_golden_s_changes_menu", "AC-FILES-32", "s-changes-menu");
}

#[test]
fn ac_files_52_golden_s_markdown() {
    golden("ac_files_52_golden_s_markdown", "AC-FILES-52", "s-markdown");
}

#[test]
fn ac_files_53_golden_s_markdown_narrow() {
    golden(
        "ac_files_53_golden_s_markdown_narrow",
        "AC-FILES-53",
        "s-markdown-narrow",
    );
}

#[test]
fn ac_files_54_golden_s_svg() {
    golden("ac_files_54_golden_s_svg", "AC-FILES-54", "s-svg");
}

#[test]
fn ac_files_57_golden_s_changes_pictures() {
    golden(
        "ac_files_57_golden_s_changes_pictures",
        "AC-FILES-57",
        "s-changes-pictures",
    );
}

#[test]
fn ac_files_93_golden_s_changes_find() {
    golden("ac_files_93_golden_s_changes_find", "AC-FILES-93", "s-changes-find");
}

#[test]
fn ac_files_95_golden_s_file_last() {
    golden("ac_files_95_golden_s_file_last", "AC-FILES-95", "s-file-last");
}

#[test]
fn ac_files_61_golden_s_table() {
    golden("ac_files_61_golden_s_table", "AC-FILES-61", "s-table");
}

#[test]
fn ac_files_64_golden_s_log() {
    golden("ac_files_64_golden_s_log", "AC-FILES-64", "s-log");
}

#[test]
fn ac_files_83_golden_s_diagrams() {
    golden("ac_files_83_golden_s_diagrams", "AC-FILES-83", "s-diagrams");
}

#[test]
fn ac_files_75_golden_s_pdf() {
    golden("ac_files_75_golden_s_pdf", "AC-FILES-75", "s-pdf");
}

fn interact(name: &str, ac: &str, scenario: &'static str, run: impl FnOnce(&mut Driver)) {
    case(name, Some(ac), scenario, "interact", move || {
        let mut d = Scenario::new(scenario).open();
        run(&mut d);
    });
}

/// AC-TERM-30, AC-FILES-02: where the sidebar's edge reaches over the terminal's scrollbar the press is the scrollbar's; the
/// rest of the edge still resizes.
#[test]
fn the_edge_leaves_the_terminal_its_scrollbar() {
    interact("the_edge_leaves_the_terminal_its_scrollbar", "AC-TERM-30", BASE, |d| {
        let view = root(d, |r, _| r.active_tab().and_then(|id| r.terminal_view(id))).expect("a terminal");
        let lines: String = (0..500).map(|n| format!("line {n}\r\n")).collect();
        let stream = root(d, |r, _| r.active_tab().and_then(|id| r.stream_of(id))).expect("attached");
        let frame = StreamFrame::Data(lines.into_bytes());
        d.deliver(Item::Stream { stream, frame });
        let offset = |d: &mut Driver| d.cx.update(|cx| view.read(cx).scrollbar().expect("a scrollbar").offset);
        let (edge, end) = (d.bounds_now("files.resize"), offset(d));
        let sidebar = d.bounds_now("files");
        let width = sidebar.w;
        // Beside the thumb, which is at the bottom: a page up.
        let bar = (sidebar.x - 2.0, sidebar.center().1);
        assert!(edge.x < bar.0, "the edge lies over it");
        splitter::press(d, bar);
        splitter::move_to(d, (bar.0, bar.1 - 80.0), true);
        splitter::release(d, (bar.0, bar.1 - 80.0));
        assert!(offset(d) < end, "the terminal scrolled");
        assert_eq!(d.layout().bounds_of("files").w, width);
        let rest = (edge.right() - 2.0, bar.1);
        splitter::press(d, rest);
        splitter::move_to(d, (rest.0 - 40.0, rest.1), true);
        splitter::release(d, (rest.0 - 40.0, rest.1));
        assert_eq!(d.layout().bounds_of("files").w, width + 40.0);
    });
}

/// `press` and everything the core answers to it.
fn after(d: &mut Driver, press: impl FnOnce(&mut Driver)) -> Shot {
    press(d);
    settle(d);
    d.layout()
}

fn root<R>(d: &mut Driver, read: impl FnOnce(&RootView, &gpui::App) -> R) -> R {
    d.cx.update_window(d.window, |view, _, cx| {
        let root = view.downcast::<RootView>().expect("the root");
        read(root.read(cx), cx)
    })
    .expect("window open")
}

#[test]
fn ac_files_01_the_button_opens_and_closes_the_sidebar() {
    interact(
        "ac_files_01_the_button_opens_and_closes_the_sidebar",
        "AC-FILES-01",
        BASE,
        |d| {
            let open = d.layout();
            let (list, term, work) = (open.bounds_of("files"), open.bounds_of("term"), open.bounds_of("tabs"));
            assert_eq!(list.w, 320.0);
            assert_eq!((term.right(), list.right()), (list.x, work.right()));
            let closed = after(d, |d| {
                d.click("tabs.files");
            });
            assert!(!closed.has_id("files"));
            assert_eq!(
                closed.bounds_of("term").right(),
                work.right(),
                "the terminal has the room again"
            );
            let again = after(d, |d| {
                d.keys("ctrl-shift-g");
            });
            assert!(
                again.has_id("files.tree.row:src/cart"),
                "the open folders are open again"
            );
        },
    );
}

/// The terminal and the panel keep their room; with it the sidebar is back.
#[test]
fn ac_files_01_the_sidebar_gives_way_in_a_narrow_window() {
    interact(
        "ac_files_01_the_sidebar_gives_way_in_a_narrow_window",
        "AC-FILES-01",
        BASE,
        |d| {
            let narrow = after(d, |d| resize_to(d, (860.0, 700.0)));
            assert!(!narrow.has_id("files") && !narrow.has_id("tabs.files"));
            assert_eq!(narrow.bounds_of("term").right(), 860.0);
            let wide = after(d, |d| resize_to(d, (1280.0, 800.0)));
            assert_eq!(wide.bounds_of("files").w, 320.0);
        },
    );
}

/// AC-FILES-76: the line under the choice leads to the branch that is not old and is gone then; from the keyboard, which stays
/// beside where it was.
#[test]
fn ac_files_76_the_line_about_an_old_main_leads_to_its_remote() {
    for by_key in [false, true] {
        interact(
            "ac_files_76_the_line_about_an_old_main_leads_to_its_remote",
            "AC-FILES-76",
            "s-changes-old-base",
            |d| {
                let against = |d: &mut Driver| root(d, |r, cx| r.files_hub().read(cx).files().against().clone());
                assert_eq!(against(d), Against::Branch("main".into()));
                let shown = if by_key {
                    d.click("changes.against").keys("escape");
                    while d.layout().focus() != Some("changes.old_base") {
                        d.keys("tab");
                    }
                    after(d, |d| {
                        d.keys("enter");
                    })
                } else {
                    after(d, |d| {
                        d.click("changes.old_base");
                    })
                };
                assert_eq!(against(d), Against::Branch("origin/main".into()));
                shown.assert_absent("changes.old_base");
                if by_key {
                    assert_eq!(shown.focus(), Some("changes.against"));
                }
            },
        );
    }
}

#[test]
fn ac_files_02_the_left_edge_resizes_the_sidebar() {
    interact(
        "ac_files_02_the_left_edge_resizes_the_sidebar",
        "AC-FILES-02",
        BASE,
        |d| {
            let (x, y) = d.bounds_now("files.resize").center();
            splitter::press(d, (x, y));
            for (dx, width) in [(-40.0, 360.0), (200.0, 300.0), (-60.0, 380.0)] {
                splitter::move_to(d, (x + dx, y), true);
                assert_eq!(d.layout().bounds_of("files").w, width, "the edge at {dx}");
            }
            splitter::release(d, (x - 60.0, y));
            splitter::move_to(d, (400.0, y), false);
            assert_eq!(d.layout().bounds_of("files").w, 380.0, "it keeps the width");
            assert_eq!(root(d, |r, _| r.ui_state().files.width), 380);
        },
    );
}

/// The keys of the tree: a folder opens, a file goes into the tab, Escape goes back to the terminal.
#[test]
fn ac_files_03_the_tree_is_used_with_the_keys() {
    interact("ac_files_03_the_tree_is_used_with_the_keys", "AC-FILES-03", BASE, |d| {
        // Opened by its shortcut, it has the focus.
        after(d, |d| {
            d.keys("ctrl-shift-g ctrl-shift-g");
        });
        // The first folds `src/cart`, the second goes to the folder it is in.
        let shot = after(d, |d| {
            d.keys("left left");
        });
        assert_eq!(shot.focus(), Some("files.tree.row:src"));
        assert!(!shot.has_id("files.tree.row:src/api/client.ts"));
        // Into the folder, on its first one, which opens.
        after(d, |d| {
            d.keys("right right");
        });
        let shot = after(d, |d| {
            d.keys("right enter");
        });
        assert_eq!(shot.focus(), Some("page"), "Enter reads the file");
        assert!(shot.has_id("tabs.page") && shot.has_id("page.code"));
        let shown = root(d, |r, cx| r.files_hub().read(cx).files().page().cloned());
        assert_eq!(shown, Some(Page::File("src/api/client.ts".into())));
        let shot = after(d, |d| {
            d.keys("escape");
        });
        assert!(!shot.has_id("page") && shot.has_id("tabs.page"), "the tab stays");
        assert!(root(d, |r, _| r.active_tab().is_some()));
    });
}

/// One tab: another file takes the place of the one before, the terminals' order and number stay, closing it shows the
/// terminal again.
#[test]
fn ac_files_06_one_tab_for_everything_read() {
    interact("ac_files_06_one_tab_for_everything_read", "AC-FILES-06", BASE, |d| {
        let tabs = |shot: &Shot| shot.strip_tabs().iter().map(|tab| tab.id.clone()).collect::<Vec<_>>();
        let before = tabs(&d.layout());
        let active = root(d, |r, _| r.active_tab().map(str::to_owned));
        after(d, |d| {
            d.click("files.tree.row:package.json");
        });
        let shot = after(d, |d| {
            d.click("files.tree.row:README.md");
        });
        assert_eq!(tabs(&shot), before);
        assert_eq!(shot.ids.iter().filter(|b| b.id == "tabs.page").count(), 1);
        assert_eq!(root(d, |r, _| r.active_tab().map(str::to_owned)), active);

        // Ctrl+Tab goes on from it to the tab behind the one it stands beside, and back.
        let id = active.expect("a terminal in front");
        let at = before.iter().position(|tab| tab.ends_with(&id)).expect("in the strip");
        let next = before[(at + 1) % before.len()]
            .trim_start_matches("tabs.tab:")
            .to_owned();
        let shot = after(d, |d| {
            d.keys("ctrl-tab");
        });
        assert!(!shot.has_id("page"));
        assert_eq!(root(d, |r, _| r.active_tab().map(str::to_owned)), Some(next));
        assert!(
            after(d, |d| {
                d.keys("ctrl-shift-tab");
            })
            .has_id("page")
        );

        let shot = after(d, |d| {
            d.keys("ctrl-shift-w");
        });
        assert!(!shot.has_id("tabs.page") && !shot.has_id("page"));
        assert_eq!(tabs(&shot), before, "no terminal was closed");
    });
}

/// The tab belongs to the worktree: another one shows its terminal, and coming back finds what was read.
#[test]
fn ac_files_06_each_worktree_has_its_own_tab() {
    interact("ac_files_06_each_worktree_has_its_own_tab", "AC-FILES-06", BASE, |d| {
        let row = |id: &str| format!("panel.tree.row:{}", real_id(CORE, id));
        after(d, |d| {
            d.click("files.tree.row:package.json");
        });
        let shot = after(d, |d| {
            d.click(&row("w_login"));
        });
        assert!(!shot.has_id("page") && !shot.has_id("tabs.page"));
        let shot = after(d, |d| {
            d.click(&row("w_ui_mockups"));
        });
        assert!(!shot.has_id("page"), "the worktree's terminal comes first");
        assert!(
            after(d, |d| {
                d.click("tabs.page");
            })
            .has_id("page.code")
        );
    });
}

/// A click in the list brings the file's header to the top; the next change is found from there.
#[test]
fn ac_files_07_the_list_and_the_keys_go_through_the_changes() {
    interact(
        "ac_files_07_the_list_and_the_keys_go_through_the_changes",
        "AC-FILES-07",
        "s-changes",
        |d| {
            let area = d.layout().bounds_of("page.code");
            let shot = after(d, |d| {
                d.click("changes.row:unstaged/src/cart/CartSummary.tsx");
            });
            let header = "page.file:unstaged/src/cart/CartSummary.tsx";
            assert_eq!(shot.bounds_of(header).y, area.y);
            let place = |d: &mut Driver| {
                root(d, |r, cx| {
                    let files = r.files_hub().read(cx).files();
                    let view = files.view().expect("the changes");
                    (view.position(), view.current())
                })
            };
            d.keys("ctrl-shift-.");
            let first = place(d).1.expect("a change");
            d.keys("ctrl-shift-.");
            let second = place(d).1.expect("a change");
            assert!(
                second.0 == first.0 && second.1.start > first.1.start,
                "{first:?} {second:?}"
            );
            d.keys("ctrl-shift-,");
            assert_eq!(place(d).1, Some(first));
        },
    );
}

/// Side by side is offered where there is room for it, and one column is what is left otherwise; what was chosen counts
/// again with the room.
#[test]
fn ac_files_07_side_by_side_needs_room() {
    interact(
        "ac_files_07_side_by_side_needs_room",
        "AC-FILES-07",
        "s-changes-split",
        |d| {
            let split = |d: &mut Driver| {
                root(d, |r, cx| {
                    let files = r.files_hub().read(cx).files();
                    files.view().expect("the changes").split()
                })
            };
            assert!(split(d));
            after(d, |d| resize_to(d, (1200.0, 800.0)));
            assert!(!split(d));
            after(d, |d| {
                d.click("page.split");
            });
            after(d, |d| resize_to(d, (1600.0, 900.0)));
            assert!(split(d), "the grey button changed nothing");
        },
    );
}
