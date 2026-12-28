//! The files and changes of a repository that changes while they are shown, with a real shell beside them and the CLI in
//! it.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use zookeepr_app::ui::window::AppConfig;
use zookeepr_app::vm::files::state::Page;
use zookeepr_proto::msg::Settings;

use crate::conn::{App, Home};
use crate::harness::{Backend, report::untimed, zookeepr_bin};

pub(super) struct Repo {
    pub(super) app: App,
    pub(super) home: Home,
    pub(super) dir: PathBuf,
}

/// The changes of a repository with `files` files of `lines` lines each that all changed, in a window that `backend`
/// draws: the app and its home, for the frame times.
pub(crate) fn large(files: usize, lines: usize, backend: Backend) -> (App, Home) {
    let mut home = Home::new();
    let dir = home.root.join("fakehome").join("work");
    let write = |kind: &str| {
        for file in 0..files {
            let folder = dir.join(format!("src/part{}", file / 10));
            std::fs::create_dir_all(&folder).expect("the folder");
            let line = |n| {
                format!("    export const {kind}{n} = load(\"{file}\", {{ depth: {n}, of: items[{n}] }}); // {kind}\n")
            };
            let text: String = (0..lines).map(line).collect();
            std::fs::write(folder.join(format!("file{file}.ts")), text).expect("a file");
        }
    };
    write("old");
    git(&home, &dir, &["init", "-q", "-b", "main"]);
    git(&home, &dir, &["add", "."]);
    git(&home, &dir, &["commit", "-qm", "first"]);
    write("new");
    let mut app = App::open_in(vec![home.spec()], None, Settings::default(), backend, (1280.0, 800.0));
    app.connected(&mut home);
    untimed(|| home.cli(&["project", "add", dir.to_str().expect("UTF-8")], &[]));
    app.wait("the worktree", |a| a.read(crate::conn::has_worktree));
    app.wait("git's answer", |a| a.read(|r, cx| r.files_hub().read(cx).files().git()));
    app.driver.keys("ctrl-shift-.");
    app.wait("the first diff", |a| {
        a.read(|r, cx| {
            let files = r.files_hub().read(cx).files();
            files.at_rest()
                && files
                    .view()
                    .is_some_and(|view| view.blocks.first().is_some_and(|b| b.doc.is_some()))
        })
    });
    (app, home)
}

/// A folder with the one file `name` of `text` in it, open on the page, in a window that `backend` draws.
pub(crate) fn reading(name: &str, text: &str, backend: Backend) -> (App, Home) {
    let mut home = Home::new();
    let dir = home.root.join("fakehome").join("work");
    std::fs::create_dir_all(&dir).expect("the folder");
    std::fs::write(dir.join(name), text).expect("a file");
    let mut app = App::open_in(vec![home.spec()], None, Settings::default(), backend, (1280.0, 800.0));
    app.connected(&mut home);
    untimed(|| home.cli(&["project", "add", "--folder", dir.to_str().expect("UTF-8")], &[]));
    app.wait("the worktree", |a| a.read(crate::conn::has_worktree));
    app.driver.keys("ctrl-shift-g");
    let row = format!("files.tree.row:{name}");
    app.wait("the file", |a| a.driver.layout().has_id(&row));
    app.driver.click(&row);
    app.wait("the page", |a| {
        a.read(|r, cx| r.files_hub().read(cx).files().at_rest() && r.files_page_shown())
    });
    (app, home)
}

pub(super) fn git(home: &Home, dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(dir)
        .env_clear()
        .envs(home.env())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("UTF-8")
}

fn lines(range: std::ops::Range<u32>) -> String {
    range.map(|n| format!("line {n}\n")).collect()
}

impl Repo {
    /// `a.txt` and `src/b.txt` are committed, and in both one line is changed since. `git`: whether it is a repository.
    pub(super) fn start(repository: bool) -> Repo {
        Repo::start_in(Home::new(), repository)
    }

    /// [`Repo::start`] with `text` in `a.txt`.
    pub(super) fn start_with(text: &str) -> Repo {
        let repo = Repo::start(true);
        std::fs::write(repo.dir.join("a.txt"), text).expect("a file");
        repo.refresh();
        repo
    }

    pub(super) fn start_in(home: Home, repository: bool) -> Repo {
        Repo::start_as(home, repository, None)
    }

