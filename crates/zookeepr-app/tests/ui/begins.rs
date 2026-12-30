//! What the user types or has open while an answer of a core is on its way: a tab that begins, a worktree that is being made.
//! The bridge stands still meanwhile, so that the answer comes when the test lets it.

use std::path::{Path, PathBuf};
use std::process::Command;

use zookeepr_app::vm::tabs::PENDING_PREFIX;

use crate::conn::{App, Home};
use crate::tab_pins::strip;
use crate::targets::{act, active, beside_one_that_goes, worktrees};

/// The bridges, which take and bring nothing until this goes.
struct Held(Vec<u32>);

impl Held {
    fn new(app: &mut App) -> Held {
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

/// AC-TABS-48: a tab that begins belongs to its worktree: what is typed in another one runs there. Back there it is in front, as
/// he left it.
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
        let held = Held::new(&mut app);
        let begins = begin(&mut app);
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
        assert!(!here.join(&file).exists());
    }
}
