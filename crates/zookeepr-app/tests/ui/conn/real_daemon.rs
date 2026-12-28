//! Real-daemon cases of the connection: relaunch, kill, restart and the first attach's grid.

use super::*;
#[cfg(target_os = "linux")]
use zookeepr_proto::model::Shown;

/// A terminal whose program starts again under the same id in the same daemon run (an early-exit retry of an agent,
/// `agent resume` of an exited one) takes its visible tab back: the daemon dropped the old program's stream, so the
/// root attaches the running terminal again, the tab shows its fresh PTY output and keystrokes reach it.
#[test]
fn real_daemon_relaunched_visible_tab_shows_the_fresh_program() {
    let mut home = Home::new();
    home.fake_claude();
    let mut app = App::open(&home);
    app.connected(&mut home);
    let project = home.add_project();
    let spawned = app.cli(
        &home,
        &[
            "agent",
            "spawn",
            "claude",
            "--focus",
            "--cwd",
            project.to_str().expect("UTF-8"),
        ],
    );
    let id = spawned["terminal"]["id"].as_str().expect("terminal id").to_owned();
    app.wait("the agent's tab showing it", |a| {
        a.read(|r, _| r.active_tab().map(str::to_owned)).as_deref() == Some(id.as_str())
            && a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == "up"))
    });
    let running = |a: &mut App, id: &str| {
        a.read(|r, _| {
            r.terminals()
                .iter()
                .find(|t| t.id.as_str() == id)
                .map(|t| (t.running, t.exit_code))
        })
    };
    app.driver.type_text("exit 1").keys("enter");
    app.wait("the exit", |a| running(a, &id) == Some((false, Some(1))));
    home.cli(&["agent", "resume", &id], &[]);
    // Type only once the relaunched program shows it is up (as `up` above for the first launch).
    app.wait("the program running again", |a| {
        running(a, &id).is_some_and(|(running, _)| running)
            && a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == "resumed"))
    });
    assert_eq!(
        app.read(|r, _| r.active_tab().map(str::to_owned)).as_deref(),
        Some(id.as_str()),
        "the same tab stays visible"
    );
    app.driver.type_text("echo fresh").keys("enter");
    app.wait("output of the new program", |a| {
        a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == "fresh"))
    });
}

/// AC-TABS-33: a closed tab is opened again by `Ctrl+Shift+R` and from the list of `Reopen closed tab…`, and shown.
#[test]
fn real_daemon_a_closed_tab_is_opened_again_and_shown() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    let project = home.add_project();
    let cwd = project.to_str().expect("UTF-8");
    let spawned = app.cli(&home, &["terminal", "new", "--focus", "--cwd", cwd]);
    let id = spawned["id"].as_str().expect("terminal id").to_owned();
    let active = |a: &mut App| a.read(|r, _| r.active_tab().map(str::to_owned));
    app.wait("the new tab", |a| active(a).as_deref() == Some(id.as_str()));
    home.cli(&["terminal", "close", &id, "--force"], &[]);
    app.wait("the tab closed", |a| active(a).is_none());
    app.driver.keys("ctrl-shift-r");
    // Not the pending tab that stands in for it: the terminal itself.
    let opened = |t: &str, old: &str| t != old && t.starts_with("t_");
    app.wait("the tab open again", |a| active(a).is_some_and(|t| opened(&t, &id)));
    let again = active(&mut app).expect("a tab");
    home.cli(&["terminal", "close", &again, "--force"], &[]);
    app.wait("the tab closed again", |a| active(a).is_none());
    app.driver.keys("ctrl-shift-p").type_text("reopen closed").keys("enter");
    app.wait("the list", |a| {
        a.read(|r, cx| {
            let row = r
                .palette()
                .and_then(|p| p.read(cx).palette().selected().map(|row| row.id.to_string()));
            row.is_some_and(|row| row.starts_with("closed:"))
        })
    });
    app.driver.keys("enter");
    app.wait("the listed tab open again", |a| {
        active(a).is_some_and(|t| opened(&t, &again))
    });
}

