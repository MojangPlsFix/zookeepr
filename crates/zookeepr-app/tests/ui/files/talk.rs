//! The comments on the changes against a real core: written with the pointer and the keys, sent to a fake agent, and those
//! an agent leaves. AC-FILES-20 to 24.

use serde_json::Value;

use super::live::Repo;
use crate::conn::{App, Home};

/// The comments the core has: author, state and text.
fn kept(repo: &Repo) -> Vec<(String, String, String)> {
    let dir = repo.dir.to_str().expect("UTF-8");
    let listed = repo.home.cli(&["changes", "notes", "--worktree", dir], &[]);
    let text = |note: &Value, key: &str| note[key].as_str().unwrap_or_default().to_owned();
    let notes = listed["notes"].as_array().expect("notes").iter();
    notes
        .map(|note| (text(&note["author"], "by"), text(note, "state"), text(note, "text")))
        .collect()
}

fn users(state: &str, words: &str) -> (String, String, String) {
    ("user".to_owned(), state.to_owned(), words.to_owned())
}

/// The lines and the text of the open box.
fn open_box(a: &mut App) -> Option<((u32, u32), String)> {
    a.read(|r, cx| {
        let files = r.files_hub().read(cx).files();
        let open = files.comments.open()?;
        Some(((open.anchor.first, open.anchor.last), open.text.clone()))
    })
}

fn comments(a: &mut App) -> usize {
    a.read(|r, cx| r.files_hub().read(cx).files().comments.notes().len())
}

/// The changes of `a.txt`, whose line 5 is another, in front.
fn repo(home: Home) -> Repo {
    let mut repo = Repo::start_in(home, true);
    repo.changes();
    repo.app.driver.click("changes.row:unstaged/a.txt");
    repo.wait("the diff", |a| a.driver.layout().has_id("page.gap:unstaged/a.txt:0"));
    repo
}

/// The middle of the numbers beside the new line `line` of `a.txt`.
fn number(repo: &mut Repo, line: u32) -> (f32, f32) {
    use zookeepr_app::vm::files::doc::Side;
    let area = repo.app.driver.layout().bounds_of("page.code");
    let y = repo.app.read(|r, cx| {
        let view = r.files_hub().read(cx).files().view().expect("the changes");
        let at = view
            .blocks
            .iter()
            .position(|block| block.path() == "a.txt")
            .expect("the file");
        let block = &view.blocks[at];
        let is = |row: &usize| {
            view.anchor(at, *row..row + 1, Side::New)
                .is_some_and(|of| of.first == line)
        };
        let row = (0..block.rows.len()).find(is).expect("the line");
        let seen = view.seen().into_iter().find(|seen| seen.block == at).expect("in sight");
        seen.y + block.top(row, view.metrics()) + view.metrics().line / 2.0
    });
    (area.x + 20.0, area.y + y)
}

/// AC-FILES-20: lines are chosen in the numbers by dragging and with Shift, the text is written over several lines, saved
/// with Enter, changed and removed; nothing of it is lost with Escape.
#[test]
fn a_comment_is_written_with_the_pointer_and_the_keys() {
    let mut repo = repo(Home::new());
    let (from, to) = (number(&mut repo, 6), number(&mut repo, 7));
    let d = &mut repo.app.driver;
    crate::splitter::press(d, from);
    crate::splitter::move_to(d, to, true);
    crate::splitter::release(d, to);
    assert_eq!(open_box(&mut repo.app), Some(((6, 7), String::new())));
    repo.app
        .driver
        .type_text("why")
        .keys("shift-enter")
        .type_text("two lines?");
    assert_eq!(open_box(&mut repo.app), Some(((6, 7), "why\ntwo lines?".to_owned())));

    // Escape keeps what he wrote; the line that says so brings it back.
    repo.app.driver.keys("escape");
    assert_eq!((open_box(&mut repo.app), kept(&repo).len()), (None, 0));
    let shot = repo.app.driver.layout();
    let standing = shot.ids_matching("page.comment:box");
    let id = standing.first().expect("what was not saved").id.clone();
    repo.app.driver.click(&id);
    assert_eq!(
        open_box(&mut repo.app).map(|open| open.1).as_deref(),
        Some("why\ntwo lines?")
    );
    repo.app.driver.keys("alt-up enter");
    repo.wait("the comment", |a| comments(a) == 1 && open_box(a).is_none());
    assert_eq!(kept(&repo), [users("draft", "why\ntwo lines?")]);

    // The keyboard is back on the page, and on the comment: Enter changes it, Delete takes it away.
    repo.app.driver.keys("enter").type_text(" Yes.").keys("ctrl-enter");
    let text = |a: &mut App| {
        a.read(|r, cx| {
            let files = r.files_hub().read(cx).files();
            files.comments.notes().first().map(|placed| placed.note.text.clone())
        })
    };
    repo.wait("the other text", |a| {
        open_box(a).is_none() && text(a).as_deref() == Some("why\ntwo lines? Yes.")
    });
    repo.app.driver.keys("delete");
    repo.wait("no comment", |a| comments(a) == 0);
}

