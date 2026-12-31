//! What he chooses with the pointer ends as what he chooses with the keys, wherever he is: every row of a menu, the palette,
//! the search and every button of a dialog, over whatever is his at the time.

use std::collections::BTreeSet;

use gpui::{MouseMoveEvent, PlatformInput, Point, px};

use zookeepr_proto::msg::Settings;

use crate::conn::{App, Home};
use crate::files::live::{Repo, git};
use crate::harness::config::MemConfig;
use crate::harness::{Backend, usage_fixture};
use crate::root_wiring::through_root::config;
use crate::{menus, update};

/// Wide enough that no tab is scrolled away.
const SIZE: (f32, f32) = (1400.0, 800.0);

/// Where he is before he opens anything.
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Plain,
    Settings,
    Filter,
    Find,
    Changes,
    File,
}

const PLACES: [At; 6] = [At::Plain, At::Settings, At::Filter, At::Find, At::Changes, At::File];

/// What he opens, by what he presses for it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Opens {
    /// The menu of what a right press meets.
    Menu(&'static str),
    /// The menu under a button.
    Under(&'static str),
    /// A list that he searches in, by its chord and what he types.
    List(&'static str, &'static str),
    /// A dialog, the card or the popover: by a row of the menu of something, or by a button.
    Over(&'static str, &'static str, &'static str),
}

const OPENS: [Opens; 17] = [
    Opens::Menu("tabs.tab:"),
    Opens::Menu("panel.tree.row:p_"),
    Opens::Menu("panel.tree.row:w_"),
    Opens::Menu("rail.env:native"),
    Opens::Menu("files.tree.row:a.txt"),
    Opens::Menu("changes.row:unstaged/a.txt"),
    Opens::Under("tabs.add"),
    Opens::Under("panel.head.more"),
    Opens::Under("page.more"),
    Opens::List("ctrl-shift-p", ""),
    Opens::List("ctrl-shift-o", ""),
    Opens::Over("panel.tree.row:p_", "project.remove", "dialog"),
    Opens::Over("panel.tree.row:w_", "worktree.rename", "modal"),
    Opens::Over("tabs.tab:", "tab.rename", "modal"),
    Opens::Over("rail.add", "", "server"),
    Opens::Over("rail.usage:claude", "", "usage"),
    Opens::Over("rail.update", "", "update"),
];

/// A repository with changes, a second worktree and a folder, with three tabs: its core keeps all of it, whatever is chosen.
struct Stage {
    home: Home,
    front: String,
}

/// What one can see and what a core was asked for, without what the pointer alone brings.
#[derive(Debug, PartialEq)]
struct End {
    seen: BTreeSet<String>,
    focused: Vec<String>,
    notice: Option<String>,
    asked: Vec<String>,
}

impl Stage {
    fn new() -> Stage {
        let settings = config(&MemConfig::default(), Vec::new());
        // Something to choose from under `+`.
        let home = Home::new();
        home.fake_claude_launch("print up\nwait ctl\n");
        let repo = Repo::start_as(home, true, Some(settings));
        let Repo { app, home, dir } = repo;
        let beside = dir.with_file_name("beside");
        let other = dir.with_file_name("other");
        std::fs::create_dir_all(&other).expect("a folder");
        let path = |dir: &std::path::Path| dir.to_str().expect("UTF-8").to_owned();
        git(&home, &dir, &["worktree", "add", "-q", "-b", "beside", &path(&beside)]);
        home.cli(&["project", "add", "--folder", &path(&other)], &[]);
        let new = |at: &str, title: &str| {
            let made = home.cli(&["terminal", "new", "--cwd", at, "--title", title], &[]);
            made["id"].as_str().expect("an id").to_owned()
        };
        new(&path(&other), "far");
        new(&path(&dir), "beside");
        let front = new(&path(&dir), "here");
        home.cli(&["worktree", "list", "--refresh"], &[]);
        drop(app);
        Stage { home, front }
    }

    /// The app started anew, with him at `at`.
    fn open(&mut self, at: At) -> App {
        let settings = config(&MemConfig::default(), Vec::new());
        let mut app = App::open_in(
            vec![self.home.spec()],
            Some(settings),
            Settings::default(),
            Backend::NoGpu,
            SIZE,
        );
        app.connected(&mut self.home);
        let tab = format!("tabs.tab:{}", self.front);
        app.wait("the tabs", |a| a.driver.layout().has_id(&tab));
        app.driver.click(&tab);
        app.wait("a prompt", |a| a.screen().is_some_and(|s| !s.trim().is_empty()));
        let usage = usage_fixture::changed(&usage_fixture::selected("c3-main"));
        let root = app.root.clone();
        app.driver.cx.update(|cx| root.update(cx, |r, _| r.deliver(0, usage)));
        update::watch(&mut app.driver, update::offer(), None, true);
        app.driver.keys("ctrl-shift-g");
        app.wait("the files", |a| {
            let shot = a.driver.layout();
            shot.has_id("files.tree.row:a.txt") && shot.has_id("rail.update") && shot.has_id("rail.usage:claude")
        });
        match at {
            At::Plain => {}
            At::Settings => {
                app.driver.click("rail.config");
            }
            At::Filter => {
                app.driver.keys("ctrl-shift-s").type_text("o");
            }
            At::Find => {
                app.driver.keys("ctrl-shift-f").type_text("wo");
            }
            At::File => {
                app.driver.click("files.tree.row:a.txt");
                app.wait("the page", |a| a.driver.layout().has_id("page.more"));
            }
            At::Changes => {
                app.driver.click("files.side.changes");
                app.wait("the list", |a| a.driver.layout().has_id("changes.row:unstaged/a.txt"));
                app.driver.click("changes.row:unstaged/a.txt");
                app.wait("the page", |a| a.driver.layout().has_id("page.gap:unstaged/a.txt:0"));
            }
        }
        rests(&mut app);
        app
    }
}

fn rests(app: &mut App) {
    app.wait("nothing on its way", |a| {
        a.read(|r, cx| {
            !r.requests_pending() && !r.inbox_pending() && !r.update_runs() && r.files_hub().read(cx).at_rest()
        })
    });
}

/// The first element there whose id begins with `of`.
fn first(app: &mut App, of: &str) -> Option<String> {
    let shot = app.driver.layout();
    let found = shot
        .ids_matching(of)
        .into_iter()
        .find(|found| found.visible && found.click);
    found.map(|found| found.id.clone())
}

/// Opens it with the pointer where that is how one gets there. `false` where he is, there is none of it.
fn opens(app: &mut App, what: Opens) -> bool {
    match what {
        Opens::Menu(on) => {
            let Some(on) = first(app, on) else {
                return false;
            };
            app.driver.right_click(&on);
        }
        Opens::Under(button) => {
            if first(app, button).is_none() {
                return false;
            }
            app.driver.click(button);
        }
        Opens::List(chord, text) => {
            app.driver.keys(chord).type_text(text);
        }
        Opens::Over(on, "", _) => {
            if first(app, on).is_none() {
                return false;
            }
            app.driver.click(on);
        }
        Opens::Over(on, row, _) => {
            let Some(on) = first(app, on) else { return false };
            app.driver.right_click(&on);
            if !menus::open(&mut app.driver).is_some_and(|(rows, _)| rows.iter().any(|(id, _)| id == row)) {
                return false;
            }
            app.driver.keys("up");
            walk_menu(app, row);
            app.driver.keys("enter");
        }
    }
    rests(app);
    match what {
        Opens::Menu(_) | Opens::Under(_) => menus::open(&mut app.driver).is_some(),
        Opens::List(..) | Opens::Over(..) => true,
    }
}

fn walk_menu(app: &mut App, row: &str) {
    for _ in 0..60 {
        if menus::open(&mut app.driver).expect("a menu").1 == row {
            return;
        }
        app.driver.keys("down");
    }
    panic!("no way to {row}");
}

/// What can be chosen there, by id.
fn choices(app: &mut App, what: Opens) -> Vec<String> {
    match what {
        Opens::Menu(_) | Opens::Under(_) => {
            let shot = app.driver.layout();
            let ids = menus::ids(&mut app.driver).into_iter();
            ids.filter(|id| shot.id(&format!("menu.row:{id}")).is_some_and(|row| row.click))
                .collect()
        }
        Opens::List(..) => app.read(|r, cx| {
            let step = r.palette().expect("the list").read(cx).palette();
            step.items().iter().map(|item| item.id.to_string()).collect::<Vec<_>>()
        }),
        Opens::Over(.., of) => {
            let shot = app.driver.layout();
            let there = shot.ids.iter().filter(|b| b.visible && b.click && !b.disabled);
            let of = format!("{of}.");
            // One picture and one colour are as good as all.
            let twin = |id: &str| {
                let kind = ["modal.icon:", "modal.color:"]
                    .into_iter()
                    .find_map(|kind| id.strip_prefix(kind));
                kind.is_some_and(|of| !["default", "none", "rabbit", "clay"].contains(&of))
            };
            there
                .filter(|b| b.id.starts_with(&of) && !twin(&b.id))
                .map(|b| b.id.clone())
                .collect()
        }
    }
}

/// Chooses `id`, with nothing reaching a core from then on.
fn choose(app: &mut App, what: Opens, id: &str, by_pointer: bool) {
    match what {
        Opens::Menu(_) | Opens::Under(_) => {
            if !by_pointer {
                walk_menu(app, id);
            }
        }
        Opens::List(..) => {
            let title = app.read(|r, cx| {
                let step = r.palette().expect("the list").read(cx).palette();
                step.items()
                    .iter()
                    .find(|item| *item.id == *id)
                    .expect("the row")
                    .title
                    .to_string()
            });
            app.driver.type_text(&title);
            let selected =
                |a: &mut App| a.read(|r, cx| Some(r.palette()?.read(cx).palette().selected()?.id.to_string()));
            for _ in 0..60 {
                if selected(app).as_deref() == Some(id) {
                    break;
                }
                app.driver.keys("down");
            }
            assert_eq!(selected(app).as_deref(), Some(id));
        }
        Opens::Over(..) => {
            for _ in 0..60 {
                let shot = app.driver.layout();
                if by_pointer || id.ends_with(".scrim") || shot.id(id).is_some_and(|b| b.focused) {
                    break;
                }
                // Pictures and colours are one stop each, with the arrows in it.
                let group = match id {
                    "modal.icon.custom" => Some("modal.icon:".to_owned()),
                    _ => id.split_once(':').map(|(group, _)| format!("{group}:")),
                };
                let within = |group: String| shot.ids_matching(&group).iter().any(|b| b.focused);
                app.driver.keys(if group.is_some_and(within) { "right" } else { "tab" });
            }
        }
    }
    app.read(|r, _| r.keep_requests());
    let on = match what {
        Opens::Menu(_) | Opens::Under(_) => format!("menu.row:{id}"),
        Opens::List(..) => format!("palette.row:{id}"),
        Opens::Over(..) => id.to_owned(),
    };
    let beside = on.ends_with(".scrim");
    match (by_pointer, beside) {
        (true, true) => app.driver.click_at((SIZE.0 - 5.0, SIZE.1 - 5.0)),
        (true, false) => app.driver.click(&on),
        (false, true) => app.driver.keys("escape"),
        // Enter in the Edit window saves, whatever has the focus.
        (false, false) if on.starts_with("modal.") => app.driver.keys("space"),
        (false, false) => app.driver.keys("enter"),
    };
}

fn end(app: &mut App) -> End {
    // The pointer rests on nothing.
    app.driver.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
        position: Point { x: px(1.0), y: px(1.0) },
        pressed_button: None,
        modifiers: gpui::Modifiers::default(),
    }));
    app.wait("the update's step", |a| a.read(|r, _| !r.update_runs()));
    app.driver.advance(std::time::Duration::from_secs(2));
    let shot = app.driver.layout();
    let there = || shot.ids.iter().filter(|b| b.visible);
    End {
        // Every comment box of the app has a number of its own.
        seen: there()
            .map(|b| b.id.replace(|c: char| b.id.contains(":box") && c.is_ascii_digit(), ""))
            .collect(),
        focused: there().filter(|b| b.focused).map(|b| b.id.clone()).collect(),
        notice: app.read(|r, _| r.notice().map(|notice| notice.text.clone())),
        asked: app.read(|r, _| r.keep_requests()),
    }
}

