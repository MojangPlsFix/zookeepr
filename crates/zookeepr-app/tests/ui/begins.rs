//! What the user types or has open while an answer of a core is on its way: a tab that begins, a worktree that is being made.
//! The bridge stands still meanwhile, so that the answer comes when the test lets it.

use std::path::{Path, PathBuf};
use std::process::Command;

use zookeepr_app::vm::tabs::{PAGE, PENDING_PREFIX};

use crate::answers::told;
use crate::conn::{App, Home};
use crate::env_switch::{FAKE, switch, two_envs};
use crate::files::live::git;
use crate::tab_menu::choose;
use crate::tab_pins::{strip, wide};
use crate::targets::{self, act, active, beside_one_that_goes, editing, file_in_front, listed, typed, worktrees};

/// The bridges, which take and bring nothing until this goes.
pub(crate) struct Held(Vec<u32>);

impl Held {
    pub(crate) fn new(app: &mut App) -> Held {
        let held = Held(
            app.read(|r, _| r.bridge_pids())
                .into_iter()
                .map(|(_, pid)| pid)
                .collect(),
        );
        held.signal("-STOP");
        for pid in &held.0 {
            let stands = || {
                let state = Command::new("ps")
                    .args(["-o", "stat=", "-p", &pid.to_string()])
                    .output();
                state.expect("ps").stdout.contains(&b'T')
            };
            while !stands() {
                std::thread::yield_now();
            }
        }
        held
    }