/// AC-FILES-20: what is not saved is there however many worktrees he looked at meanwhile, and one that is not listed for a
/// while: the open box, and the text he left.
#[test]
fn unsaved_words_outlast_every_other_worktree() {
    use zookeepr_app::ui::files::hub::Place;
    use zookeepr_app::vm::files::state::{Status, kept::Kept};
    let mut repo = repo(Home::new());
    repo.app.driver.keys("n c").type_text("my words");
    let hub = repo.app.read(|r, _| r.files_hub().clone());
    let words = |repo: &mut Repo| {
        repo.app.driver.cx.update(|cx| {
            let comments = &hub.read(cx).files().comments;
            (comments.has_unsaved(), comments.open().map(|open| open.text.clone()))
        })
    };
    let away_and_back = |repo: &mut Repo| {
        repo.app.driver.cx.update(|cx| {
            hub.update(cx, |hub, cx| {
                let home = hub.place().cloned().expect("a worktree");
                let mut go = |place| hub.go(Some(place), |_| Kept::default(), Status::default(), false, cx);
                for n in 0..20 {
                    let worktree = format!("w_other{n}");
                    go(Place {
                        worktree,
                        ..home.clone()
                    });
                }
                hub.forget(&home.env, |_| false);
                hub.go(Some(home), |_| Kept::default(), Status::default(), false, cx);
            });
        });
    };
    away_and_back(&mut repo);
    assert_eq!(words(&mut repo), (true, Some("my words".to_owned())));
    repo.app
        .driver
        .cx
        .update(|cx| hub.update(cx, |hub, cx| hub.act(cx, |files, _| files.close_writing())));
    away_and_back(&mut repo);
    assert_eq!(words(&mut repo), (true, None));
}

/// AC-FILES-20: Shift goes on from the lines of the box, `Alt` and the arrows change them, and `c` takes what is selected or
/// the change gone to, in a file read alone too.
#[test]
fn the_lines_of_a_comment_are_chosen_without_a_drag() {
    let mut repo = repo(Home::new());
    let first = number(&mut repo, 2);
    repo.app.driver.click_at(first);
    assert_eq!(open_box(&mut repo.app).map(|open| open.0), Some((2, 2)));
    // The box stands above it now.
    let (x, y) = number(&mut repo, 4);
    let position = gpui::point(gpui::px(x), gpui::px(y));
    let down = gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position,
        modifiers: gpui::Modifiers::shift(),
        click_count: 1,
        ..Default::default()
    };
    let d = &mut repo.app.driver;
    d.cx.update_window(d.window, |_, window, cx| {
        window.dispatch_event(gpui::PlatformInput::MouseDown(down), cx)
    })
    .expect("window open");
    d.cx.run_until_parked();
    d.release((x, y));
    assert_eq!(open_box(&mut repo.app).map(|open| open.0), Some((2, 4)));
    repo.app.driver.keys("alt-shift-down");
    assert_eq!(open_box(&mut repo.app).map(|open| open.0), Some((3, 4)));
    repo.app.driver.keys("escape ctrl-shift-. c");
    assert_eq!(open_box(&mut repo.app).map(|open| open.0), Some((5, 5)), "the change");
    repo.app.driver.keys("escape");

    repo.app.driver.click("files.side.files");
    repo.wait("the tree", |a| a.driver.layout().has_id("files.tree.row:a.txt"));
    repo.app.driver.click("files.tree.row:a.txt");
    repo.wait("the file", |a| {
        a.driver.layout().has_id("page.code") && !a.driver.layout().has_id("page.split")
    });
    repo.app.driver.keys("c").type_text("read alone").keys("enter");
    repo.wait("the comment", |a| comments(a) == 1);
    assert_eq!(kept(&repo), [users("draft", "read alone")]);
    assert!(repo.app.driver.layout().has_id("page.send"));
}