    /// [`Repo::start_in`] in an app with settings.
    pub(super) fn start_as(mut home: Home, repository: bool, config: Option<AppConfig>) -> Repo {
        let dir = home.root.join("fakehome").join("work");
        std::fs::create_dir_all(dir.join("src")).expect("the folder");
        let write = |name: &str, text: String| std::fs::write(dir.join(name), text).expect("a file");
        write("a.txt", lines(1..30));
        write("src/b.txt", lines(1..30));
        let folder: &[&str] = if repository {
            git(&home, &dir, &["init", "-q", "-b", "main"]);
            git(&home, &dir, &["add", "."]);
            git(&home, &dir, &["commit", "-qm", "first"]);
            write("a.txt", lines(1..30).replace("line 5\n", "line five\n"));
            write("src/b.txt", lines(1..30).replace("line 9\n", "line nine\nline 9½\n"));
            &[]
        } else {
            &["--folder"]
        };
        let mut app = App::open_with_config(&home, config);
        app.connected(&mut home);
        let path = dir.to_str().expect("UTF-8").to_owned();
        let args: Vec<&str> = ["project", "add"]
            .iter()
            .chain(folder)
            .copied()
            .chain([path.as_str()])
            .collect();
        untimed(|| home.cli(&args, &[]));
        app.wait("the worktree", |a| a.read(crate::conn::has_worktree));
        let mut repo = Repo { app, home, dir };
        repo.app.driver.keys("ctrl-shift-g");
        repo.wait("the files", |_| true);
        repo
    }

    /// Until `done` is so, with nothing asked of the core any more.
    pub(super) fn wait(&mut self, what: &str, mut done: impl FnMut(&mut App) -> bool) {
        self.app.wait(what, |a| {
            a.read(|r, cx| r.files_open(cx) && r.files_hub().read(cx).files().at_rest()) && done(a)
        });
    }

    pub(super) fn changes(&mut self) {
        self.wait("git's answer", |a| a.driver.layout().has_id("files.side.changes"));
        self.app.driver.click("files.side.changes");
        self.wait("the changes", |a| {
            a.driver.layout().has_id("changes.row:unstaged/a.txt")
        });
    }

    /// The core looks at the repository again, as after a command in a terminal.
    pub(super) fn refresh(&self) {
        self.home.cli(&["worktree", "list", "--refresh"], &[]);
    }

    fn status(&self) -> String {
        git(&self.home, &self.dir, &["status", "--porcelain"])
    }

    pub(super) fn page(&mut self) -> Option<Page> {
        self.app.read(|r, cx| r.files_hub().read(cx).files().page().cloned())
    }

    /// The numbers of the strip's button.
    fn counted(&mut self) -> (u32, u32) {
        self.app.read(|r, cx| {
            let lines = r.files_hub().read(cx).files().lines();
            (lines.added, lines.removed)
        })
    }

    /// `zookeepr <args>` in terminal `terminal` of this worktree, the window drawing until it answered.
    pub(super) fn run(&mut self, terminal: &str, args: &[&str]) -> Value {
        let mut command = Command::new(zookeepr_bin());
        command
            .args(args)
            .env_clear()
            .envs(self.home.env())
            .env("ZOOKEEPR_TERMINAL_ID", terminal);
        let run = std::thread::spawn(move || command.output().expect("the CLI"));
        self.app.wait("the CLI", |_| run.is_finished());
        let out = run.join().expect("the CLI's thread");
        serde_json::from_slice(&out.stdout).unwrap_or_else(|err| panic!("{args:?}: {err}: {out:?}"))
    }
}

/// AC-FILES-05: a file goes into the index and out of it again by its button and by its key, and the list follows.
#[test]
fn staging_from_the_list() {
    let mut repo = Repo::start(true);
    repo.changes();
    assert_eq!(repo.counted(), (3, 2));
    repo.app.driver.hover("changes.row:unstaged/a.txt");
    repo.app.driver.click("changes.row:unstaged/a.txt.stage");
    repo.wait("the staged file", |a| {
        a.driver.layout().has_id("changes.row:staged/a.txt")
    });
    assert_eq!(repo.status(), "M  a.txt\n M src/b.txt\n");
    assert_eq!(repo.counted(), (3, 2), "nothing changed in the files");

    // The key is of the row under the cursor; the shortcut that opens the sidebar puts the focus there.
    repo.app.driver.click("changes.row:staged/a.txt");
    repo.app.driver.keys("ctrl-shift-g ctrl-shift-g -");
    repo.wait("the file back", |a| {
        a.driver.layout().has_id("changes.row:unstaged/a.txt")
    });
    assert_eq!(repo.status(), " M a.txt\n M src/b.txt\n");
}

