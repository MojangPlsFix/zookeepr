//! Where the user is when he asks a core for something, and what he does until it answers: from wherever he asked it comes to the
//! front, unless he has opened or written something since.

use crate::conn::App;
use crate::files::live::Repo;
use crate::pal::terminal_focused;
use crate::palette_modes::through_core::clone::server;
use crate::targets::{act, active, listed, worktrees};

type Goes = fn(&mut Repo);

/// Every place he can ask from, with the keyboard there and something written where one writes.
const PLACES: [(&str, Goes); 8] = [
    ("the terminal", |_| {}),
    ("the filter of the projects", |repo| {
        repo.app.driver.keys("ctrl-shift-s").type_text("wo");
    }),
    ("the tree", |repo| {
        repo.app.driver.keys("ctrl-shift-e").keys("down");
    }),
    ("Find a file", |repo| {
        assert!(act(&mut repo.app, "files.find"));
        repo.app.driver.type_text("a");
    }),
    ("a comment", |repo| {
        repo.changes();
        repo.app.driver.click("changes.row:unstaged/a.txt");
        repo.wait("the diff", |a| {
            a.read(|r, cx| {
                let files = r.files_hub().read(cx).files();
                files.changes.blocks.first().is_some_and(|block| block.doc.is_some())
            })
        });
        repo.app.driver.keys("n c").type_text("why");
        let writes = |a: &mut App| a.read(|r, cx| r.files_hub().read(cx).files().comments.open().is_some());
        assert!(writes(&mut repo.app));
    }),
    ("the find line", |repo| {
        repo.app.driver.keys("ctrl-shift-f").type_text("wo");
    }),
    ("the settings", |repo| {
        assert!(act(&mut repo.app, "settings.open"));
        repo.app.driver.type_text("font");
    }),
    ("the palette", |repo| {
        repo.app.driver.keys("ctrl-shift-p");
    }),
];

fn current(app: &mut App) -> String {
    let id = app.read(|r, cx| r.selected_worktree(cx)).expect("a worktree");
    let all = worktrees(app);
    all.into_iter().find(|(of, _)| *of == id).expect("listed").1
}

/// In the first project's own tab, with nothing open.
fn at_home(repo: &mut Repo) {
    let home = repo.dir.to_string_lossy().into_owned();
    let (id, _) = worktrees(&mut repo.app)
        .into_iter()
        .find(|(_, path)| *path == home)
        .expect("it");
    let (root, window) = (repo.app.root.clone(), repo.app.driver.window);
    for _ in 0..3 {
        repo.app.driver.keys("escape");
    }
    let went = repo.app.driver.cx.update_window(window, |_, window, cx| {
        root.update(cx, |r, cx| r.hand(cx).open_worktree(&id, window, cx))
    });
    went.expect("the window");
    repo.app.driver.cx.run_until_parked();
    assert!(!repo.app.read(|r, _| r.settings().is_some()));
    assert!(terminal_focused(&mut repo.app.driver));
}

/// Asks for action `id`: in the palette where that is open.
fn ask(repo: &mut Repo, id: &str) {
    let title = repo.app.read(|r, cx| {
        let step = r.palette()?.read(cx).palette();
        Some(step.items().iter().find(|row| row.id == id)?.title.to_string())
    });
    let Some(title) = title else {
        assert!(act(&mut repo.app, id));
        return;
    };
    repo.app.driver.type_text(&title);
    let selected = |a: &mut App| a.read(|r, cx| Some(r.palette()?.read(cx).palette().selected()?.id.to_string()));
    for _ in 0..5 {
        if selected(&mut repo.app).as_deref() != Some(id) {
            repo.app.driver.keys("down");
        }
    }
    repo.app.driver.keys("enter");
}

/// `project.add` of `text`.
fn add(repo: &mut Repo, text: &str) {
    ask(repo, "project.add");
    repo.app.driver.type_text(text).keys("enter");
}

fn shows(app: &mut App, from: &str, end: &str) {
    app.wait(&format!("{end} from {from}"), |a| {
        current(a).replace('\\', "/").ends_with(end)
    });
}