/// AC-TABS-33: what is typed right after `Ctrl+Shift+R` waits for the reopened tab, here one of another folder, and
/// never reaches the program of the tab that was visible.
#[test]
fn real_daemon_keys_typed_while_a_tab_reopens_reach_only_it() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    let project = home.add_project();
    let other = project.with_file_name("other");
    std::fs::create_dir_all(&other).expect("a second folder");
    let (cwd, other) = (project.to_str().expect("UTF-8"), other.to_str().expect("UTF-8"));
    home.cli(&["project", "add", "--folder", other], &[]);
    let new_tab = |app: &mut App, home: &Home, cwd: &str| {
        let spawned = app.cli(home, &["terminal", "new", "--focus", "--cwd", cwd]);
        spawned["id"].as_str().expect("terminal id").to_owned()
    };
    let active = |a: &mut App| a.read(|r, _| r.active_tab().map(str::to_owned));
    let closed = new_tab(&mut app, &home, other);
    app.wait("the tab to close", |a| active(a).as_deref() == Some(closed.as_str()));
    let kept = new_tab(&mut app, &home, cwd);
    app.wait("the tab that stays", |a| active(a).as_deref() == Some(kept.as_str()));
    home.cli(&["terminal", "close", &closed, "--force"], &[]);
    app.driver.keys("ctrl-shift-r");
    // Pending, or the reopened one already: the core may answer before the key's frame is done.
    let now = active(&mut app);
    assert!(
        now.as_deref().is_some_and(|t| t != kept),
        "another tab at once: {now:?}"
    );
    app.driver.type_text("echo held-$((40+2))").keys("enter");
    app.wait("the typed keys in the reopened tab", |a| {
        active(a).is_some_and(|t| t != kept && !t.starts_with("pending:"))
            && a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == "held-42"))
    });
    let previous = home.cli(&["terminal", "read", &kept], &[]);
    assert!(!previous.to_string().contains("held-"), "{previous}");
}

/// AC-STATE-08, AC-STATE-10 against a real core: `kill -9` of the core freezes the window behind the reconnect
/// banner; the app respawns `core connect` (which autostarts a new core), the banner goes away, and a new tab
/// works.
#[test]
fn real_daemon_reconnect_after_kill() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    let first = app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    kill_pid(first);
    app.wait("the disconnect", |a| {
        matches!(a.phase(), Some(Phase::Disconnected { .. })) || a.read(|r, _| r.core_pid()) != Some(first)
    });
    if matches!(app.phase(), Some(Phase::Disconnected { .. })) {
        assert_eq!(app.banner().map(|b| b.key()), Some("disconnected"));
    }
    app.wait("the reconnect", |a| {
        a.phase() == Some(Phase::Connected) && a.read(|r, _| r.core_pid()).is_some_and(|p| p != first)
    });
    let second = app.read(|r, _| r.core_pid()).expect("new core");
    home.pids.push(second);
    assert_eq!(app.banner(), None, "the banner clears on reconnect");
    app.new_tab_and_run("echo two", "two");
}

/// A tab the app takes for an idle shell is closed without `force`; the core keeps it while its program reports
/// that it is working, the app asks, and only that confirmation closes it.
#[cfg(target_os = "linux")]
#[test]
fn real_daemon_a_close_the_core_refuses_asks_first() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    let tab = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("tab");
    // `read` is the shell's own, so no foreground child makes the app ask on its own.
    app.driver
        .type_text("printf '\\033]7501;state=working\\033\\\\'; read x")
        .keys("enter");
    let listed = |a: &mut App| a.read(|r, _| r.terminals().iter().find(|t| t.id.as_str() == tab).cloned());
    app.wait("the working state", |a| {
        listed(a).is_some_and(|t| t.status.is_some_and(|s| s.state == Some(Shown::Working)))
    });
    app.driver.keys("ctrl-shift-w");
    app.wait("the question", |a| a.read(|r, cx| r.dialog(cx).is_some()));
    assert!(listed(&mut app).is_some(), "asked, not closed");
    app.driver.keys("tab enter");
    app.wait("the tab's removal", |a| listed(a).is_none());
}

/// I8 (E2E-31): a close dialog open when the core dies goes with it, as Cancel. What it confirms could not reach
/// that core, and the core the app reconnects to resumes the tab without the program it asked about.
#[cfg(target_os = "linux")]
#[test]
fn real_daemon_kill_closes_the_open_close_dialog() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    let first = app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    let tab = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("tab");
    app.driver.type_text("sleep 30").keys("enter");
    let start = Instant::now();
    while !home
        .cli(&["terminal", "list"], &[])
        .as_array()
        .is_some_and(|ts| ts.iter().any(|t| t["id"] == tab.as_str() && t["foreground"] == "sleep"))
    {
        assert!(start.elapsed() < PATIENCE, "sleep never came to the front");
        std::thread::sleep(POLL);
    }
    app.driver.keys("ctrl-shift-w");
    app.wait("the close dialog", |a| a.read(|r, cx| r.dialog(cx).is_some()));
    kill_pid(first);
    app.wait("the reconnect", |a| {
        a.phase() == Some(Phase::Connected) && a.read(|r, _| r.core_pid()).is_some_and(|p| p != first)
    });
    home.pids.extend(app.read(|r, _| r.core_pid()));
    assert_eq!(
        app.read(|r, _| r.active_tab().map(str::to_owned)),
        Some(tab),
        "the tab is resumed"
    );
    assert!(app.read(|r, cx| r.dialog(cx).is_none()), "the dialog outlived its core");
}

