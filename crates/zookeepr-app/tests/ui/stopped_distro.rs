//! A distro that was stopped (AC-STATE-34 to 36), through the root as in `servers.rs`: its one start, that no button of a
//! connection which is away does nothing, that the app finds it running again, and what stays bright meanwhile. With
//! `ZK_SERVER_PICTURES=<dir>` its states are saved there.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gpui::{AppContext as _, Context, IntoElement, Render, Window, div};
use serde_json::{Value, json};
use zookeepr_app::conn::Item;
use zookeepr_app::vm::rail::{Distro, EnvState};
use zookeepr_app::vm::server::End;
use zookeepr_proto::msg::DaemonMsg;

use crate::env_snapshot::lists;
use crate::harness::{Spec, case, render::Driver, render::Shot};
use crate::servers::App;
use crate::tree::{has_ink, part};

const SERVER: &str = "[servers.build]\ndestination = \"dev@build\"\nname = \"Build box\"\n";
/// The environments by their index in the root.
const NATIVE: usize = 0;
const UBUNTU: usize = 1;
const BUILD: usize = 2;
/// Once it is over, the banner says that the core does not run (`limits.disconnected_fallback_s`).
const FALLBACK: Duration = Duration::from_secs(31);

fn distro(name: &str, state: EnvState) -> Distro {
    Distro {
        name: name.into(),
        state,
        guid: None,
    }
}

/// This computer, a running Ubuntu and a server, with `env` selected.
fn open(env: usize) -> App {
    let mut app = App::start_with(SERVER, vec![distro("Ubuntu", EnvState::Connected)]);
    app.d
        .click(["rail.env:native", "rail.env:wsl:Ubuntu", "rail.env:ssh:build"][env]);
    app
}

impl App {
    fn ends(&mut self, env: usize) {
        self.deliver(env, Item::Ended("eof".into()));
    }

    /// `wsl --shutdown`: Ubuntu's link ends, and it does not run any more.
    fn shut_down(&mut self) {
        self.running.lock().expect("the running distros").clear();
        self.ends(UBUNTU);
        assert_eq!(self.state_of("wsl:Ubuntu"), EnvState::Stopped);
    }

    fn told_stopped(&mut self, env: usize) {
        let event = json!({"ev": "core.stopped", "seq": 1, "removed": false});
        self.event(env, event);
        self.ends(env);
    }

    fn event(&mut self, env: usize, event: Value) {
        let event = serde_json::from_value(event).expect("an event");
        self.deliver(env, Item::Msg(DaemonMsg::Event(event)));
    }

    /// The core speaks another protocol.
    fn refuses(&mut self, env: usize) {
        let refused = json!({"code": "proto_mismatch", "have": 1, "build": "0.0.1+00000000", "live_terminals": 4});
        let refused = serde_json::from_value(refused).expect("a refusal");
        self.deliver(env, Item::Msg(DaemonMsg::Refused(refused)));
    }

    fn state_of(&mut self, id: &str) -> EnvState {
        let rail = self.rail();
        rail.into_iter().find(|(env, _)| env == id).expect("on the rail").1
    }

    /// What a press could change: the banner, the rail, the bridges, a question, a dialog, a palette, a notice.
    fn seen(&mut self) -> Vec<String> {
        let banner = self.shown_banner();
        let rail = self.rail();
        self.read(|root, cx| {
            vec![
                format!("{banner:?}"),
                format!("{rail:?}"),
                format!("{:?}", root.bridge_pids()),
                format!("{}", root.ask_view().is_some()),
                format!("{}", root.dialog(cx).is_some()),
                format!("{}", root.palette().is_some()),
                format!("{:?}", root.notice().map(|notice| notice.text.clone())),
            ]
        })
    }

    /// The core of `env` answers.
    fn connected_again(&mut self, env: usize) {
        self.welcome(env, 1000);
        assert_eq!(self.shown_banner(), None, "connected");
        assert!(self.buttons().is_empty(), "connected");
    }

    /// Every button that the banner and the panel's notice offer.
    fn buttons(&mut self) -> Vec<String> {
        let shot = self.d.capture();
        let of = |prefix| shot.ids_matching(prefix).into_iter().map(|b| b.id.clone());
        of("term.banner.action:").chain(of("panel.notice.action:")).collect()
    }
}

