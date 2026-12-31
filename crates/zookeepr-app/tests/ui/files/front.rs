//! What a command brings to the front while the user types (AC-FILES-39): it waits until he stops. What else
//! changes the terminal in front amid his typing, and what is his own doing, stands in [`TABLE`].

use std::time::Duration;

use serde_json::json;
use zookeepr_app::conn::Item;
use zookeepr_app::ui::root::{Errand, RootView};
use zookeepr_app::vm::tray::menu::Action;
use zookeepr_proto::msg::DaemonMsg;

mod pointer;
mod walk;

use super::live::Repo;
use crate::conn::{App, Home};
use crate::harness::config::MemConfig;
use crate::key_focus::foreground;
use crate::menus;
use crate::root_wiring::through_root::config;

fn active(a: &mut App) -> Option<String> {
    a.read(|r, _| r.active_tab().map(str::to_owned))
}

fn notice(a: &mut App) -> Option<String> {
    a.read(|r, _| r.notice().map(|notice| notice.text.clone()))
}

fn front(a: &mut App) -> bool {
    a.read(|r, _| r.files_page_shown())
}

/// A shell in front, and its id.
fn shell(repo: &mut Repo) -> String {
    repo.app.new_tab_and_run("echo hi", "hi");
    active(&mut repo.app).expect("a tab")
}

fn runs(repo: &mut Repo, says: &str) {
    repo.app.wait(says, |a| {
        a.screen()
            .is_some_and(|screen| screen.lines().any(|line| line.trim() == says))
    });
}

/// Empties the shell's line of what the rows of a table typed there, with the key that every shell takes for that: Escape is
/// a question for completions in bash. Nor is it run: in a new home Windows PowerShell reads all its modules for the first
/// command it does not know, on a hosted runner for longer than a test waits.
fn empty_line(repo: &mut Repo) {
    for _ in 0..160 {
        repo.app.driver.keys("backspace");
    }
}

/// The keys of a page do things: a comment, a stage, the end of a draft.
#[test]
fn a_page_waits_for_the_end_of_a_sentence() {
    let mut repo = Repo::start(true);
    let shell = shell(&mut repo);
    repo.app.driver.type_text("echo \"one n");
    let said = repo.run(&shell, &["changes", "open", "--focus", "a.txt"]);
    assert_eq!(said["ok"], true, "{said}");
    assert!(!front(&mut repo.app), "he types");
    repo.app.driver.type_text("c +d\"").keys("enter");
    runs(&mut repo, "one nc +d");
    assert!(!front(&mut repo.app), "nor right after Enter");

    repo.app.driver.advance(Duration::from_millis(1_100));
    repo.wait("the changes", |a| {
        front(a) && a.driver.layout().has_id("page.file:unstaged/a.txt")
    });
    repo.app.driver.keys("n c");
    assert!(
        repo.app
            .read(|r, cx| r.files_hub().read(cx).files().comments.open().is_some()),
        "now they are the page's"
    );
}

/// The next command belongs to the tab it was meant for, not to the one that came after his Enter.
#[test]
fn a_tab_waits_for_the_next_command() {
    let mut repo = Repo::start(true);
    let mine = shell(&mut repo);
    let dir = repo.dir.to_str().expect("UTF-8").to_owned();
    repo.app.driver.type_text("echo first").keys("enter");
    let said = repo.run(&mine, &["terminal", "new", "--focus", "--cwd", &dir]);
    assert!(said.get("error").is_none(), "{said}");
    repo.app.wait("the tab", |a| a.read(|r, _| r.terminals().len() == 2));
    let other = repo
        .app
        .read(|r, _| {
            r.terminals()
                .iter()
                .map(|t| t.id.as_str().to_owned())
                .find(|id| *id != mine)
        })
        .expect("the other");
    assert_eq!(active(&mut repo.app), Some(mine.clone()));
    repo.app.driver.type_text("echo second").keys("enter");
    runs(&mut repo, "second");
    assert_eq!(active(&mut repo.app), Some(mine));

    repo.app.driver.advance(Duration::from_millis(1_100));
    repo.app.wait("the other tab", |a| active(a).as_ref() == Some(&other));
    repo.app.driver.type_text("echo fourth").keys("enter");
    runs(&mut repo, "fourth");
    let screen = repo.app.screen().expect("a screen");
    assert!(!screen.contains("second"), "{screen}");
}