    fn signal(&self, signal: &str) {
        for pid in &self.0 {
            let done = Command::new("kill").args([signal, &pid.to_string()]).status();
            assert!(done.expect("kill").success());
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.signal("-CONT");
    }
}

/// A new tab, which begins.
fn begin(app: &mut App) -> String {
    app.driver.keys("ctrl-shift-t").keys("enter");
    let key = active(app).expect("a tab");
    assert!(key.starts_with(PENDING_PREFIX), "{key}");
    key
}

fn run(app: &mut App, line: &str) {
    app.driver.type_text(line).keys("enter");
}

/// Waits until the shell wrote `file`.
fn written(app: &mut App, file: &Path) -> String {
    let text = || std::fs::read_to_string(file).unwrap_or_default().trim().to_owned();
    app.wait(&file.display().to_string(), |_| !text().is_empty());
    text()
}

fn folder(app: &mut App, worktree: &str) -> PathBuf {
    let of = worktrees(app).into_iter().find(|(id, _)| id == worktree);
    of.expect("a worktree").1.into()
}

/// AC-TABS-48: a tab that begins belongs to its worktree: what is typed in another one runs there, and what was typed into it runs in it,
/// without the user. Back there it is in front, as he left it.
#[test]
fn a_command_runs_in_the_worktree_the_user_looks_at() {
    let mut home = Home::new();
    let (mut app, _, first) = beside_one_that_goes(&mut home, true);
    let second = app.read(|r, cx| r.selected_worktree(cx)).expect("a worktree");
    let [here, there] = [&first, &second].map(|id| folder(&mut app, id));
    let theirs = strip(&mut app);
    for chord in [false, true] {
        let file = format!("where{chord}.txt");
        app.driver.click(&format!("panel.tree.row:{first}"));
        let before = strip(&mut app);
        let held = Held::new(&mut app);
        let begins = begin(&mut app);
        run(&mut app, &format!("echo begun > begun-{file}"));
        if chord {
            assert!(act(&mut app, "worktree.next"));
        } else {
            app.driver.click(&format!("panel.tree.row:{second}"));
        }
        assert_eq!(app.read(|r, cx| r.selected_worktree(cx)).as_ref(), Some(&second));
        assert_eq!(strip(&mut app), theirs, "the other's is not among them");
        assert_eq!(active(&mut app).as_ref(), theirs.first());
        run(&mut app, &format!("echo here > {file}"));
        app.driver.click(&format!("panel.tree.row:{first}"));
        assert_eq!(active(&mut app), Some(begins), "it was in front");
        app.driver.click(&format!("panel.tree.row:{second}"));
        drop(held);
        assert_eq!(written(&mut app, &there.join(&file)), "here");
        assert_eq!(written(&mut app, &here.join(format!("begun-{file}"))), "begun");
        assert!(!here.join(&file).exists());
        assert_eq!(active(&mut app).as_ref(), theirs.first(), "he stays");
        app.driver.click(&format!("panel.tree.row:{first}"));
        let new = listed(&home)
            .into_iter()
            .find(|id| !before.contains(id) && !theirs.contains(id));
        assert_eq!(active(&mut app), new);
        assert_eq!(strip(&mut app).len(), before.len() + 1);
    }
}

/// AC-TABS-48: the answer of a new tab brings it to the front only where the user waits in it.
#[test]
fn a_new_tab_comes_only_where_the_user_waits_for_it() {
    let mut home = Home::new();
    let mut app = wide(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    let one = active(&mut app).expect("a tab");
    let here = app.read(|r, cx| r.selected_worktree(cx)).expect("a worktree");
    let dir = folder(&mut app, &here);

    // He goes back to the one he came from, and types on.
    let held = Held::new(&mut app);
    begin(&mut app);
    app.driver.keys("ctrl-shift-tab").type_text("echo go");
    drop(held);
    app.wait("the second", |a| {
        strip(a).iter().filter(|id| id.starts_with("t_")).count() == 2
    });
    assert_eq!(active(&mut app).as_ref(), Some(&one));
    run(&mut app, "es-on > on.txt");
    assert_eq!(written(&mut app, &dir.join("on.txt")), "goes-on");

    // He writes in a window, and in a step.
    for (id, open) in [("tab.rename", true), ("project.add", false)] {
        let before = listed(&home).len();
        let held = Held::new(&mut app);
        begin(&mut app);
        app.driver.keys("ctrl-shift-tab").keys("ctrl-shift-tab");
        assert!(act(&mut app, id));
        app.driver.type_text("ab");
        drop(held);
        app.wait("the next", |a| {
            let tabs = strip(a);
            tabs.len() == before + 1 && tabs.iter().all(|id| id.starts_with("t_"))
        });
        app.driver.type_text("c");
        if open {
            assert!(editing(&mut app));
        } else {
            assert!(typed(&mut app).is_some_and(|text| text.ends_with("abc")));
        }
        app.driver.keys("escape").keys("escape");
    }

    // Two begin; he types into the second.
    let before = listed(&home).len();
    let held = Held::new(&mut app);
    begin(&mut app);
    let second = begin(&mut app);
    app.driver.type_text("echo sec");
    assert_eq!(active(&mut app), Some(second));
    drop(held);
    app.wait("both", |a| {
        let tabs = strip(a);
        tabs.len() == before + 2 && tabs.iter().all(|id| id.starts_with("t_"))
    });
    assert_eq!(active(&mut app), strip(&mut app).pop());
    run(&mut app, "ond > second.txt");
    assert_eq!(written(&mut app, &dir.join("second.txt")), "second");
    assert_eq!(told(&mut app), None);
}

/// AC-TABS-48: what was typed into a tab that begins goes into it while another environment shows, and so into one that is
/// not drawn yet. With the window closed he reads that it does not.
#[test]
fn typed_keys_reach_their_tab_from_another_environment() {
    let (mut app, native, _fake) = two_envs();
    app.new_tab_and_run("echo one", "one");
    let here = app.read(|r, cx| r.selected_worktree(cx)).expect("a worktree");
    let dir = folder(&mut app, &here);
    let held = Held::new(&mut app);
    begin(&mut app);
    run(&mut app, "echo mine > mine.txt");
    switch(&mut app, FAKE);
    drop(held);
    assert_eq!(written(&mut app, &dir.join("mine.txt")), "mine");
    let new = listed(&native);
    switch(&mut app, "native");
    assert_eq!(active(&mut app).as_ref(), new.last(), "it shows as he left it");
    app.wait("its line", |a| {
        a.screen().is_some_and(|screen| screen.contains("mine.txt"))
    });

    // Back at a tab, typed before it is drawn again, and gone.
    switch(&mut app, FAKE);
    let held = Held::new(&mut app);
    switch(&mut app, "native");
    run(&mut app, "echo soon > soon.txt");
    switch(&mut app, FAKE);
    drop(held);
    assert_eq!(written(&mut app, &dir.join("soon.txt")), "soon");
    switch(&mut app, "native");
    app.wait("its line", |a| {
        a.screen().is_some_and(|screen| screen.contains("soon.txt"))
    });

    let _held = Held::new(&mut app);
    begin(&mut app);
    app.driver.type_text("echo gone");
    let root = app.root.clone();
    app.driver.cx.update(|cx| root.update(cx, |r, cx| r.detach_window(cx)));
    let text = told(&mut app).expect("a word");
    assert!(text.contains("What you typed into the new tab was not sent"), "{text}");
}

/// AC-TABS-48: however many tabs begin at once, each runs what was typed into it.
#[test]
fn every_tab_that_begins_runs_its_command() {
    let (mut app, _native, _fake) = two_envs();
    app.new_tab_and_run("echo one", "one");
    let here = app.read(|r, cx| r.selected_worktree(cx)).expect("a worktree");
    let dir = folder(&mut app, &here);
    let held = Held::new(&mut app);
    for n in 0..6 {
        begin(&mut app);
        run(&mut app, &format!("echo {n} > many-{n}.txt"));
    }
    drop(held);
    for n in 0..6 {
        assert_eq!(written(&mut app, &dir.join(format!("many-{n}.txt"))), n.to_string());
    }
    assert_eq!(told(&mut app), None);
}

/// Several lines pasted into a tab that is not drawn yet, whose program marks no pasted text, ask over nothing else: he reads that
/// they were not sent.
#[test]
fn lines_pasted_into_a_tab_he_has_left_are_told() {
    const NOT_SENT: &str = "The lines you pasted into another tab were not sent. Paste them there again.";
    let (mut app, _native, _fake) = two_envs();
    app.new_tab_and_run("echo one", "one");
    app.new_tab_and_run("echo ready; exec cat", "ready");
    let cat = active(&mut app).expect("a tab");
    let paste = |app: &mut App| {
        switch(app, FAKE);
        let held = Held::new(app);
        switch(app, "native");
        assert_eq!(active(app).as_ref(), Some(&cat));
        app.driver
            .cx
            .update(|cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("a\nb".to_owned())));
        app.driver.keys("ctrl-shift-v");
        held
    };
    let asks = |app: &mut App| app.read(|r, cx| r.dialog(cx).is_some());

    let held = paste(&mut app);
    drop(held);
    app.wait("the question", asks);
    app.driver.keys("escape");

    let held = paste(&mut app);
    switch(&mut app, FAKE);
    drop(held);
    app.wait("the word from elsewhere", |a| {
        told(a).is_some_and(|text| text.ends_with(NOT_SENT) && text != NOT_SENT)
    });
    assert!(!asks(&mut app));

    let held = paste(&mut app);
    app.driver.keys("ctrl-shift-p").type_text("wo");
    drop(held);
    app.wait("the word over the palette", |a| told(a).as_deref() == Some(NOT_SENT));
    assert!(!asks(&mut app));
    app.driver.type_text("r");
    assert_eq!(typed(&mut app).as_deref(), Some("wor"));
}

/// He reads that typed keys were lost only where he typed any, and into a tab that would have had them.
#[test]
fn only_keys_that_were_typed_for_a_tab_are_told_lost() {
    let close = |app: &mut App| {
        let root = app.root.clone();
        app.driver.cx.update(|cx| root.update(cx, |r, cx| r.detach_window(cx)));
        told(app)
    };
    let (mut app, _native, _fake) = two_envs();
    app.in_project();
    let held = Held::new(&mut app);
    app.driver.keys("ctrl-shift-t");
    assert!(active(&mut app).is_some_and(|key| key.starts_with(PENDING_PREFIX)));
    // Of the key that chose it, which it did not get.
    let keystroke = gpui::Keystroke::parse("enter").expect("a key");
    app.driver
        .dispatch(gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }));
    assert_eq!(close(&mut app), None, "a release alone");
    drop(held);

    let (mut app, _native, _fake) = two_envs();
    app.new_tab_and_run("echo one", "one");
    run(&mut app, "exit 3");
    let tab = active(&mut app).expect("a tab");
    app.wait("its end", |a| {
        a.read(|r, _| r.terminals().iter().any(|t| t.id.as_str() == tab && !t.running))
    });
    switch(&mut app, FAKE);
    let _held = Held::new(&mut app);
    switch(&mut app, "native");
    app.driver.type_text("x");
    assert_eq!(close(&mut app), None, "its program had ended");
}

