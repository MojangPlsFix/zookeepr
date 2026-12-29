//! New-tab launch against a real core without any agent harness on its PATH (M3.U7, AC-TABS-21, AC-TABS-25): the
//! chooser lists the shell only, a quick-launch chord of a program that is not there opens it and sends
//! nothing, and the palette lists no launch action for it.

use zookeepr_app::ui::root::RootView;
use zookeepr_app::vm::palette::Mode;

use crate::conn::{App, Home};
use crate::harness::case;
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