/// AC-FILES-19: one change of a file goes into the index by the button at its end and out again by the key, the other one
/// stays; selected lines go alone.
#[test]
fn one_change_is_staged_alone() {
    let mut repo = Repo::start_with(
        &lines(1..30)
            .replace("line 5\n", "line five\n")
            .replace("line 25\n", "new 25\nnew 26\n"),
    );
    repo.changes();
    repo.app.driver.click("changes.row:unstaged/a.txt");
    repo.wait("the diff", |a| a.driver.layout().has_id("page.gap:unstaged/a.txt:0"));
    let staged = |repo: &Repo| git(&repo.home, &repo.dir, &["diff", "--cached", "-U0", "--", "a.txt"]);
    let has = |text: &str, line: &str| text.lines().any(|l| l == line);

    repo.app.driver.keys("ctrl-shift-.");
    let button = |repo: &mut Repo| {
        let shot = repo.app.driver.layout();
        let buttons = shot.ids_matching("page.change:");
        assert_eq!(buttons.len(), 1, "{buttons:?}");
        buttons[0].id.clone()
    };
    let id = button(&mut repo);
    repo.app.driver.click(&id);
    repo.wait("the staged change", |a| {
        a.driver.layout().has_id("changes.row:staged/a.txt")
    });
    let index = staged(&repo);
    assert!(has(&index, "+line five") && !has(&index, "+new 25"), "{index}");

    // Out again, by the key, on the staged diff.
    repo.app.driver.click("changes.row:staged/a.txt").keys("ctrl-shift-. -");
    repo.wait("nothing staged", |a| {
        !a.driver.layout().has_id("changes.row:staged/a.txt")
    });
    assert_eq!(staged(&repo), "");
}

/// AC-FILES-09: what an editor writes shows by itself, in the list, the open diff and the numbers; the place read stays.
#[test]
fn an_edit_from_outside_shows_by_itself() {
    let mut repo = Repo::start(true);
    repo.changes();
    repo.app.driver.click("changes.row:unstaged/src/b.txt");
    repo.wait("the diff", |a| a.driver.layout().has_id("page.file:unstaged/src/b.txt"));
    let top = |a: &mut App| a.driver.layout().bounds_of("page.file:unstaged/src/b.txt").y;
    let before = top(&mut repo.app);
    let text = lines(1..30).replace("line 5\n", "line five\nand\nmore\n");
    std::fs::write(repo.dir.join("a.txt"), text).expect("an edit");
    std::fs::write(repo.dir.join("new.txt"), "new\n").expect("a file");
    repo.refresh();
    repo.wait("the new file", |a| {
        let shot = a.driver.layout();
        shot.has_id("changes.row:unstaged/new.txt")
    });
    repo.wait("the lines", |a| {
        a.read(|r, cx| r.files_hub().read(cx).files().lines().added == 6)
    });
    assert_eq!(top(&mut repo.app), before, "the file read stays where it is");
}

/// AC-FILES-07: what was left out between and beside the changes opens in place; the lines read stay where they are.
#[test]
fn unchanged_lines_open_in_place() {
    let mut repo = Repo::start(true);
    repo.changes();
    repo.app.driver.click("changes.row:unstaged/a.txt");
    repo.wait("the diff", |a| a.driver.layout().has_id("page.gap:unstaged/a.txt:0"));
    let rows = |a: &mut App| {
        a.read(|r, cx| {
            let files = r.files_hub().read(cx).files();
            let blocks = &files.view().expect("the changes").blocks;
            let block = blocks.iter().find(|block| block.path() == "a.txt");
            block.expect("the file").rows.len()
        })
    };
    // Lines 1–8 with the change, and one row for 9–29.
    assert_eq!(rows(&mut repo.app), 10);
    repo.app.driver.click("page.gap:unstaged/a.txt:0");
    repo.wait("all lines", |a| rows(a) == 30);
    assert!(
        repo.app
            .driver
            .layout()
            .ids_matching("page.gap:unstaged/a.txt")
            .is_empty()
    );
}

/// AC-FILES-12: a folder without git has its files, and neither changes nor numbers.
#[test]
fn a_folder_without_git_has_no_changes() {
    let mut repo = Repo::start(false);
    let shot = repo.app.driver.layout();
    assert!(shot.has_id("files.tree.row:a.txt") && shot.has_id("tabs.files"));
    assert!(!shot.has_id("files.side.changes"));
    assert_eq!(repo.counted(), (0, 0));
    repo.app.driver.click("files.tree.row:a.txt");
    repo.wait("the file", |a| a.driver.layout().has_id("page.code"));
}