/// AC-FILES-21, AC-FILES-23, AC-FILES-24: an agent's comment stands beside the code by itself, and is folded away once it is done; his
/// own go to the agent as one message, not while it asks something, and are out of the way then. It is asked to explain.
#[test]
fn comments_go_to_an_agent_and_come_from_it() {
    let home = Home::new();
    home.fake_claude_launch(
        "print up\nemit raw \\x1b[?2004h\nemit 7501 state=blocked app=claude msg=Allow\nwait input go\nemit 7501 state=working app=claude\nemit 7501 state=done app=claude\n\
         wait input half\\r\nemit 7501 state=working app=claude\nemit 7501 state=done app=claude\nprint sent\n\
         wait input my words\nprint taken\nwait input zookeepr changes comment\nprint asked\nwait ctl\n",
    );
    let mut repo = Repo::start_in(home, true);
    let dir = repo.dir.to_str().expect("UTF-8").to_owned();
    let made = repo
        .app
        .cli(&repo.home, &["agent", "spawn", "claude", "--focus", "--cwd", &dir]);
    let agent = made["terminal"]["id"].as_str().expect("an id").to_owned();
    repo.app.wait("the agent", |a| {
        a.read(|r, _| r.terminals().iter().any(|t| t.status.is_some())) && a.screen().is_some_and(|s| s.contains("up"))
    });
    let said = repo.run(&agent, &["changes", "note", "a.txt:5", "The number was wrong."]);
    assert_eq!(said["ok"], true, "{said}");
    repo.changes();
    repo.app.driver.click("changes.row:unstaged/a.txt");
    repo.wait("the diff", |a| a.driver.layout().has_id("page.gap:unstaged/a.txt:0"));
    // His words are written in the app alone.
    let sixth = number(&mut repo, 6);
    repo.app.driver.click_at(sixth);
    repo.app.driver.type_text("my words").keys("enter");
    repo.wait("both", |a| comments(a) == 2);
    let folded = |a: &mut App, words: &str| {
        a.read(|r, cx| {
            let files = r.files_hub().read(cx).files();
            let notes = files.comments.notes().iter();
            let mut of = notes.filter(|placed| placed.note.text == words);
            of.next().map(|placed| files.comments.folded(&placed.note))
        })
    };
    assert_eq!(folded(&mut repo.app, "The number was wrong."), Some(false));

    // It asks something: the one row says so, and nothing is sent.
    repo.app.driver.click("page.send");
    repo.app.driver.keys("enter");
    assert!(repo.app.read(|r, _| r.notice().is_some()));
    assert_eq!(kept(&repo).iter().filter(|note| note.1 == "draft").count(), 1);
    repo.home.cli(&["terminal", "send", &agent, "go", "--force"], &[]);
    // A state shows for a moment at least, on the case's own clock.
    repo.app.wait("the end of its turn", |a| {
        a.driver.advance(std::time::Duration::from_millis(300));
        a.read(|r, _| {
            let state = |t: &zookeepr_proto::msg::TerminalInfo| t.status.as_ref().map(|status| status.state);
            r.terminals()
                .iter()
                .any(|t| state(t).is_some_and(|state| state != Some(zookeepr_proto::model::Shown::Blocked)))
        })
    });
    // Nor into a line he is writing there himself.
    repo.app.driver.keys("escape").type_text("half").click("tabs.page");
    repo.app.driver.click("page.send").keys("enter");
    let told = |a: &mut App| a.read(|r, _| r.notice().map(|notice| notice.text.clone()));
    let typing = "You have started typing in this agent. Send or clear that first.";
    repo.wait("the refusal", |a| told(a).as_deref() == Some(typing));
    repo.app.driver.keys("escape enter");
    repo.app
        .wait("his line sent", |a| a.screen().is_some_and(|s| s.contains("sent")));
    repo.app.driver.click("tabs.page");
    repo.app.driver.click("page.send");
    repo.app.driver.keys("enter");
    repo.wait("the message", |a| folded(a, "my words") == Some(true));
    assert!(kept(&repo).contains(&users("sent", "my words")));
    assert!(
        repo.app.read(|r, _| r.notice().is_none()),
        "what was said of the refusal is over"
    );
    assert!(!repo.app.driver.layout().has_id("page.send"), "nothing is left to send");

    // Next comment is the agent's; done, it is one line.
    repo.app.driver.keys("escape");
    repo.app.driver.click("tabs.page");
    repo.app.driver.keys("n d");
    repo.wait("done", |a| folded(a, "The number was wrong.") == Some(true));

    // It is asked to say what it changed.
    repo.app.driver.click("page.menu");
    repo.app.driver.click("menu.row:changes.explain").keys("enter");
    repo.app.wait("the question", |a| {
        a.screen().is_some_and(|screen| screen.contains("asked"))
    });
}