/// Who types on and on is not interrupted; the tab has a mark.
#[test]
fn a_tab_that_waited_too_long_is_marked() {
    let mut repo = Repo::start(true);
    let mine = shell(&mut repo);
    let dir = repo.dir.to_str().expect("UTF-8").to_owned();
    repo.app.driver.type_text("e");
    repo.run(&mine, &["terminal", "new", "--focus", "--cwd", &dir]);
    repo.app.wait("the tab", |a| a.read(|r, _| r.terminals().len() == 2));
    for _ in 0..40 {
        repo.app.driver.type_text("x").advance(Duration::from_millis(300));
    }
    repo.app.driver.advance(Duration::from_secs(2));
    assert_eq!(active(&mut repo.app), Some(mine.clone()));
    assert!(repo.app.read(|r, _| {
        let other = r.terminals().iter().find(|t| t.id.as_str() != mine);
        other.is_some_and(|other| r.is_marked(0, other.id.as_str()))
    }));
}

/// AC-FILES-11: with one agent there is nothing to choose, and the row says so; half a line and the path stay two words.
#[test]
fn a_path_stands_apart_from_a_half_typed_word() {
    let home = Home::new();
    home.fake_claude_launch(
        "print up\nemit 7501 state=working app=claude\nwait input look at\\x20\nprint given\nwait ctl\n",
    );
    let mut repo = Repo::start_in(home, true);
    let dir = repo.dir.to_str().expect("UTF-8").to_owned();
    repo.app
        .cli(&repo.home, &["agent", "spawn", "claude", "--focus", "--cwd", &dir]);
    repo.app.wait("the agent", |a| {
        a.read(|r, _| r.terminals().iter().any(|t| t.status.is_some())) && a.screen().is_some_and(|s| s.contains("up"))
    });
    repo.app.driver.advance(Duration::from_secs(2));
    repo.app.driver.type_text("look at");
    repo.app.driver.click("files.tree.row:a.txt");
    repo.wait("the file", |a| a.driver.layout().has_id("page.more"));
    repo.app.driver.click("page.more");
    let (rows, _) = menus::open(&mut repo.app.driver).expect("the menu");
    let title = rows.into_iter().find(|(id, _)| id == "file.give").expect("a row").1;
    assert!(title.starts_with("Give to ") && !title.contains('…'), "{title}");
    menus::choose(&mut repo.app.driver, "file.give");
    // It says so once it read the words with the path behind them.
    repo.app.wait("the path after a space", |a| {
        a.screen().is_some_and(|s| s.contains("given"))
    });
}