/// `core restart` with a shell tab shown: the old core closes the tab's stream before its link ends, and the new one
/// resumes the shell under the same id. Once the app is subscribed again the visible tab is attached again: its
/// paint arrives and what is typed reaches the resumed shell (no dead view waiting for a `Relaunched`).
#[test]
fn real_daemon_core_restart_reattaches_the_visible_tab() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    let first = app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    let tab = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("tab");
    home.restart_core();
    app.wait("the new core", |a| {
        a.phase() == Some(Phase::Connected) && a.read(|r, _| r.core_pid()).is_some_and(|p| p != first)
    });
    home.pids.extend(app.read(|r, _| r.core_pid()));
    assert_eq!(app.read(|r, _| r.active_tab().map(str::to_owned)), Some(tab));
    app.wait("the reattached tab's paint", |a| {
        a.read(|r, cx| {
            r.active_tab()
                .and_then(|id| r.terminal_view(id))
                .is_some_and(|v| !v.read(cx).input_held())
        })
    });
    app.driver.type_text("echo two").keys("enter");
    app.wait("`two` from the resumed shell", |a| {
        a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == "two"))
    });
}

/// A tab shown before any terminal view fitted the window (the first one after a launch or a relaunch) attaches at
/// the grid its view fits, not at a default 80×24: its program is not resized there and back (a shell redrawing its
/// wrapped prompt for that round trip erased the line above it), and the core's spawn grid (`display.set`,
/// AC-AGENT-34) is the window's at once.
#[test]
fn real_daemon_first_attach_asks_for_the_window_grid() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    let work = add_work_project(&home.env());
    app.wait("the project's worktree", |a| a.read(has_worktree));
    let id = |made: serde_json::Value| made["id"].as_str().expect("terminal id").to_owned();
    let shown = id(app.cli(&home, &["terminal", "new", "--focus", "--cwd", &work]));
    app.wait("the shown tab's paint", |a| {
        a.read(|r, cx| {
            r.active_tab() == Some(shown.as_str())
                && r.terminal_view(&shown)
                    .is_some_and(|v| v.read(cx).paints() > 0 && !v.read(cx).input_held())
        })
    });
    let fitted = app
        .read(|r, cx| r.terminal_view(&shown).map(|v| v.read(cx).grid()))
        .expect("the shown tab's view");
    assert_ne!(fitted, (80, 24), "the window's grid is not the default");
    let later = id(home.cli(&["terminal", "new", "--cwd", &work], &[]));
    let read = home.cli(&["terminal", "read", &later], &[]);
    assert_eq!(
        (read["cols"].as_u64(), read["rows"].as_u64()),
        (Some(u64::from(fitted.0)), Some(u64::from(fitted.1))),
        "the attach reported the window's grid"
    );
}

/// An agent's status glyph follows its reports through a real core: blocked, working, done, and `done` turns
/// idle (seen) once its tab is visible in the focused window.
#[test]
fn real_daemon_agent_glyph_follows_blocked_working_done_seen() {
    use zookeepr_app::vm::{status::shown, tabs::TabStatus};
    let mut home = Home::new();
    home.fake_claude_launch(
        "print up\nemit 7501 state=blocked app=claude msg=Allow\nwait input go1\nemit 7501 state=working app=claude\n\
         wait input go2\nemit 7501 state=done app=claude msg=Finished\nwait ctl\n",
    );
    let mut app = App::open(&home);
    app.connected(&mut home);
    let project = home.add_project();
    let spawned = app.cli(
        &home,
        &[
            "agent",
            "spawn",
            "claude",
            "--focus",
            "--cwd",
            project.to_str().expect("UTF-8"),
        ],
    );
    let id = spawned["terminal"]["id"].as_str().expect("terminal id").to_owned();
    // The status pacing (a glyph shows for a minimum dwell) runs on the test clock: each poll lets it pass.
    let glyph = |a: &mut App| {
        a.driver.advance(std::time::Duration::from_millis(300));
        a.read(|r, _| {
            r.terminals()
                .iter()
                .find(|t| t.id.as_str() == id)
                .and_then(|t| shown(t.status.as_ref(), false))
        })
    };
    app.wait("blocked", |a| glyph(a) == Some(TabStatus::Blocked));
    app.wait("the tab showing the program", |a| {
        a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == "up"))
    });
    app.driver.type_text("go1").keys("enter");
    app.wait("working", |a| glyph(a) == Some(TabStatus::Working));
    app.driver.type_text("go2").keys("enter");
    app.wait("done, then seen", |a| glyph(a) == Some(TabStatus::Idle));
}