/// DECISIONS "An action means what was seen": a worktree that gets ready does not take away what the user writes meanwhile.
#[test]
fn a_worktree_that_gets_ready_leaves_a_step_open() {
    let (mut app, native, _fake) = two_envs();
    let dir = native.root.join("repo");
    std::fs::create_dir_all(&dir).expect("the folder");
    let commit = ["commit", "-q", "--allow-empty", "-m", "first"];
    for args in [&["init", "-q", "-b", "main"][..], &commit, &["branch", "made-old"]] {
        git(&native, &dir, args);
    }
    native.cli(&["project", "add", dir.to_str().expect("UTF-8")], &[]);
    let main = |a: &mut App| worktrees(a).into_iter().find(|(_, path)| path.ends_with("repo"));
    app.wait("the repository", |a| main(a).is_some());
    let (main, _) = main(&mut app).expect("its checkout");
    app.driver.click(&format!("panel.tree.row:{main}"));
    assert!(act(&mut app, "worktree.create"));
    app.driver.type_text("made");
    app.wait("the branches", |a| {
        a.read(|r, cx| {
            let step = r.palette().expect("the step").read(cx).palette();
            step.items().iter().any(|item| item.id == "branch:made-old")
        })
    });
    let held = Held::new(&mut app);
    app.driver.keys("enter").keys("ctrl-shift-n").type_text("nex");
    drop(held);
    app.wait("the word", |a| told(a).as_deref() == Some("made is ready."));
    app.driver.type_text("t");
    assert_eq!(typed(&mut app).as_deref(), Some("next"));
    app.driver.capture();
    assert_eq!(
        app.read(|r, cx| r.selected_worktree(cx)),
        Some(main),
        "he stays where he is"
    );
    app.wait("the row", |a| {
        worktrees(a).iter().any(|(_, path)| path.ends_with("made"))
    });
    app.driver.keys("escape");
    let (made, _) = worktrees(&mut app)
        .into_iter()
        .find(|(_, path)| path.ends_with("made"))
        .expect("the worktree");
    app.driver.click(&format!("panel.tree.row:{made}"));
    app.wait("its shell", |a| {
        a.screen().is_some_and(|screen| !screen.trim().is_empty())
    });
}

