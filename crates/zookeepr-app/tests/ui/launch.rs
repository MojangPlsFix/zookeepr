//! New-tab launch against a real core without any agent harness on its PATH (M3.U7, AC-TABS-21, AC-TABS-25): the
//! chooser lists the shell only, a quick-launch chord of a program that is not there opens it and sends
//! nothing, and the palette lists no launch action for it.

use zookeepr_app::conn::Item;
use zookeepr_app::ui::root::RootView;
use zookeepr_app::vm::palette::Mode;
use zookeepr_app::vm::server::End;

use crate::conn::{App, Home};
use crate::harness::case;
use crate::harness::render::Driver;
use crate::harness::report::untimed;

/// Both test apps read the root the same way.
trait Reads {
    fn root<R>(&mut self, f: impl FnOnce(&RootView, &gpui::App) -> R) -> R;
}

impl Reads for App {
    fn root<R>(&mut self, f: impl FnOnce(&RootView, &gpui::App) -> R) -> R {
        self.read(f)
    }
}

impl Reads for crate::state::App {
    fn root<R>(&mut self, f: impl FnOnce(&RootView, &gpui::App) -> R) -> R {
        self.read(f)
    }
}

/// The open palette's mode and row ids.
fn palette(app: &mut impl Reads) -> Option<(Mode, Vec<String>)> {
    app.root(|r, cx| {
        r.palette().map(|p| {
            let p = p.read(cx).palette();
            (p.mode().clone(), p.items().iter().map(|i| i.id.to_string()).collect())
        })
    })
}

/// The rows of the open menu.
fn menu(app: &mut impl Reads) -> Option<Vec<String>> {
    app.root(|r, cx| {
        let menu = r.menu()?.read(cx);
        Some(menu.items().iter().map(|item| item.id.to_string()).collect())
    })
}

/// The scripted core's project `/w` is the current worktree (new tabs need one).
fn in_project(app: &mut crate::state::App) {
    app.wait("the current worktree", |a| {
        a.read(|r, cx| r.projects().read(cx).tree().selected_id().is_some())
    });
}

/// AC-TABS-25: `Ctrl+Shift+2` with no `claude` on PATH opens the new-tab chooser (the shell's row only) and makes
/// no tab; the command palette lists `New shell tab` and `Next blocked agent` but no `New Claude Code tab`.
#[test]
fn ac_tabs_25_a_chord_for_a_program_off_path_opens_the_chooser() {
    case(
        "ac_tabs_25_a_chord_for_a_program_off_path_opens_the_chooser",
        Some("AC-TABS-25"),
        "c3-main",
        "interact",
        || {
            let mut home = Home::new();
            let mut app = App::open(&home);
            untimed(|| app.connected(&mut home));
            app.in_project();
            app.wait("the list", |a| a.read(|r, _| r.lists_programs()));
            let before = app.read(|r, cx| r.tab_ids(cx));
            app.driver.keys("ctrl-shift-2");
            assert_eq!(
                menu(&mut app),
                Some(vec!["harness:shell".to_owned()]),
                "the chooser lists what is on PATH"
            );
            assert_eq!(app.read(|r, cx| r.tab_ids(cx)), before, "nothing was created");
            app.driver.keys("escape");
            assert_eq!(menu(&mut app), None);

            app.driver.keys("ctrl-shift-p");
            let (mode, rows) = palette(&mut app).expect("the command palette");
            assert_eq!(mode, Mode::Commands);
            for listed in ["tab.new_shell", "agent.next_blocked"] {
                assert!(rows.iter().any(|r| r == listed), "{listed} is listed: {rows:?}");
            }
            for hidden in zookeepr_app::vm::tabs::ACTIONS {
                assert!(!rows.iter().any(|r| r == hidden), "{hidden} is hidden: {rows:?}");
            }
        },
    );
}