/// AC-FILES-22: once its lines are gone a comment says so and shows them; it stands under no other line.
#[test]
fn a_comment_whose_lines_are_gone_is_outdated() {
    let mut repo = repo(Home::new());
    let dir = repo.dir.to_str().expect("UTF-8").to_owned();
    repo.home
        .cli(&["changes", "note", "a.txt:5", "about five", "--worktree", &dir], &[]);
    let under = |a: &mut App| {
        a.read(|r, cx| {
            let view = &r.files_hub().read(cx).files().changes;
            view.remarks().next().map(|remark| remark.under)
        })
    };
    use zookeepr_app::vm::files::{comments::Apart, doc::Side};
    repo.wait("the comment", |a| under(a) == Some(Ok((Side::New, 5))));
    let text = std::fs::read_to_string(repo.dir.join("a.txt")).expect("the file");
    std::fs::write(repo.dir.join("a.txt"), text.replace("line five", "line 5, again")).expect("an edit");
    repo.refresh();
    repo.wait("outdated", |a| under(a) == Some(Err(Apart::Outdated)));
}

/// AC-FILES-20: a comment being written stays with its lines and words while the core restarts, and is saved after.
#[test]
fn a_comment_box_stays_over_a_core_restart() {
    let mut repo = repo(Home::new());
    let at = number(&mut repo, 5);
    repo.app.driver.click_at(at);
    repo.app.driver.type_text("half a");
    let first = repo.app.read(|r, _| r.core_pid()).expect("a core");
    repo.home.restart_core();
    repo.app.wait("the new core", |a| {
        a.read(|r, _| r.core_pid()).is_some_and(|pid| pid != first)
    });
    repo.home.pids.extend(repo.app.read(|r, _| r.core_pid()));
    repo.wait("the diff again", |a| a.driver.layout().has_id("page.code"));
    assert_eq!(open_box(&mut repo.app), Some(((5, 5), "half a".to_owned())));
    repo.app.driver.type_text(" thought").keys("enter");
    repo.wait("the comment", |a| comments(a) == 1 && open_box(a).is_none());
    assert_eq!(kept(&repo), [users("draft", "half a thought")]);
}

/// Line 6 of `a.txt` with the box open on it and `words` in it, and the file as it is then.
fn writing(words: &str) -> (Repo, std::path::PathBuf, String) {
    let mut repo = repo(Home::new());
    let sixth = number(&mut repo, 6);
    repo.app.driver.click_at(sixth);
    repo.app.driver.type_text(words);
    let file = repo.dir.join("a.txt");
    let text = std::fs::read_to_string(&file).expect("the file");
    (repo, file, text)
}