/// AC-FILES-06: what is typed while the tab is in front never reaches the shell behind it; Escape brings the shell back.
#[test]
fn nothing_typed_reaches_the_covered_terminal() {
    let mut repo = Repo::start(true);
    repo.app.new_tab_and_run("echo hi", "hi");
    repo.app.driver.click("files.tree.row:a.txt");
    repo.wait("the file", |a| a.driver.layout().has_id("page.code"));
    repo.app.driver.type_text("echo leaked").keys("enter");
    repo.app.driver.keys("escape");
    repo.app.driver.type_text("echo back").keys("enter");
    repo.app.wait("the shell", |a| {
        a.screen().is_some_and(|s| s.lines().any(|line| line.trim() == "back"))
    });
    let screen = repo.app.screen().expect("the terminal's screen");
    assert!(!screen.contains("leaked"), "{screen}");
}

/// AC-FILES-10: an agent shows a file and the changes. Without `--focus` the tab only stands there, and it takes nothing
/// away from who reads.
#[test]
fn an_agent_shows_a_file_and_the_changes() {
    let mut repo = Repo::start(true);
    let dir = repo.dir.to_str().expect("UTF-8").to_owned();
    let made = repo.home.cli(&["terminal", "new", "--cwd", &dir], &[]);
    let terminal = made["id"].as_str().expect("an id").to_owned();
    repo.app.wait("the tab", |a| a.read(|r, _| r.active_tab().is_some()));

    let said = repo.run(&terminal, &["files", "open", "src/b.txt"]);
    assert_eq!(said["ok"], json!(true), "{said}");
    assert_eq!(repo.page(), Some(Page::File("src/b.txt".into())));
    let shot = repo.app.driver.layout();
    assert!(
        shot.has_id("tabs.page") && !shot.has_id("page"),
        "the terminal stays in front"
    );

    let said = repo.run(&terminal, &["files", "open", "a.txt", "--line", "7", "--focus"]);
    assert_eq!(said["ok"], json!(true), "{said}");
    repo.wait("the file", |a| a.driver.layout().has_id("page.code"));

    // The user reads it now.
    let said = repo.run(&terminal, &["changes", "open"]);
    assert_eq!(said["error"]["code"], "conflict", "{said}");
    assert_eq!(repo.page(), Some(Page::File("a.txt".into())));
    let said = repo.run(&terminal, &["changes", "open", "--focus"]);
    assert_eq!(said["ok"], json!(true), "{said}");
    repo.wait("the changes", |a| a.driver.layout().has_id("page.file:unstaged/a.txt"));
    assert_eq!(repo.page(), Some(Page::Changes));
}

/// AC-FILES-11: a file is given to the agent of the worktree as text in its input; sending it is the user's.
#[test]
fn a_file_is_given_to_the_agent() {
    let home = Home::new();
    home.fake_claude_launch("print up\nemit 7501 state=working app=claude\nwait input a.txt\nprint given\nwait input \\r\nprint sent\nwait ctl\n");
    let mut repo = Repo::start_in(home, true);
    let dir = repo.dir.to_str().expect("UTF-8").to_owned();
    repo.app
        .cli(&repo.home, &["agent", "spawn", "claude", "--focus", "--cwd", &dir]);
    repo.app.wait("the agent", |a| {
        a.read(|r, _| r.terminals().iter().any(|t| t.status.is_some())) && a.screen().is_some_and(|s| s.contains("up"))
    });

    repo.app.driver.click("files.tree.row:a.txt");
    repo.wait("the file", |a| a.driver.layout().has_id("page.code"));
    let (root, window) = (repo.app.root.clone(), repo.app.driver.window);
    let gave = repo.app.driver.cx.update_window(window, |_, window, cx| {
        root.update(cx, |r, cx| r.run_action("file.give", window, cx))
    });
    assert_eq!(gave.ok(), Some(true));
    repo.app
        .wait("the path", |a| a.screen().is_some_and(|s| s.contains("given")));
    assert!(!repo.app.driver.layout().has_id("page"), "the agent is in front");
    let screen = repo.app.screen().expect("the terminal's screen");
    assert!(!screen.contains("sent"), "Enter is the user's: {screen}");
    repo.app.driver.keys("enter");
    repo.app
        .wait("his Enter", |a| a.screen().is_some_and(|s| s.contains("sent")));
}