/// Claude Code typed into a shell tab answers an AskUserQuestion (its OSC 7501 reports: working, blocked with
/// `kind=question`, working again once answered, done) while the user looks at another tab: the glyph leaves blocked
/// once the agent works again, shows done once it finishes, and turns idle (seen) when its tab is shown.
#[test]
fn real_daemon_hand_typed_claude_question_ends_done_then_seen() {
    use zookeepr_app::vm::{status::shown, tabs::TabStatus};
    let mut home = Home::new();
    home.fake_claude_launch("print up\nwait ctl\n");
    let mut app = App::open(&home);
    app.connected(&mut home);
    crate::stat::focus(&mut app.driver);
    let fake = zookeepr_testkit::FakeHarness::install_at(
        &home.root,
        &crate::harness::test_bin("zk-fake-harness"),
        &["claude"],
    );
    // By its path: a shell's PATH (a PowerShell profile on Windows) may find an installed `claude` first.
    let claude = fake.exe("claude");
    app.new_tab_by_and_run("ctrl-shift-1", claude.to_str().expect("UTF-8"), "up");
    let id = app
        .read(|r, _| r.active_tab().map(str::to_owned))
        .expect("claude's tab");
    let launch = fake.wait_launches(1).remove(0);
    let ctl = fake.ctl(launch["pid"].as_u64().expect("pid"));
    let glyph = |a: &mut App| {
        a.driver.advance(std::time::Duration::from_millis(300));
        a.read(|r, _| {
            r.terminals()
                .iter()
                .find(|t| t.id.as_str() == id)
                .and_then(|t| shown(t.status.as_ref(), false))
        })
    };
    ctl.send("emit 7501 state=working app=claude-code");
    app.wait("working", |a| glyph(a) == Some(TabStatus::Working));
    ctl.send("emit 7501 state=blocked app=claude-code kind=question msg=answer:_Pick_a_color");
    app.wait("blocked", |a| glyph(a) == Some(TabStatus::Blocked));
    // The user looks at another tab while the agent goes on. Its output shows once the core has read every frame
    // the app sent before its keys, the `app.view` naming the new tab included; until then the core may still
    // count the agent's tab as watched and see `done` at once.
    app.new_tab_by_and_run("ctrl-shift-1", "echo away", "away");
    assert_ne!(
        app.read(|r, _| r.active_tab().map(str::to_owned)).as_deref(),
        Some(id.as_str())
    );
    ctl.send("emit 7501 state=working app=claude-code");
    app.wait("working after the answer", |a| glyph(a) == Some(TabStatus::Working));
    ctl.send("emit 7501 state=done app=claude-code");
    app.wait("done, unseen", |a| glyph(a) == Some(TabStatus::Done));
    app.driver.keys("ctrl-shift-tab");
    app.wait("seen once its tab shows", |a| glyph(a) == Some(TabStatus::Idle));
}

/// Closing the visible tab shows the tab that took its place (its right neighbour), else the left one, not the
/// first tab.
#[test]
fn closing_a_tab_selects_its_neighbour_through_the_root() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    for (command, marker) in [("echo one", "one"), ("echo two", "two"), ("echo three", "three")] {
        app.new_tab_and_run(command, marker);
    }
    let ids = app.read(|r, cx| r.tab_ids(cx));
    assert_eq!(ids.len(), 3);
    app.driver.click(&format!("tabs.tab:{}", ids[1]));
    app.wait("the middle tab visible", |a| {
        a.read(|r, _| r.active_tab() == Some(ids[1].as_str()))
    });
    app.driver.keys("ctrl-shift-w");
    app.wait("the middle tab closed", |a| a.read(|r, cx| r.tab_ids(cx)).len() == 2);
    assert_eq!(
        app.read(|r, _| r.active_tab().map(str::to_owned))
            .expect("a visible tab"),
        ids[2],
        "the right neighbour takes its place"
    );
    app.driver.keys("ctrl-shift-w");
    app.wait("the last tab closed", |a| a.read(|r, cx| r.tab_ids(cx)).len() == 1);
    assert_eq!(
        app.read(|r, _| r.active_tab().map(str::to_owned))
            .expect("a visible tab"),
        ids[0],
        "no right neighbour: the left one"
    );
}