/// The place and the code of the only comment, once it is there.
fn saved(repo: &mut Repo) -> (Option<(u32, u32)>, Vec<String>) {
    repo.app.driver.keys("enter");
    repo.wait("the comment", |a| comments(a) == 1 && open_box(a).is_none());
    repo.app.read(|r, cx| {
        let files = r.files_hub().read(cx).files();
        let placed = &files.comments.notes()[0];
        (placed.at, placed.note.quote.code.clone())
    })
}

fn line(text: &str, number: usize) -> String {
    text.lines().nth(number - 1).expect("a line").to_owned()
}

/// AC-FILES-22: an agent changes the file while he writes. The box stays on the lines he chose, and so does the comment;
/// also when the file changes right before he saves it, before the app read it again.
#[test]
fn a_comment_stays_on_its_lines_while_the_file_changes() {
    let (mut repo, file, text) = writing("abc");
    std::fs::write(&file, format!("new 1\nnew 2\n{text}")).expect("written");
    repo.refresh();
    repo.wait("the box on the line again", |a| {
        open_box(a) == Some(((8, 8), "abc".to_owned()))
    });
    repo.app.driver.type_text("def");
    std::fs::write(&file, format!("new 0\nnew 1\nnew 2\n{text}")).expect("written");
    assert_eq!(saved(&mut repo), (Some((9, 9)), vec![line(&text, 6)]));
    repo.wait("the comment under its line", |a| {
        a.read(|r, cx| {
            let view = &r.files_hub().read(cx).files().changes;
            view.remarks().next().is_some_and(|remark| remark.under.is_ok())
        })
    });
    assert_eq!(kept(&repo), [users("draft", "abcdef")]);
}

/// AC-FILES-22: the lines are gone: the box says so and keeps his words, and the comment has the code it was about. Where
/// so much is gone that the app cannot tell, the core does.
#[test]
fn a_comment_whose_lines_go_while_he_writes_is_on_no_others() {
    use zookeepr_app::vm::files::comments::Apart;
    let without = |text: &str, gone: std::ops::RangeInclusive<usize>| -> String {
        let lines = (1..).zip(text.lines()).filter(|(number, _)| !gone.contains(number));
        lines.map(|(_, line)| format!("{line}\n")).collect()
    };
    for (gone, apart) in [(6..=6, Apart::Outdated), (1..=6, Apart::Hidden)] {
        let (mut repo, file, text) = writing("abc");
        std::fs::write(&file, without(&text, gone)).expect("written");
        repo.refresh();
        repo.wait("the box apart", |a| {
            a.read(|r, cx| {
                let view = &r.files_hub().read(cx).files().changes;
                view.remarks().next().map(|remark| remark.under) == Some(Err(apart))
            })
        });
        repo.app.driver.type_text("def");
        assert_eq!(open_box(&mut repo.app).map(|open| open.1).as_deref(), Some("abcdef"));
        assert_eq!(saved(&mut repo), (None, vec![line(&text, 6)]));
        assert_eq!(kept(&repo), [users("draft", "abcdef")]);
    }
}

/// AC-FILES-23: a message that waits for the end of an agent's turn goes with its core: he is told, and the comments are
/// there to be sent again. In the tray nobody could see it: the next window tells him.
#[test]
fn a_message_that_a_restart_of_the_core_drops_is_told() {
    for tray in [false, true] {
        a_message_is_dropped(tray);
    }
}