/// Both ways to what he chooses, and what ends differently: with a `step` of 1 everything there is, from everywhere. Else
/// every `step`th of what he opens somewhere, and one row of it.
fn walk(step: usize) -> Vec<String> {
    let mut stage = Stage::new();
    let mut found = Vec::new();
    for (place, at) in PLACES.into_iter().enumerate() {
        for (n, what) in OPENS.into_iter().enumerate() {
            let n = place * OPENS.len() + n;
            if !n.is_multiple_of(step) {
                continue;
            }
            let mut app = stage.open(at);
            if !opens(&mut app, what) {
                continue;
            }
            let all = choices(&mut app, what);
            drop(app);
            let one = n * 7 % all.len();
            for (row, id) in all.into_iter().enumerate() {
                // They start another program.
                if (step > 1 && row != one) || id.ends_with(".reveal") {
                    continue;
                }
                let [keys, pointer] = [false, true].map(|by_pointer| {
                    let mut app = stage.open(at);
                    assert!(opens(&mut app, what));
                    choose(&mut app, what, &id, by_pointer);
                    end(&mut app)
                });
                if keys != pointer {
                    let only = |a: &End, b: &End| a.seen.difference(&b.seen).take(6).cloned().collect::<Vec<_>>();
                    found.push(format!(
                        "{at:?} {what:?} {id}: keys {:?} {:?} {:?} {:?}\n  pointer {:?} {:?} {:?} {:?}",
                        only(&keys, &pointer),
                        keys.focused,
                        keys.notice,
                        keys.asked,
                        only(&pointer, &keys),
                        pointer.focused,
                        pointer.notice,
                        pointer.asked,
                    ));
                }
            }
        }
    }
    found
}

/// DECISIONS "What he does meanwhile stays": what hears him hears every press.
#[test]
fn a_click_ends_as_the_keys_do() {
    let found = walk(5);
    assert!(found.is_empty(), "{} ends differ:\n{}", found.len(), found.join("\n"));
}