/// The chooser, quick launch and Go to a program against a core that has `claude`, `codex` and `omp` on its PATH
/// (a scripted core: its welcome says so; what the app sends is read from the bridge's log).
/// AC-TABS-21 (s-new-tab-chooser): `Ctrl+Shift+T` lists Shell, Claude Code, Codex, omp (no Pi row) and sends one
/// `core.status`; the shell is preselected until a kind was chosen; choosing Codex sends `agent.spawn` for it, and
/// the next open preselects Codex.
/// AC-TABS-25 (s-quick-launch): `Ctrl+Shift+2` sends one `agent.spawn` for Claude Code at once; `Ctrl+Shift+5`
/// (Pi is not there) opens the chooser and sends nothing; the palette lists the launch actions of the programs
/// that are there.
#[test]
fn ac_tabs_21_chooser_and_quick_launch_on_a_core_with_agents() {
    case(
        "ac_tabs_21_chooser_and_quick_launch_on_a_core_with_agents",
        Some("AC-TABS-21"),
        "s-new-tab-chooser",
        "interact",
        || {
            use crate::resume::{open, sent, shell};
            use crate::state_banner::welcome_with;
            use zookeepr_proto::handshake::Persistence;
            let welcome = welcome_with(Persistence::Durable, false, &["claude", "codex", "omp"]);
            let bytes = crate::resume::script_in_project(&welcome, vec![shell(1)]);
            let (log, mut app) = open("s-new-tab-chooser", "launch", &bytes, "t_00000001");
            in_project(&mut app);
            let spawned =
                |log: &std::path::Path, harness: &str| sent(log).matches(&format!(r#""harness":"{harness}""#)).count();

            app.driver.keys("ctrl-shift-t");
            let rows = menu(&mut app).expect("the menu");
            assert_eq!(
                rows,
                ["harness:shell", "harness:claude", "harness:codex", "harness:omp"]
            );
            let selected = |app: &mut crate::state::App| {
                app.read(|r, cx| {
                    let menu = r.menu()?.read(cx);
                    Some(menu.items()[menu.marked()].id.to_string())
                })
            };
            assert_eq!(selected(&mut app).as_deref(), Some("harness:shell"));
            if cfg!(unix) {
                app.wait("core.status", |_| sent(&log).matches("core.status").count() == 1);
            }
            app.driver.keys("down down enter");
            if cfg!(unix) {
                app.wait("agent.spawn codex", |_| spawned(&log, "codex") == 1);
            }
            assert_eq!(
                app.read(|r, _| r.ui_state().new_tab_kind()),
                Some(zookeepr_app::vm::tabs::Harness::Codex)
            );
            app.driver.keys("ctrl-shift-t");
            assert_eq!(
                selected(&mut app).as_deref(),
                Some("harness:codex"),
                "the last used kind"
            );
            app.driver.keys("escape");

            app.driver.keys("ctrl-shift-2");
            if cfg!(unix) {
                app.wait("agent.spawn claude", |_| spawned(&log, "claude") == 1);
                assert_eq!(
                    sent(&log).matches("agent.spawn").count(),
                    2,
                    "one create request per chord"
                );
            }
            assert_eq!(menu(&mut app), None, "nothing is asked");
            if cfg!(unix) {
                // The core has not answered: keys typed now wait in the new (pending) tab, not the old one.
                let active = app.read(|r, _| r.active_tab().map(str::to_owned));
                assert!(
                    active.as_deref().is_some_and(|id| id.starts_with("pending:")),
                    "the new agent's tab is shown at once: {active:?}"
                );
            }
            app.driver.keys("ctrl-shift-5");
            assert_eq!(menu(&mut app).expect("the menu opens for Pi").len(), 4);
            if cfg!(unix) {
                assert_eq!(spawned(&log, "pi"), 0, "nothing was sent for Pi");
            }
            app.driver.keys("escape");

            app.driver.keys("ctrl-shift-p");
            let (_, rows) = palette(&mut app).expect("the command palette");
            for listed in ["tab.new_shell", "tab.new_claude", "tab.new_codex", "tab.new_omp"] {
                assert!(rows.iter().any(|r| r == listed), "{listed}: {rows:?}");
            }
            assert!(!rows.iter().any(|r| r == "tab.new_pi"), "Pi is hidden: {rows:?}");
            app.kill_bridge_trees();
        },
    );
}

/// A home whose core finds `claude` only on the `PATH` of its login shell, which tells it once the file it returns exists. The
/// project is there already, as after a restart.
#[cfg(unix)]
fn with_a_late_path(claude: &str) -> (Home, zookeepr_app::conn::env::EnvSpec, std::path::PathBuf) {
    let home = Home::new();
    home.fake_claude_launch(claude);
    let gate = home.state().join("path-is-known");
    std::fs::write(&gate, "").expect("the gate");
    let profile = format!(
        "while [ ! -e '{}' ]; do sleep 0.02; done\nPATH=\"{}:$PATH\"\nexport PATH\n",
        gate.display(),
        home.root().join("fakebin").display()
    );
    std::fs::write(home.user().join(".profile"), profile).expect("a profile");
    home.add_project();
    home.cli(&["core", "stop"], &[]);
    std::fs::remove_file(&gate).expect("the gate");
    let mut spec = home.spec();
    let env = &mut spec.launch.as_mut().expect("a launch").env;
    env.retain(|(key, _)| key != "PATH");
    env.push(("PATH".into(), "/usr/bin:/bin".into()));
    // Its home is a test's all the same.
    env.push(("ZOOKEEPR_ALLOW_REAL_HOME".into(), "1".into()));
    (home, spec, gate)
}

/// AC-TABS-25: a core that just started has not heard from the login shell where the programs are. The chord opens the agent's
/// tab and no menu, and what is typed meanwhile reaches the agent.
#[cfg(unix)]
#[test]
fn a_chord_before_the_path_is_known_waits_for_its_agent() {
    let (mut home, spec, gate) = with_a_late_path("print up\nwait input fix the login\nprint begun\nwait ctl\n");
    let mut app = App::open_envs(vec![spec], None);
    app.connected(&mut home);
    app.in_project();
    app.driver.keys("ctrl-shift-2").type_text("fix the login").keys("enter");
    assert_eq!(menu(&mut app), None, "nobody asked for a menu");
    let front = app.read(|r, _| r.active_tab().map(str::to_owned));
    assert!(front.is_some_and(|id| id.starts_with("pending:")));
    std::fs::write(&gate, "").expect("the gate");
    app.wait("the agent has its task", |a| {
        a.screen().is_some_and(|text| text.contains("begun"))
    });
    let agents = home.cli(&["agent", "list"], &[]);
    assert_eq!(agents.as_array().map(Vec::len), Some(1), "{agents}");
}

/// AC-TABS-25: one that is not installed says so where the core did not know yet, and once it tells, the list is there without
/// a press.
#[cfg(unix)]
#[test]
fn the_programs_are_listed_once_the_path_is_known() {
    let (mut home, spec, gate) = with_a_late_path("wait ctl\n");
    let mut app = App::open_envs(vec![spec], None);
    app.connected(&mut home);
    app.in_project();
    app.driver.keys("ctrl-shift-5");
    assert_eq!(menu(&mut app), None);
    std::fs::write(&gate, "").expect("the gate");
    app.wait("why there is no Pi", |a| {
        a.read(|r, _| {
            r.notice()
                .is_some_and(|n| n.text.starts_with("Could not start the agent: pi was not found"))
        })
    });
    assert_eq!(app.read(|r, cx| r.tab_ids(cx)), Vec::<String>::new());
    app.wait("the list", |a| a.read(|r, _| r.lists_programs()));
    app.driver.keys("ctrl-shift-5");
    assert_eq!(
        menu(&mut app),
        Some(vec!["harness:shell".to_owned(), "harness:claude".to_owned()])
    );
}

/// AC-TABS-25: the tab that waits for its agent has its name, and closing it cancels the start: once the core could start it,
/// nothing runs, and nobody hears of it.
#[cfg(unix)]
#[test]
fn a_tab_that_waits_for_its_agent_can_be_closed() {
    let (mut home, spec, gate) = with_a_late_path("wait ctl\n");
    let mut app = App::open_envs(vec![spec], None);
    app.connected(&mut home);
    app.in_project();
    let names = |app: &mut App| {
        let tabs = app.read(|r, cx| r.strip_tabs(cx));
        tabs.into_iter().map(|t| (t.title, t.harness)).collect::<Vec<_>>()
    };
    app.driver.keys("ctrl-shift-2");
    assert_eq!(
        names(&mut app),
        [("Claude Code".to_owned(), zookeepr_app::vm::tabs::Harness::Claude)]
    );
    app.driver.keys("ctrl-shift-w");
    assert_eq!(names(&mut app), []);
    // The one after it is not meant.
    app.driver.keys("ctrl-shift-1");
    std::fs::write(&gate, "").expect("the gate");
    app.wait("the shell alone", |a| {
        !a.read(|r, _| r.requests_pending()) && names(a).len() == 1
    });
    let agents = || home.cli(&["agent", "list"], &[]).as_array().map(Vec::len);
    app.wait("no agent", |_| agents() == Some(0));
    assert_eq!(app.read(|r, _| r.notice().map(|n| n.text.clone())), None);
}

/// AC-TABS-25: what is typed for an agent that could not be asked for goes to nobody, also when the connection stands by then,
/// and the notice goes on saying why.
#[test]
fn nothing_typed_for_an_agent_without_a_connection_reaches_the_tab_in_front() {
    let mut d = crate::harness::Scenario::new("c3-main").open();
    // Nothing connects it again by itself.
    d.deliver_batch(vec![Item::Why(End::Gone), Item::Ended("gone".into())]);
    let root = crate::tree::root_of(&mut d);
    let front = |cx: &mut gpui::App| {
        let root = root.read(cx);
        root.active_tab().and_then(|id| root.terminal_view(id))
    };
    let view = d.cx.update(front).expect("a terminal");
    let told = |d: &mut Driver| {
        let of = |cx: &mut gpui::App| root.read(cx).notice().map(|n| n.text.clone());
        d.cx.update(of).unwrap_or_default()
    };
    d.keys("ctrl-shift-2").type_text("ok");
    let why = "Could not start the agent: ";
    assert!(told(&mut d).starts_with(why), "{}", told(&mut d));
    assert!(d.cx.update(|cx| view.read(cx).is_deaf(cx)));
    d.type_text("ay fix it");
    assert!(told(&mut d).starts_with(why), "{}", told(&mut d));
}