fn a_message_is_dropped(tray: bool) {
    let home = Home::new();
    home.fake_claude_launch("print up\nemit 7501 state=working app=claude\nwait ctl\n");
    let mut repo = Repo::start_in(home, true);
    let dir = repo.dir.to_str().expect("UTF-8").to_owned();
    repo.app
        .cli(&repo.home, &["agent", "spawn", "claude", "--focus", "--cwd", &dir]);
    repo.app.wait("the agent at work", |a| {
        a.read(|r, _| {
            let mut states = r.terminals().iter().filter_map(|t| t.status.as_ref()?.state);
            states.any(|state| state == zookeepr_proto::model::Shown::Working)
        })
    });
    repo.changes();
    repo.app.driver.click("changes.row:unstaged/a.txt");
    repo.wait("the diff", |a| a.driver.layout().has_id("page.gap:unstaged/a.txt:0"));
    let sixth = number(&mut repo, 6);
    repo.app.driver.click_at(sixth);
    repo.app.driver.type_text("my words").keys("enter");
    repo.wait("the comment", |a| comments(a) == 1);
    repo.app.driver.click("page.send").keys("enter");
    repo.wait("it waits", |a| a.driver.layout().has_id("page.sending"));

    let (root, window) = (repo.app.root.clone(), repo.app.driver.window);
    if tray {
        repo.app
            .driver
            .cx
            .update(|cx| root.update(cx, |r, cx| r.detach_window(cx)));
    }
    let pid = repo.app.read(|r, _| r.core_pid());
    repo.home.restart_core();
    repo.app.wait("the new core", |a| {
        a.read(|r, _| r.core_pid().is_some() && r.core_pid() != pid)
    });
    repo.home.pids.extend(repo.app.read(|r, _| r.core_pid()));
    if tray {
        let cx = &mut repo.app.driver.cx;
        cx.update_window(window, |_, window, cx| {
            root.update(cx, |r, cx| r.attach_window(window, cx))
        })
        .expect("the window");
    }
    let told = repo.app.read(|r, _| r.notice().map(|notice| notice.text.clone()));
    assert!(
        told.as_deref().is_some_and(|told| told.starts_with("Not sent")),
        "{told:?}"
    );
    if !tray {
        repo.wait("the button again", |a| a.driver.layout().has_id("page.send"));
    }
    assert_eq!(kept(&repo), [users("draft", "my words")]);
}

/// The tooltip of a button does not come over what the button opened while the pointer rests where it pressed; what is
/// open has its own.
#[test]
fn a_tooltip_does_not_come_over_what_its_button_opened() {
    let mut repo = repo(Home::new());
    let d = &mut repo.app.driver;
    let second = std::time::Duration::from_secs(1);
    d.hover("page.menu").click("page.menu").advance(second);
    assert!(!d.layout().has_id("tooltip"));
    d.keys("escape");
    d.hover("page.split").hover("page.menu").advance(second);
    assert!(d.layout().has_id("tooltip"), "again once it is closed");
}

/// Those of the rail neither.
#[test]
fn a_tooltip_of_the_rail_does_not_come_over_what_its_button_opened() {
    let settings = crate::root_wiring::through_root::config(&crate::harness::config::MemConfig::default(), Vec::new());
    let mut repo = Repo::start_as(Home::new(), true, Some(settings));
    let d = &mut repo.app.driver;
    let second = std::time::Duration::from_secs(1);
    d.hover("rail.config").advance(second);
    assert!(d.layout().has_id("tooltip"));
    d.hover("files.head")
        .hover("rail.config")
        .click("rail.config")
        .advance(second);
    assert!(repo.app.read(|r, _| r.settings().is_some()));
    assert!(!repo.app.driver.layout().has_id("tooltip"));
}

/// A switch that was pressed says what a press does now, also when its tooltip was already on its way.
#[test]
fn the_tooltip_of_a_switch_says_what_it_does_now() {
    let mut repo = repo(Home::new());
    let second = std::time::Duration::from_secs(1);
    let says = |d: &mut crate::harness::render::Driver| {
        let lines = d.text_dump().flow();
        let of = |words: &str| lines.iter().any(|line| line.contains(words));
        (of("Hide spacing"), of("Show spacing"))
    };
    let d = &mut repo.app.driver;
    d.hover("page.spacing").advance(second);
    let before = says(d);
    assert!(before.0 != before.1, "it names what a press does");
    d.hover("page.split")
        .hover("page.spacing")
        .click("page.spacing")
        .advance(second);
    let after = says(d);
    assert!(after != before, "{after:?}");
}