fn open() -> Repo {
    let config = crate::harness::fake_core::config(Vec::new());
    let mut repo = Repo::start_as(crate::conn::Home::new(), true, Some(config));
    repo.app.new_tab_and_run("echo home", "home");
    repo
}

/// What he asked for comes from wherever he asked, whatever the keyboard goes back to once the step he asked in has closed.
/// `answer` asks and waits.
fn from_everywhere(answer: impl Fn(&mut Repo, &str, usize)) {
    let mut repo = open();
    for (n, (from, goes)) in PLACES.into_iter().enumerate() {
        at_home(&mut repo);
        goes(&mut repo);
        answer(&mut repo, from, n);
    }
}

/// AC-WT-05
#[test]
fn a_worktree_comes_from_everywhere() {
    from_everywhere(|repo, from, n| {
        ask(repo, "worktree.create");
        repo.app.driver.type_text(&format!("made-{n}")).keys("enter");
        shows(&mut repo.app, from, &format!("made-{n}"));
        repo.app
            .wait("its shell", |a| active(a).is_some_and(|id| id.starts_with("t_")));
        assert!(terminal_focused(&mut repo.app.driver), "from {from}");
    });
}

/// AC-STATE-02
#[test]
fn a_project_comes_from_everywhere() {
    from_everywhere(|repo, from, n| {
        let dir = repo.home.root.join(format!("shop-{n}"));
        std::fs::create_dir_all(&dir).expect("a folder");
        add(repo, dir.to_str().expect("UTF-8"));
        shows(&mut repo.app, from, &format!("shop-{n}"));
    });
}