/// What brings another terminal to the front while he is typing: its name, whether it is his doing, and how.
type Way = (&'static str, bool, fn(&mut Repo, &Tabs));

struct Tabs {
    /// The one he types in.
    here: String,
    /// The one that comes.
    there: String,
    /// One in another project.
    far: String,
    /// The project of `here` and `there`.
    project: String,
}

fn root<R>(
    repo: &mut Repo,
    act: impl FnOnce(&mut RootView, &mut gpui::Window, &mut gpui::Context<RootView>) -> R,
) -> R {
    let (root, window) = (repo.app.root.clone(), repo.app.driver.window);
    let done = repo
        .app
        .driver
        .cx
        .update_window(window, |_, window, cx| root.update(cx, |r, cx| act(r, window, cx)));
    repo.app.driver.cx.run_until_parked();
    done.expect("the window")
}

fn there(repo: &mut Repo, tabs: &Tabs) -> Option<Errand> {
    let tab = Action::Tab {
        env: "native".to_owned(),
        tab: tabs.there.clone(),
    };
    repo.app.read(|r, cx| r.tray_errand(tab, cx))
}

fn errand(repo: &mut Repo, tabs: &Tabs) {
    let there = there(repo, tabs).expect("a tab");
    root(repo, |r, window, cx| r.run_errand(there, window, cx));
}

fn deliver(repo: &mut Repo, event: serde_json::Value) {
    let event = Item::Msg(DaemonMsg::Event(serde_json::from_value(event).expect("an event")));
    root(repo, |r, _, _| r.deliver(0, event));
}

const TABLE: [Way; 14] = [
    (
        "the window he comes back to, by the taskbar or Alt-Tab",
        true,
        |repo, tabs| {
            // The harness' window has no focus yet: the tab goes while he is elsewhere.
            removed(repo, tabs);
            crate::stat::focus(&mut repo.app.driver);
        },
    ),
    ("a click on a notification or a row of the tray", true, errand),
    ("a second start of the app", true, |repo, tabs| {
        deliver(repo, json!({"ev": "app.activate", "seq": 1, "terminal": tabs.there}));
    }),
    ("the window shown again from the tray", true, |repo, tabs| {
        root(repo, |r, _, cx| r.detach_window(cx));
        let there = there(repo, tabs);
        root(repo, |r, window, cx| {
            r.queue_errand(there);
            r.attach_window(window, cx);
        });
    }),
    ("the shortcut of the other tab", true, |repo, _| {
        repo.app.driver.keys("ctrl-shift-tab");
    }),
    ("a click on the tab", true, |repo, tabs| {
        repo.app.driver.click(&format!("tabs.tab:{}", tabs.there));
    }),
    ("the search of sessions", true, |repo, _| {
        repo.app.driver.keys("ctrl-shift-o").type_text("beside").keys("enter");
    }),
    ("the end of his own shell", true, |repo, tabs| {
        empty_line(repo);
        repo.app.driver.type_text("exit").keys("enter");
        gone(repo, tabs);
    }),
    ("the tab he closes", true, |repo, tabs| {
        repo.app.driver.keys("ctrl-shift-w");
        repo.app.wait("the other tab in front", |a| {
            if a.read(|r, cx| r.dialog(cx).is_some()) {
                a.driver.keys("tab enter");
            }
            active(a).as_ref() == Some(&tabs.there)
        });
    }),
    ("a command with --focus, which waits for him", true, |repo, tabs| {
        deliver(
            repo,
            json!({"ev": "focus_requested", "seq": 1, "env": "native", "terminal": tabs.there}),
        );
        assert_eq!(active(&mut repo.app).as_ref(), Some(&tabs.here), "not amid his typing");
        repo.app.driver.advance(Duration::from_millis(1_100));
    }),
    ("a core that connects again, with the same tab", true, |repo, tabs| {
        let pid = repo.app.read(|r, _| r.core_pid());
        repo.home.restart_core();
        repo.app.wait("the new core", |a| {
            a.read(|r, _| r.core_pid().is_some() && r.core_pid() != pid)
        });
        repo.home.pids.extend(repo.app.read(|r, _| r.core_pid()));
        assert_eq!(active(&mut repo.app).as_ref(), Some(&tabs.here));
    }),
    ("a worktree that goes after he stopped", true, |repo, tabs| {
        repo.app.driver.advance(Duration::from_secs(2));
        removed(repo, tabs);
    }),
    ("a tab that a command closes", false, |repo, tabs| {
        repo.home.cli(&["terminal", "close", &tabs.here, "--force"], &[]);
        gone(repo, tabs);
    }),
    ("a worktree that a command removes", false, removed),
];

fn removed(repo: &mut Repo, tabs: &Tabs) {
    repo.home.cli(&["project", "remove", &tabs.project, "--force"], &[]);
    repo.app
        .wait("the other project", |a| active(a).as_ref() == Some(&tabs.far));
}

fn gone(repo: &mut Repo, tabs: &Tabs) {
    repo.app
        .wait("the other tab in front", |a| active(a).as_ref() == Some(&tabs.there));
}

/// Half a line in one of two tabs of a worktree, and a third tab in another project.
fn tabs() -> (Repo, Tabs) {
    let settings = config(&MemConfig::default(), Vec::new());
    let mut repo = Repo::start_as(Home::new(), true, Some(settings));
    let dir = repo.dir.to_str().expect("UTF-8").to_owned();
    let project = repo.home.cli(&["project", "list"], &[])[0]["id"]
        .as_str()
        .map(str::to_owned);
    let other = repo.dir.with_file_name("other");
    std::fs::create_dir_all(&other).expect("a folder");
    let other = other.to_str().expect("UTF-8").to_owned();
    repo.home.cli(&["project", "add", "--folder", &other], &[]);
    let new = |repo: &Repo, dir: &str, title: &str| {
        let made = repo.home.cli(&["terminal", "new", "--cwd", dir, "--title", title], &[]);
        made["id"].as_str().expect("an id").to_owned()
    };
    let far = new(&repo, &other, "far");
    let there = new(&repo, &dir, "beside");
    let here = new(&repo, &dir, "here");
    repo.app.wait("the tabs", |a| {
        a.read(|r, _| r.terminals().len() == 3) && a.driver.layout().has_id(&format!("tabs.tab:{here}"))
    });
    repo.app.driver.click(&format!("tabs.tab:{here}"));
    repo.app
        .wait("a prompt", |a| a.screen().is_some_and(|s| !s.trim().is_empty()));
    repo.app.driver.type_text("half a li");
    let tabs = Tabs {
        here,
        there,
        far,
        project: project.expect("a project"),
    };
    (repo, tabs)
}

/// The state [`tabs`] made, for the next of a table: nothing open, no mark, and the user in front of `here` with half a line
/// that he typed a while ago. A core with its tabs for every row took a tenth of the whole suite's time.
fn again(repo: &mut Repo, tabs: &Tabs) {
    repo.app.driver.keys("escape escape escape");
    // A tab comes only when nothing of his is open, and loses its mark by that.
    for (seq, tab) in [&tabs.there, &tabs.far, &tabs.here].into_iter().enumerate() {
        deliver(repo, json!({"ev": "app.activate", "seq": seq, "terminal": tab}));
        repo.app.wait("the tab in front", |a| {
            active(a).as_ref() == Some(tab) && a.screen().is_some()
        });
    }
    for tab in [&tabs.there, &tabs.far, &tabs.here] {
        assert!(!repo.app.read(|r, _| r.is_marked(0, tab)), "a mark is left");
    }
    repo.app.driver.advance(Duration::from_secs(12));
    repo.app.driver.type_text("half a li");
}

/// AC-FILES-35: keys are dropped only when something else brought the terminal forward while he typed, and he is told.
#[test]
fn keys_are_dropped_only_when_the_terminal_came_without_him() {
    let mut kept = None;
    for (name, his, way) in TABLE {
        let (mut repo, tabs) = kept.take().unwrap_or_else(tabs);
        way(&mut repo, &tabs);
        let front = active(&mut repo.app).expect("a tab");
        repo.app.driver.type_text("z");
        let dropped = notice(&mut repo.app).is_some_and(|told| told.contains("were not used"));
        assert_eq!(dropped, !his, "{name}");
        if his {
            repo.app.wait(name, |a| {
                active(a).as_ref() == Some(&front) && a.screen().is_some_and(|s| s.contains('z'))
            });
        }
        if repo.app.read(|r, _| r.terminals().len() == 3) {
            again(&mut repo, &tabs);
            kept = Some((repo, tabs));
        }
    }
}

/// What the user has open over the terminal or writes in beside it: its name, how it opens, and what he wrote there; without
/// a field, that it is open.
type Over = (&'static str, fn(&mut Repo), fn(&RootView, &gpui::App) -> Option<String>);

fn run(repo: &mut Repo, action: &str) {
    assert!(
        root(repo, |r, window, cx| r.hand(cx).run_action(action, window, cx)),
        "{action}"
    );
}

fn query(r: &RootView, cx: &gpui::App) -> Option<String> {
    Some(r.palette()?.read(cx).palette().query().to_owned())
}

fn is_open(open: bool) -> Option<String> {
    open.then(|| "abcdef".to_owned())
}

const OVERLAYS: [Over; 15] = [
    ("the palette", |repo| run(repo, "palette.open"), query),
    ("Search everything", |repo| run(repo, "session.goto"), query),
    ("New worktree", |repo| run(repo, "worktree.create"), query),
    (
        "Edit tab",
        |repo| run(repo, "tab.rename"),
        |r, _| is_open(r.edit_modal().is_some()),
    ),
    ("Add project", |repo| run(repo, "project.add"), query),
    (
        "Add server",
        |repo| run(repo, "server.add"),
        |r, cx| Some(r.server_dialog()?.read(cx).dialog().address().to_owned()),
    ),
    (
        "Edit project",
        |repo| run(repo, "project.rename"),
        |r, _| is_open(r.edit_modal().is_some()),
    ),
    (
        "the settings",
        |repo| run(repo, "settings.open"),
        |r, _| is_open(r.settings().is_some()),
    ),
    (
        "the Agents page",
        |repo| run(repo, "skills.open"),
        |r, cx| is_open(r.skills_page(cx).is_some()),
    ),
    (
        "the errors",
        |repo| run(repo, "errors.open"),
        |r, cx| is_open(r.errors_shown(cx).0.is_some()),
    ),
    (
        "the line that finds in the terminal",
        |repo| run(repo, "edit.find"),
        |r, cx| is_open(r.terminal_view(r.active_tab()?)?.read(cx).finds()),
    ),
    (
        "the filter of the projects",
        |repo| run(repo, "panel.search"),
        |r, cx| Some(r.projects().read(cx).tree().query().to_owned()),
    ),
    (
        "Find a file",
        |repo| run(repo, "files.find"),
        |r, cx| Some(r.files_hub().read(cx).files().find.text().to_owned()),
    ),
    (
        "a comment",
        |repo| {
            repo.changes();
            repo.app.driver.click("changes.row:unstaged/a.txt");
            repo.wait("the diff", |a| a.driver.layout().has_id("page.gap:unstaged/a.txt:0"));
            repo.app.driver.keys("n c");
        },
        |r, cx| {
            let files = r.files_hub().read(cx).files();
            files
                .comments
                .open()
                .filter(|_| r.files_page_shown())
                .map(|open| open.text.clone())
        },
    ),
    // The last: its program holds the shell.
    (
        "a question before a tab closes",
        |repo| {
            // One the shell of each system starts as a program.
            let (program, busy) = match cfg!(windows) {
                true => ("ping", "ping -n 600 127.0.0.1"),
                false => ("sleep", "sleep 600"),
            };
            empty_line(repo);
            repo.app.driver.type_text(busy).keys("enter");
            let tab = active(&mut repo.app).expect("a tab");
            let home = &repo.home;
            repo.app.wait("the program", |_| {
                foreground(home, &tab).is_some_and(|name| name.to_ascii_lowercase().starts_with(program))
            });
            repo.app.driver.keys("ctrl-shift-w");
            repo.app
                .wait("the question", |a| a.read(|r, cx| r.dialog(cx).is_some()));
        },
        |r, cx| is_open(r.dialog(cx).is_some()),
    ),
];

/// AC-FILES-39: what a command brings leaves a mark and takes nothing away while something of his is open, however long he
/// thinks; what he types stays there, and none of it reaches a terminal.
#[test]
fn a_command_takes_nothing_from_him_that_is_open() {
    let (mut repo, tabs) = tabs();
    for (row, (name, open, wrote)) in OVERLAYS.into_iter().enumerate() {
        if row > 0 {
            again(&mut repo, &tabs);
        }
        open(&mut repo);
        repo.app.driver.type_text("abc");
        for ask in [&tabs.there, &tabs.far] {
            deliver(
                &mut repo,
                json!({"ev": "focus_requested", "seq": 1, "env": "native", "terminal": ask}),
            );
        }
        repo.app.driver.type_text("d").advance(Duration::from_secs(2));
        repo.app.driver.type_text("ef");
        let text = repo.app.read(wrote);
        assert!(
            text.as_deref().is_some_and(|text| text.ends_with("abcdef")),
            "{name}: {text:?}"
        );
        assert_eq!(active(&mut repo.app).as_ref(), Some(&tabs.here), "{name}");
        for ask in [&tabs.there, &tabs.far] {
            assert!(repo.app.read(|r, _| r.is_marked(0, ask)), "{name}: no mark");
        }
        repo.app.driver.keys("escape escape");
        repo.app.driver.advance(Duration::from_secs(2));
        assert_eq!(
            active(&mut repo.app).as_ref(),
            Some(&tabs.here),
            "{name}: it came after all"
        );
    }
}

/// AC-FILES-39: a second start of the app is the user's own doing: the window comes whatever is open in it, a tab it names
/// gets its mark, and what is open stays with what he wrote there.
#[test]
fn a_second_start_raises_the_window_over_what_is_open() {
    let (mut repo, tabs) = tabs();
    for (row, (name, open, wrote)) in OVERLAYS.into_iter().enumerate() {
        if row > 0 {
            again(&mut repo, &tabs);
        }
        open(&mut repo);
        repo.app.driver.type_text("abc");
        let raised = |repo: &mut Repo| repo.app.read(|r, _| r.activations());
        let before = raised(&mut repo);
        deliver(&mut repo, json!({"ev": "app.activate", "seq": 1}));
        assert_eq!(raised(&mut repo), before + 1, "{name}: the window did not come");
        deliver(
            &mut repo,
            json!({"ev": "app.activate", "seq": 2, "terminal": tabs.there}),
        );
        assert_eq!(raised(&mut repo), before + 2, "{name}: nor for a tab");
        repo.app.driver.type_text("def");
        let text = repo.app.read(wrote);
        assert!(
            text.as_deref().is_some_and(|text| text.ends_with("abcdef")),
            "{name}: {text:?}"
        );
        assert_eq!(active(&mut repo.app).as_ref(), Some(&tabs.here), "{name}");
        assert!(repo.app.read(|r, _| r.is_marked(0, &tabs.there)), "{name}: no mark");
    }
}

/// A click on a notification or a tab in the tray asks for that tab: it comes whatever is open, and hears him.
#[test]
fn a_click_on_a_notification_shows_its_tab_over_what_is_open() {
    let (mut repo, tabs) = tabs();
    for (row, (name, open, _)) in OVERLAYS.into_iter().enumerate() {
        if row > 0 {
            again(&mut repo, &tabs);
        }
        open(&mut repo);
        errand(&mut repo, &tabs);
        assert_eq!(active(&mut repo.app).as_ref(), Some(&tabs.there), "{name}");
        repo.app.driver.type_text("z");
        repo.app
            .wait(name, |a| a.screen().is_some_and(|screen| screen.contains('z')));
    }
}

/// The tab under an open palette goes by a command: what he goes on typing is not for the terminal behind it.
#[test]
fn what_he_wrote_over_a_tab_that_goes_reaches_no_terminal() {
    let (mut repo, tabs) = tabs();
    run(&mut repo, "project.add");
    repo.app.driver.type_text("abc");
    repo.home.cli(&["terminal", "close", &tabs.here, "--force"], &[]);
    gone(&mut repo, &tabs);
    repo.app.driver.type_text("def");
    let kept = repo.app.read(query).is_some_and(|text| text.ends_with("abcdef"));
    let told = notice(&mut repo.app).is_some_and(|told| told.contains("were not used"));
    assert!(kept || told);
}

/// AC-FILES-35: a command that asks for its tab is told at once what became of it: in front, waiting for him to stop, or
/// only marked because something of his is open.
#[test]
fn a_command_with_focus_is_told_whether_its_tab_came() {
    let mut repo = Repo::start(true);
    let dir = repo.dir.to_str().expect("UTF-8").to_owned();
    repo.home.cli(&["terminal", "new", "--cwd", &dir], &[]);
    repo.app
        .wait("a prompt", |a| a.screen().is_some_and(|s| !s.trim().is_empty()));
    for (focus, typing, open) in [("shown", false, false), ("waits", true, false), ("marked", false, true)] {
        if typing {
            repo.app.driver.type_text("half a li");
        }
        if open {
            repo.app.driver.advance(Duration::from_secs(2));
            run(&mut repo, "palette.open");
        }
        let Repo { app, home, .. } = &mut repo;
        let answer = app.cli(home, &["terminal", "new", "--cwd", &dir, "--focus"]);
        assert_eq!(answer["focus"], focus, "{answer}");
        assert_eq!(answer["focused"], focus == "shown", "{answer}");
    }
}