/// AC-FILES-28: a branch wholly in `origin/main` adds nothing to it, and the page says that; the local `main` that nobody
/// pulled is another base, however it is chosen.
#[test]
fn another_base_is_compared_with_however_it_is_chosen() {
    let mut repo = Repo::start(true);
    let run = |args: &[&str]| git(&repo.home, &repo.dir, args);
    for at in 0..60 {
        run(&["branch", &format!("topic/main-{at}")]);
    }
    run(&["checkout", "-q", "-b", "release/1"]);
    for at in 0..700 {
        std::fs::write(repo.dir.join(format!("new-{at}.txt")), "one\n").expect("a file");
    }
    run(&["add", "-A"]);
    run(&["commit", "-qm", "many"]);
    run(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    run(&["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
    repo.refresh();
    repo.app.driver.click("files.side.changes");
    repo.wait("the bases", |a| {
        a.read(|r, cx| r.files_hub().read(cx).files().bases().is_some())
    });
    let shown = |a: &mut App| {
        a.read(|r, cx| {
            let files = r.files_hub().read(cx).files();
            (format!("{:?}", files.against()), files.list.files().len())
        })
    };
    type Way = (&'static str, fn(&mut App));
    let ways: [Way; 4] = [
        ("typed", |a| {
            a.driver.click("changes.against").type_text("main").keys("enter");
        }),
        ("arrows", |a| {
            let at = a.read(|r, cx| {
                let bases = r.files_hub().read(cx).files().bases().expect("bases").clone();
                let mut others = bases.branches.into_iter().filter(|name| *name != "origin/main");
                1 + others.position(|name| name == "main").expect("main")
            });
            a.driver.click("changes.against");
            for _ in 0..at {
                a.driver.keys("down");
            }
            a.driver.keys("enter");
        }),
        ("click", |a| {
            a.driver
                .click("changes.against")
                .type_text("main")
                .click("palette.row:base:main");
        }),
        ("the button again", |a| {
            a.driver.click("changes.against").type_text("main").keys("enter");
        }),
    ];
    repo.app.driver.click("changes.against");
    repo.wait("the usual base", |a| {
        shown(a) == ("Branch(\"origin/main\")".to_owned(), 0)
    });
    for (way, choose) in ways {
        repo.app
            .driver
            .click("changes.against")
            .type_text("origin/main")
            .keys("enter");
        repo.wait("nothing against origin/main", |a| {
            shown(a) == ("Branch(\"origin/main\")".to_owned(), 0)
        });
        choose(&mut repo.app);
        repo.wait(way, |a| shown(a).0 == "Branch(\"main\")");
        assert_eq!(shown(&mut repo.app).1, 702, "{way}");
    }
    // Back from what is not committed it is the one he chose, not the usual one.
    repo.app.driver.click("changes.not_committed");
    repo.wait("nothing is uncommitted", |a| shown(a) == ("Commit".to_owned(), 0));
    repo.app.driver.click("changes.against");
    repo.wait("his base", |a| shown(a) == ("Branch(\"main\")".to_owned(), 702));
}

/// AC-TREE-04: a worktree shows its branch where its folder has another name, and follows a `git switch`.
#[test]
fn a_worktree_shows_its_branch_where_its_name_does_not_say_it() {
    let mut repo = Repo::start(true);
    for (folder, branch) in [("s1", "agent/s1"), ("s5", "next"), ("login-fix", "login-fix")] {
        let path = format!("../{folder}");
        git(&repo.home, &repo.dir, &["worktree", "add", "-q", &path, "-b", branch]);
    }
    let shown = |repo: &mut Repo| {
        repo.refresh();
        let listed = repo.home.cli(&["worktree", "list"], &[]);
        let rows = listed
            .as_array()
            .or_else(|| listed["worktrees"].as_array())
            .expect("worktrees");
        let id = |name: &str| {
            let row = rows.iter().find(|w| w["name"] == name).expect("listed");
            row["id"].as_str().expect("an id").to_owned()
        };
        let ids: Vec<String> = ["work", "s1", "s5", "login-fix"].map(id).into();
        move |a: &mut App| {
            let layout = a.driver.layout();
            (ids.iter())
                .filter(|id| layout.has_id(&format!("panel.tree.row.name:{id}")))
                .map(|id| layout.has_id(&format!("panel.tree.row.branch:{id}")))
                .collect::<Vec<bool>>()
        }
    };
    let beside = shown(&mut repo);
    repo.app
        .wait("the branches", |a| beside(a) == [false, true, true, false]);

    let s5 = repo.dir.with_file_name("s5");
    git(&repo.home, &s5, &["switch", "-q", "-c", "s5"]);
    let beside = shown(&mut repo);
    repo.app
        .wait("the name says it", |a| beside(a) == [false, true, false, false]);
}