/// How a connection got into a state, and the buttons it shows then.
type State = (&'static str, fn(&mut App), &'static [&'static str]);

/// In each of `states` of `env` the buttons are the listed ones, and each of them does something. One window goes through
/// them all, connected again before each: the first is reached from a connection that never was. `Open logs folder` is not
/// pressed: it opens a folder on the desktop.
fn each_button_acts(env: usize, states: &[State]) {
    let mut app = open(env);
    let mut fresh = true;
    for (state, reach, buttons) in states {
        let pressed = buttons.iter().filter(|button| !button.ends_with("Open logs folder"));
        // A state without buttons is looked at too.
        for button in pressed.map(Some).chain(buttons.is_empty().then_some(None)) {
            if app.d.capture().has_id("dialog.btn:cancel") {
                app.d.click("dialog.btn:cancel");
            }
            // A press that opened a dialog left the state as it was.
            if fresh || app.buttons() != *buttons {
                if !std::mem::take(&mut fresh) {
                    app.connected_again(env);
                }
                reach(&mut app);
            }
            assert_eq!(app.buttons(), *buttons, "{state}");
            let Some(button) = button else { continue };
            let before = app.seen();
            app.d.click(button);
            app.d.capture();
            assert_ne!(app.seen(), before, "{state}: {button} did nothing");
        }
    }
}

const RESTART: &[&str] = &["term.banner.action:Restart core", "term.banner.action:Open logs folder"];

/// AC-STATE-34. The states of a connected core are pressed in `state_update.rs`, `state_banner.rs`, `two_apps.rs` and
/// `server_state.rs`.
#[test]
fn every_button_of_a_native_core_that_is_away_acts() {
    case(
        "every_button_of_a_native_core_that_is_away_acts",
        Some("AC-STATE-34"),
        "s-disconnected-30s",
        "interact",
        || {
            each_button_acts(
                NATIVE,
                &[
                    (
                        "a refusing core that is gone",
                        |app| {
                            app.refuses(NATIVE);
                            app.ends(NATIVE);
                        },
                        &["term.banner.action:Restart core (ends 4 terminals)"],
                    ),
                    ("lost", |app| app.ends(NATIVE), &[]),
                    (
                        "lost for long, all attempts of a minute used",
                        |app| {
                            for _ in 0..6 {
                                app.ends(NATIVE);
                                app.d.advance(Duration::from_secs(6));
                            }
                        },
                        RESTART,
                    ),
                    (
                        "stopped from elsewhere",
                        |app| {
                            app.welcome(NATIVE, 1000);
                            app.told_stopped(NATIVE);
                        },
                        &["term.banner.action:Start again"],
                    ),
                ],
            );
        },
    );
}

const START: &[&str] = &["term.banner.action:Start Ubuntu"];

#[test]
fn every_button_of_a_distro_that_runs_acts() {
    case(
        "every_button_of_a_distro_that_runs_acts",
        Some("AC-STATE-34"),
        "s-wsl-stopped",
        "interact",
        || {
            each_button_acts(
                UBUNTU,
                &[
                    (
                        "lost for long",
                        |app| {
                            app.ends(UBUNTU);
                            app.d.advance(FALLBACK);
                        },
                        RESTART,
                    ),
                    (
                        "its core stopped from elsewhere",
                        |app| {
                            app.welcome(UBUNTU, 1000);
                            app.told_stopped(UBUNTU);
                        },
                        &["term.banner.action:Start again"],
                    ),
                ],
            );
        },
    );
}

#[test]
fn a_stopped_distro_has_one_button_and_it_starts_it() {
    case(
        "a_stopped_distro_has_one_button_and_it_starts_it",
        Some("AC-STATE-34"),
        "s-wsl-stopped",
        "interact",
        || {
            each_button_acts(
                UBUNTU,
                &[
                    ("never connected", App::shut_down, START),
                    (
                        "stopped for long",
                        |app| {
                            app.welcome(UBUNTU, 1000);
                            app.shut_down();
                            app.d.advance(FALLBACK);
                        },
                        START,
                    ),
                    (
                        "after its core was stopped from elsewhere",
                        |app| {
                            app.welcome(UBUNTU, 1000);
                            app.running.lock().expect("the running distros").clear();
                            app.told_stopped(UBUNTU);
                        },
                        START,
                    ),
                    (
                        "after its core refused",
                        |app| {
                            app.refuses(UBUNTU);
                            app.shut_down();
                        },
                        START,
                    ),
                ],
            );
        },
    );
}

#[test]
fn every_button_of_a_server_that_is_away_acts() {
    case(
        "every_button_of_a_server_that_is_away_acts",
        Some("AC-STATE-34"),
        "s-server-state",
        "interact",
        || {
            each_button_acts(
                BUILD,
                &[
                    (
                        "disconnected by the user",
                        |app| {
                            app.welcome(BUILD, 1000);
                            assert!(app.run("server.disconnect"));
                        },
                        &["panel.notice.action:stopped"],
                    ),
                    (
                        "lost",
                        |app| {
                            app.welcome(BUILD, 1000);
                            app.fail(BUILD, End::Lost);
                        },
                        &["term.banner.action:Try now"],
                    ),
                    (
                        "stopped from elsewhere",
                        |app| {
                            app.welcome(BUILD, 1000);
                            app.told_stopped(BUILD);
                        },
                        &["term.banner.action:Start again"],
                    ),
                    (
                        "its identity changed, while it is tried again",
                        |app| {
                            app.fail(BUILD, End::ChangedHost(Default::default()));
                        },
                        &["term.banner.action:Show details", "term.banner.action:Try again"],
                    ),
                ],
            );
        },
    );
}

/// AC-STATE-34: from the click on, the banner and the panel say that it starts, for as long as that attempt runs; the
/// window's title speaks of no reconnecting while nothing reconnects.
#[test]
fn a_started_distro_says_that_it_starts() {
    case(
        "a_started_distro_says_that_it_starts",
        Some("AC-STATE-34"),
        "s-wsl-stopped",
        "interact",
        || {
            let mut app = open(UBUNTU);
            app.welcome(UBUNTU, 1000);
            app.shut_down();
            app.d.advance(FALLBACK);
            let title = |app: &mut App| app.read(|root, cx| root.title(cx)).expect("a title");
            assert!(!title(&mut app).contains("reconnecting"), "{}", title(&mut app));
            app.d.click(START[0]);
            for _ in 0..2 {
                let shot = app.d.capture();
                assert!(shot.has_id("term.banner:distro_starting") && shot.has_id("panel.notice:starting"));
                assert!(app.d.text_dump().has("Starting Ubuntu…"));
                assert!(app.buttons().is_empty());
                app.d.advance(FALLBACK);
            }
            // It was stopped again before its core answered.
            app.shut_down();
            assert_eq!(app.buttons(), START);
            // The line on the Agents page is a start too.
            assert!(app.run("skills.open"));
            app.d.click("skills.notice:wsl:Ubuntu");
            assert_eq!(app.state_of("wsl:Ubuntu"), EnvState::Starting);
        },
    );
}

struct OtherApp;

impl Render for OtherApp {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The user goes to another program and comes back.
fn away_and_back(app: &mut App) {
    let other = Driver::open_view(&mut app.d.cx, (200.0, 200.0), Rc::new(Cell::new(0)), |_, cx| {
        cx.new(|_| OtherApp)
    });
    for window in [other, app.d.window] {
        app.d
            .cx
            .update_window(window, |_, window, _| window.activate_window())
            .expect("the window");
        app.d.cx.run_until_parked();
    }
    app.d.capture();
}

/// AC-STATE-35: a distro that was started outside the app is connected once the user is back, and asked about only then:
/// one question, however many are stopped, and none where nothing is stopped.
#[test]
fn a_distro_that_runs_again_is_connected_when_the_user_is_back() {
    case(
        "a_distro_that_runs_again_is_connected_when_the_user_is_back",
        Some("AC-STATE-35"),
        "s-wsl-stopped",
        "interact",
        || {
            let distros = vec![distro("Ubuntu", EnvState::Connected), distro("Arch", EnvState::Stopped)];
            let mut app = App::start_with("", distros);
            app.welcome(NATIVE, 1000);
            app.welcome(UBUNTU, 1000);
            app.shut_down();
            let asked = |app: &App| app.asked.swap(0, Ordering::Relaxed);
            asked(&app);

            away_and_back(&mut app);
            assert_eq!(asked(&app), 1, "one question about both");
            assert_eq!(app.state_of("wsl:Ubuntu"), EnvState::Stopped, "asking starts nothing");

            app.running
                .lock()
                .expect("the running distros")
                .push("ubuntu".to_owned());
            app.d.advance(Duration::from_secs(3600));
            assert_eq!(asked(&app), 0, "no timer asks");
            away_and_back(&mut app);
            assert_eq!(asked(&app), 1);
            assert_eq!(app.state_of("wsl:Ubuntu"), EnvState::Starting);
            assert_eq!(app.state_of("wsl:Arch"), EnvState::Stopped);
            app.welcome(UBUNTU, 1000);
            assert_eq!(app.state_of("wsl:Ubuntu"), EnvState::Connected);

            // Selecting asks too.
            app.running.lock().expect("the running distros").push("Arch".to_owned());
            app.d.click("rail.env:wsl:Arch");
            app.d.capture();
            assert_eq!(app.state_of("wsl:Arch"), EnvState::Starting);
            asked(&app);
            away_and_back(&mut app);
            app.d.click("rail.env:native");
            assert_eq!(asked(&app), 0, "nothing is stopped");
        },
    );
}

/// AC-STATE-35: what the user hid, and a core that was stopped on purpose, stay as they are.
#[test]
fn a_hidden_distro_and_a_core_stopped_on_purpose_are_left_alone() {
    case(
        "a_hidden_distro_and_a_core_stopped_on_purpose_are_left_alone",
        Some("AC-STATE-35"),
        "s-wsl-stopped",
        "interact",
        || {
            let distros = vec![distro("Ubuntu", EnvState::Connected), distro("Arch", EnvState::Stopped)];
            let mut app = App::start_with("[environments]\nhidden = [\"wsl:Arch\"]\n", distros);
            app.welcome(UBUNTU, 1000);
            app.running.lock().expect("the running distros").clear();
            app.told_stopped(UBUNTU);
            assert_eq!(app.state_of("wsl:Ubuntu"), EnvState::Stopped);
            *app.running.lock().expect("the running distros") = vec!["Ubuntu".into(), "Arch".into()];
            app.asked.store(0, Ordering::Relaxed);
            away_and_back(&mut app);
            app.d.click("rail.env:wsl:Ubuntu");
            assert_eq!(app.asked.load(Ordering::Relaxed), 0, "nobody to ask about");
            assert_eq!(app.state_of("wsl:Ubuntu"), EnvState::Stopped);
            assert_eq!(app.buttons(), START, "the user can still start it");
        },
    );
}

fn brightest(shot: &Shot, id: &str) -> u8 {
    let (x0, y0, x1, y1) = shot.device_rect(shot.bounds_of(id));
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .flat_map(|(x, y)| shot.pixel(x, y).0)
        .max()
        .unwrap_or(0)
}

/// AC-STATE-36: a distro that was stopped under the app: the tree is of the past and dim; the rail, the panel's head, its
/// search, the notice and the banner are not.
#[test]
fn only_what_is_of_the_past_is_dim() {
    case(
        "only_what_is_of_the_past_is_dim",
        Some("AC-STATE-36"),
        "s-wsl-stopped",
        "probe",
        || {
            let distros = vec![distro("Ubuntu", EnvState::Connected)];
            let mut app = App::drawn(crate::harness::Backend::selected(), "", distros);
            app.welcome(NATIVE, 1000);
            app.welcome(UBUNTU, 1000);
            app.d.click("rail.env:wsl:Ubuntu");
            let w = ["w_000000a1", "w_000000a2"];
            let (projects, worktrees, _) = lists(
                "wsl:Ubuntu",
                "p_0000000a",
                w,
                ["t_00000001", "t_00000002", "t_00000003"],
            );
            let project = projects.iter().map(|project| ("project", json!(project)));
            let worktree = worktrees.iter().map(|worktree| ("worktree", json!(worktree)));
            for (kind, value) in project.chain(worktree) {
                app.event(UBUNTU, json!({"ev": "upsert", "seq": 1, "kind": kind, "value": value}));
            }
            app.picture("connected");
            let live = app.d.capture();
            app.shut_down();
            app.d.advance(FALLBACK);
            app.picture("stopped");
            let stopped = app.d.capture();
            if stopped.backend.has_pixels() {
                for id in [
                    "rail",
                    "rail.env:native",
                    "rail.env:wsl:Ubuntu",
                    "panel.head.name",
                    "panel.head.hide",
                    "panel.search",
                    "panel.tree.header",
                ] {
                    assert_eq!(brightest(&stopped, id), brightest(&live, id), "{id}");
                }
                let spec = Spec::get();
                assert!(has_ink(&stopped, stopped.bounds_of(START[0]), spec.color("fg")));
                let line = stopped.bounds_of("panel.notice.line:stopped");
                assert!(has_ink(&stopped, line, spec.color("muted")));
                let (name, was) = (part("name", w[0]), part("name", w[0]));
                let (now, before) = (brightest(&stopped, &name), brightest(&live, &was));
                assert!(u16::from(now) * 2 < u16::from(before), "{before} → {now}");
            }
        },
    );
}