/// AC-MENU-05: with a file in front no tab is: the terminal behind it may end under any menu, and under the palette.
#[test]
fn a_terminal_behind_a_file_ends_under_what_is_open() {
    type Opens = fn(&mut App);
    let open: [(&str, Opens); 4] = [
        ("the menu of a file", |a| {
            a.driver.right_click(targets::FILE);
        }),
        ("the menu of its tab", |a| {
            a.driver.right_click("tabs.page");
        }),
        ("the palette", |a| {
            a.driver.keys("ctrl-shift-p").type_text("close");
        }),
        ("an Edit window", |a| {
            let project = a.read(|r, cx| r.projects().read(cx).tree().projects()[0].project.id.clone());
            a.driver.right_click(&format!("panel.tree.row:{}", project.as_str()));
            choose(a, "project.rename");
        }),
    ];
    for (what, open) in open {
        let mut home = Home::new();
        let (mut app, [behind, other]) = file_in_front(&mut home);
        open(&mut app);
        let is_open =
            |a: &mut App| a.read(|r, _| r.menu().is_some() || r.palette().is_some() || r.edit_modal().is_some());
        assert!(is_open(&mut app), "{what}");
        home.cli(&["terminal", "close", &behind, "--force"], &[]);
        app.wait("the tab to go", |a| !strip(a).contains(&behind));
        app.driver.capture();
        assert!(is_open(&mut app), "{what}");
        assert_eq!(strip(&mut app), [PAGE, other.as_str()]);
    }
}