/// AC-STATE-02: it comes also where the core tells of another change right behind its answer.
#[test]
fn a_project_comes_with_another_change_behind_it() {
    let mut repo = open();
    let dirs = ["mine", "other"].map(|name| repo.home.root.join(name));
    for dir in &dirs {
        std::fs::create_dir_all(dir).expect("a folder");
    }
    let [mine, other] = dirs.each_ref().map(|dir| dir.to_str().expect("UTF-8"));
    // A repository, which the core adds at the first request.
    crate::files::live::git(&repo.home, &dirs[0], &["init", "-q"]);
    add(&mut repo, mine);
    // The app takes nothing in before both are there.
    let begun = std::time::Instant::now();
    while !repo.home.cli(&["project", "list"], &[]).to_string().contains("mine") {
        assert!(begun.elapsed().as_secs() < 20, "the core has it");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    repo.home.cli(&["project", "add", "--folder", other], &[]);
    repo.app
        .wait("the other", |a| worktrees(a).iter().any(|(_, path)| path == other));
    shows(&mut repo.app, "a batch", "mine");
}

/// AC-STATE-30
#[test]
fn a_clone_comes_from_everywhere() {
    let served = std::cell::OnceCell::new();
    from_everywhere(|repo, from, n| {
        let server = served.get_or_init(|| server(&repo.home));
        let to = repo.home.root.join("fakehome").join(format!("cloned-{n}"));
        std::fs::create_dir_all(&to).expect("a folder");
        add(repo, &server.url("ada/zoo.git"));
        repo.app.driver.type_text(to.to_str().expect("UTF-8"));
        repo.app.wait("where it goes", |a| {
            let title = |row: &zookeepr_app::vm::palette::PaletteItem| {
                row.title.replace('\\', "/").contains(&format!("cloned-{n}/zoo"))
            };
            a.read(|r, cx| {
                r.palette()
                    .is_some_and(|step| step.read(cx).palette().items().iter().any(title))
            })
        });
        repo.app.driver.keys("enter");
        shows(&mut repo.app, from, &format!("cloned-{n}/zoo"));
    });
}

#[test]
fn a_new_tab_comes_from_everywhere() {
    from_everywhere(|repo, from, _| {
        let before = listed(&repo.home);
        repo.app.driver.keys("ctrl-shift-t").keys("enter");
        repo.app.wait(from, |a| {
            active(a).is_some_and(|id| id.starts_with("t_") && !before.contains(&id))
        });
        assert!(terminal_focused(&mut repo.app.driver), "from {from}");
    });
}

/// A tab of the folder project `name` that was closed.
fn close_one_in(repo: &mut Repo, name: &str) {
    let dir = repo.home.root.join(name);
    std::fs::create_dir_all(&dir).expect("a folder");
    let dir = dir.to_str().expect("UTF-8");
    repo.home.cli(&["project", "add", "--folder", dir], &[]);
    let new = repo.home.cli(&["terminal", "new", "--cwd", dir], &[]);
    let id = new["id"].as_str().or_else(|| new["terminal"]["id"].as_str());
    let id = id.expect("an id").to_owned();
    repo.home.cli(&["terminal", "close", &id, "--force"], &[]);
}

#[test]
fn a_reopened_tab_comes_from_everywhere() {
    from_everywhere(|repo, from, n| {
        let name = format!("left-{n}");
        close_one_in(repo, &name);
        repo.app.wait("the project", |a| {
            worktrees(a).iter().any(|(_, path)| path.ends_with(&name))
        });
        ask(repo, "tab.reopen");
        shows(&mut repo.app, from, &name);
        repo.app
            .wait("the tab", |a| active(a).is_some_and(|id| id.starts_with("t_")));
        assert!(terminal_focused(&mut repo.app.driver), "from {from}");
    });
}

#[test]
fn the_closed_tabs_come_from_everywhere() {
    from_everywhere(|repo, from, n| {
        if n == 0 {
            close_one_in(repo, "left");
        }
        ask(repo, "tab.closed");
        repo.app.wait(from, |a| {
            a.read(|r, cx| {
                r.palette().is_some_and(|step| {
                    let mut rows = step.read(cx).palette().items().iter();
                    rows.any(|row| row.id.starts_with("closed:"))
                })
            })
        });
    });
}

/// What he opens or writes after he asked stays, and he reads that the worktree is there; that a field has the keyboard is
/// nothing.
#[cfg(unix)]
#[test]
fn what_he_does_since_he_asked_stays() {
    use crate::answers::told;
    use crate::begins::Held;

    let since: [(&str, Goes, bool); 9] = [
        (
            "a step",
            |repo| {
                assert!(act(&mut repo.app, "project.add"));
            },
            true,
        ),
        (
            "an Edit window",
            |repo| {
                assert!(act(&mut repo.app, "project.rename"));
            },
            true,
        ),
        (
            "the palette",
            |repo| {
                repo.app.driver.keys("ctrl-shift-p");
            },
            true,
        ),
        ("the settings", PLACES[6].1, true),
        ("the find line", PLACES[5].1, true),
        ("the filter, written in", PLACES[1].1, true),
        ("Find a file, written in", PLACES[3].1, true),
        (
            "the filter, only gone to",
            |repo| {
                repo.app.driver.keys("ctrl-shift-s");
            },
            false,
        ),
        (
            "the tree, walked",
            |repo| {
                repo.app.driver.keys("ctrl-shift-e").keys("down up");
            },
            false,
        ),
    ];
    let mut repo = open();
    // The branches are read once: a step that waits for them would hold its Enter.
    crate::files::live::git(&repo.home, &repo.dir, &["branch", "made-old"]);
    for (n, (what, does, stays)) in since.into_iter().enumerate() {
        at_home(&mut repo);
        let here = current(&mut repo.app);
        assert!(act(&mut repo.app, "worktree.create"));
        repo.app.driver.type_text("made");
        repo.app.wait("the branches", |a| {
            a.read(|r, cx| {
                let step = r.palette().expect("the step").read(cx).palette();
                step.items().iter().any(|item| item.id == "branch:made-old")
            })
        });
        let held = Held::new(&mut repo.app);
        repo.app.driver.type_text(&format!("-{n}")).keys("enter");
        does(&mut repo);
        drop(held);
        if !stays {
            shows(&mut repo.app, what, &format!("made-{n}"));
            assert!(terminal_focused(&mut repo.app.driver), "{what}");
            continue;
        }
        repo.app.wait(what, |a| told(a) == Some(format!("made-{n} is ready.")));
        assert_eq!(current(&mut repo.app), here, "{what}");
        assert!(!terminal_focused(&mut repo.app.driver), "{what}");
    }
}

/// A new tab whose terminal comes, and a closed one that opens again, leave him where he writes, and in the settings.
#[cfg(unix)]
#[test]
fn a_tab_that_comes_leaves_him_where_he_writes() {
    use crate::answers::told;
    use crate::begins::Held;

    let mut repo = open();
    let came = |a: &mut App| a.read(|r, cx| r.tab_ids(cx).iter().all(|id| id.starts_with("t_")));
    for (what, does) in [PLACES[1], PLACES[3], PLACES[5]] {
        at_home(&mut repo);
        let held = Held::new(&mut repo.app);
        repo.app.driver.keys("ctrl-shift-t").keys("enter");
        does(&mut repo);
        drop(held);
        repo.app.wait(what, came);
        assert!(!terminal_focused(&mut repo.app.driver), "{what}");
    }
    for (n, (what, does)) in [PLACES[1], PLACES[6], PLACES[7]].into_iter().enumerate() {
        at_home(&mut repo);
        let here = current(&mut repo.app);
        let name = format!("left-{n}");
        close_one_in(&mut repo, &name);
        repo.app.wait("the project", |a| {
            worktrees(a).iter().any(|(_, path)| path.ends_with(&name))
        });
        let held = Held::new(&mut repo.app);
        assert!(act(&mut repo.app, "tab.reopen"));
        does(&mut repo);
        drop(held);
        let word = format!("The closed tab is open again in {name}.");
        repo.app.wait(what, |a| told(a).as_ref() == Some(&word));
        assert_eq!(current(&mut repo.app), here, "{what}");
        assert!(!terminal_focused(&mut repo.app.driver), "{what}");
        assert_eq!(repo.app.read(|r, _| r.settings().is_some()), n == 1, "{what}");
        assert_eq!(repo.app.read(|r, _| r.palette().is_some()), n == 2, "{what}");
        repo.app
            .wait("a tab he had", |a| active(a).is_some_and(|id| id.starts_with("t_")));
    }
}

/// AC-TABS-48: what he typed into a closed tab of another worktree runs there, though he has gone on to something else.
#[cfg(unix)]
#[test]
fn keys_typed_into_a_reopened_tab_run() {
    let mut repo = open();
    close_one_in(&mut repo, "left");
    repo.app.wait("the project", |a| {
        worktrees(a).iter().any(|(_, path)| path.ends_with("left"))
    });
    let held = crate::begins::Held::new(&mut repo.app);
    assert!(act(&mut repo.app, "tab.reopen"));
    repo.app.driver.type_text("echo kept > kept.txt").keys("enter");
    repo.app.driver.keys("ctrl-shift-p");
    drop(held);
    let file = repo.home.root.join("left/kept.txt");
    repo.app.wait("its line", |_| {
        std::fs::read_to_string(&file).is_ok_and(|text| text == "kept\n")
    });
    assert!(repo.app.read(|r, _| r.palette().is_some()));
}

const PAGE_FIND: &str = "the find line of a file";

/// Something of his, and whether the page of a file is in front before he asks.
const HIS: [(&str, Goes, bool); 7] = [
    ("the settings", PLACES[6].1, false),
    ("the filter", PLACES[1].1, false),
    // The list of commands is about what is current, and goes with it.
    (
        "a step",
        |repo| {
            assert!(act(&mut repo.app, "project.add"));
            repo.app.driver.type_text("ab");
        },
        false,
    ),
    ("the find line", PLACES[5].1, false),
    (
        PAGE_FIND,
        |repo| {
            repo.app.driver.keys("ctrl-shift-f").type_text("li");
            assert!(repo.app.driver.layout().has_id("page.find"));
        },
        true,
    ),
    (
        "the error list",
        |repo| {
            assert!(act(&mut repo.app, "errors.open"));
        },
        false,
    ),
    (
        "the filter, by an input method",
        |repo| {
            repo.app.driver.keys("ctrl-shift-s");
            let (root, window) = (repo.app.root.clone(), repo.app.driver.window);
            let done = repo.app.driver.cx.update_window(window, |_, window, cx| {
                let input = root.read(cx).projects().read(cx).filter_input(cx);
                input.update(cx, |input, cx| {
                    gpui::EntityInputHandler::replace_and_mark_text_in_range(input, None, "に", None, window, cx);
                });
            });
            done.expect("the window");
            repo.app.driver.cx.run_until_parked();
        },
        false,
    ),
];

fn focused(app: &mut App) -> Option<gpui::FocusHandle> {
    let window = app.driver.window;
    let focused = app.driver.cx.update_window(window, |_, window, cx| window.focused(cx));
    focused.expect("the window")
}

/// Whatever comes by itself, and however: `starts` it, `comes` once it is there. What is his keeps the keyboard and stays open.
/// `but`: what goes with the thing itself.
fn takes_nothing(what: &str, but: &[&str], starts: impl Fn(&mut Repo, usize), comes: impl Fn(&mut Repo, usize)) {
    let mut repo = open();
    let all = HIS.into_iter().filter(|(his, ..)| !but.contains(his));
    for (n, (his, does, on_page)) in all.enumerate() {
        at_home(&mut repo);
        if on_page {
            repo.changes();
            repo.app.driver.click("changes.row:unstaged/a.txt");
            repo.wait("the page", |a| a.driver.layout().has_id("page"));
        }
        starts(&mut repo, n);
        does(&mut repo);
        let state = |a: &mut App| {
            let open = a.read(|r, _| (r.settings().is_some(), r.palette().is_some()));
            (open, a.driver.layout().has_id("page.find"), focused(a))
        };
        let before = state(&mut repo.app);
        comes(&mut repo, n);
        repo.app.driver.capture();
        assert!(state(&mut repo.app) == before, "{what} takes {his}");
        assert!(
            !terminal_focused(&mut repo.app.driver),
            "{what} takes the keys from {his}"
        );
    }
}

/// AC-MODAL-46 and DECISIONS "What he does meanwhile stays", for what a command brings.
#[test]
fn a_command_takes_nothing_of_his() {
    takes_nothing(
        "terminal new --focus",
        &[],
        |_, _| {},
        |repo, n| {
            let dir = repo.home.root.join(format!("agent-{n}"));
            std::fs::create_dir_all(&dir).expect("a folder");
            let dir = dir.to_str().expect("UTF-8").to_owned();
            repo.home.cli(&["project", "add", "--folder", &dir], &[]);
            // However long he thinks.
            repo.app.driver.advance(std::time::Duration::from_secs(3));
            let new = repo.app.cli(&repo.home, &["terminal", "new", "--focus", "--cwd", &dir]);
            assert_eq!(new["focused"], serde_json::json!(false), "{new}");
        },
    );
}

/// The settings and what he writes stay when the current worktree goes; behind them the next one is current.
#[test]
fn a_worktree_that_goes_takes_nothing_of_his() {
    takes_nothing(
        "a removed project",
        &["the find line", PAGE_FIND],
        |repo, n| {
            let dir = repo.home.root.join(format!("goes-{n}"));
            std::fs::create_dir_all(&dir).expect("a folder");
            let dir = dir.to_str().expect("UTF-8").to_owned();
            repo.home.cli(&["project", "add", "--folder", &dir], &[]);
            repo.app
                .wait("it", |a| worktrees(a).iter().any(|(_, path)| *path == dir));
            let all = worktrees(&mut repo.app);
            let (id, _) = all.into_iter().find(|(_, path)| *path == dir).expect("it");
            repo.app.driver.click(&format!("panel.tree.row:{id}"));
            assert_eq!(current(&mut repo.app), dir);
        },
        |repo, n| {
            let project = repo.app.read(|r, cx| {
                let tree = r.projects().read(cx).tree();
                tree.selected().expect("it").project.as_str().to_owned()
            });
            repo.home.cli(&["project", "remove", &project, "--force"], &[]);
            repo.app
                .wait("the next one", |a| !current(a).ends_with(&format!("goes-{n}")));
        },
    );
}

#[cfg(unix)]
#[test]
fn a_worktree_that_gets_ready_takes_nothing_of_his() {
    use std::cell::RefCell;

    use crate::answers::told;
    use crate::begins::Held;

    let held = RefCell::new(None);
    takes_nothing(
        "a worktree",
        &[],
        |repo, n| {
            if n == 1 {
                repo.app.new_tab_and_run("echo other", "other");
            }
            let old = format!("branch:old-{n}");
            crate::files::live::git(&repo.home, &repo.dir, &["branch", &old["branch:".len()..]]);
            assert!(act(&mut repo.app, "worktree.create"));
            // An Enter before the branches are there waits for them.
            repo.app.wait("the branches", |a| {
                a.read(|r, cx| {
                    let step = r.palette().expect("the step").read(cx).palette();
                    step.items().iter().any(|item| item.id == *old)
                })
            });
            *held.borrow_mut() = Some(Held::new(&mut repo.app));
            repo.app.driver.type_text(&format!("made-{n}")).keys("enter");
        },
        |repo, n| {
            // In the filter: what he has done where it is meanwhile gives nothing up.
            if n == 1 {
                assert!(act(&mut repo.app, "tab.close_others"));
            }
            held.borrow_mut().take();
            repo.app
                .wait("the word", |a| told(a) == Some(format!("made-{n} is ready.")));
        },
    );
}

#[cfg(unix)]
#[test]
fn an_answer_about_tabs_takes_nothing_of_his() {
    use std::cell::RefCell;

    use crate::answers::told;
    use crate::begins::Held;

    let held = RefCell::new(None);
    takes_nothing(
        "Close other tabs",
        &[PAGE_FIND],
        |repo, _| {
            repo.app.new_tab_and_run("echo other", "other");
            *held.borrow_mut() = Some(Held::new(&mut repo.app));
            assert!(act(&mut repo.app, "tab.close_others"));
        },
        |repo, _| {
            held.borrow_mut().take();
            repo.app.wait("one tab", |a| a.read(|r, cx| r.tab_ids(cx)).len() == 1);
        },
    );
    takes_nothing(
        "a refused tab",
        &["the find line", PAGE_FIND],
        |repo, n| {
            let dir = repo.home.root.join(format!("gone-{n}"));
            std::fs::create_dir_all(&dir).expect("a folder");
            let path = dir.to_str().expect("UTF-8");
            repo.home.cli(&["project", "add", "--folder", path], &[]);
            repo.app.wait("it", |a| worktrees(a).iter().any(|(_, of)| of == path));
            let all = worktrees(&mut repo.app);
            let (id, _) = all.into_iter().find(|(_, of)| of == path).expect("it");
            repo.app.driver.click(&format!("panel.tree.row:{id}"));
            repo.app.new_tab_and_run("echo here; cd /", "here");
            std::fs::remove_dir_all(&dir).expect("it goes");
            *held.borrow_mut() = Some(Held::new(&mut repo.app));
            repo.app.driver.keys("ctrl-shift-t");
        },
        |repo, _| {
            held.borrow_mut().take();
            repo.app.wait("the refusal", |a| {
                told(a).is_some_and(|text| text.starts_with("Could not"))
            });
        },
    );
}

/// What he does on the settings page he asked from makes it his: the worktree waits in the tree, the page stays.
#[cfg(unix)]
#[test]
fn the_settings_he_goes_on_with_stay() {
    use crate::answers::told;
    use crate::begins::Held;

    let uses: [(&str, Goes, bool); 3] = [
        ("nothing", |_| {}, false),
        (
            "a press",
            |repo| {
                repo.app.driver.click("settings.category:Terminal");
            },
            true,
        ),
        (
            "a key that writes nothing",
            |repo| {
                repo.app.driver.keys("tab");
            },
            true,
        ),
    ];
    let mut repo = open();
    crate::files::live::git(&repo.home, &repo.dir, &["branch", "made-old"]);
    for (n, (what, uses, stays)) in uses.into_iter().enumerate() {
        at_home(&mut repo);
        assert!(act(&mut repo.app, "settings.open"));
        ask(&mut repo, "worktree.create");
        repo.app.wait("the branches", |a| {
            a.read(|r, cx| {
                let step = r.palette().expect("the step").read(cx).palette();
                step.items().iter().any(|item| item.id == "branch:made-old")
            })
        });
        let held = Held::new(&mut repo.app);
        repo.app.driver.type_text(&format!("used-{n}")).keys("enter");
        uses(&mut repo);
        drop(held);
        if stays {
            repo.app.wait(what, |a| told(a) == Some(format!("used-{n} is ready.")));
        } else {
            shows(&mut repo.app, what, &format!("used-{n}"));
        }
        assert_eq!(repo.app.read(|r, _| r.settings().is_some()), stays, "{what}");
    }
}
