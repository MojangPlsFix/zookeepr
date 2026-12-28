//! Linux servers in the window (AC-SSH-39 to 42, AC-SSH-44, AC-RAIL-25 to 27): the dialog, the rail and the settings page
//! over a scripted `config.toml`, with connections that do nothing until the test speaks for the server.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{ClipboardItem, Entity};
use serde_json::json;
use zookeepr_app::conn::{Item, Launch};
use zookeepr_app::ui::root::{RootView, set_test_native_os};
use zookeepr_app::vm::conn_state::Banner;
use zookeepr_app::vm::rail::{Distro, EnvState, NativeOs};
use zookeepr_app::vm::server::{End, Server};
use zookeepr_app::vm::server_dialog::SETUP_TOLD;
use zookeepr_app::windows_setup::Setup;
use zookeepr_proto::msg::{DaemonMsg, Settings};

use crate::harness::{Backend, case, config::MemConfig, render::Driver};
use crate::root_wiring::through_root::{config, open_root_on, silent};

std::thread_local! {
    /// How often this computer would have been prepared as a server.
    static SET_UP: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Names a folder to draw what the tests see into, for looking at it; else nothing is drawn.
const PICTURES: &str = "ZK_SERVER_PICTURES";

/// One attempt to connect: the address and whether `ssh` may ask.
type Attempts = Rc<RefCell<Vec<(String, bool)>>>;

pub(crate) struct App {
    pub(crate) d: Driver,
    pub(crate) root: Entity<RootView>,
    pub(crate) file: MemConfig,
    pub(crate) attempts: Attempts,
    pub(crate) _home: Home,
}

pub(crate) struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The `zookeepr` of this computer in `dir`: a bridge that never answers, and a `ssh-ask` that says it listens.
fn zookeepr(dir: &Path) -> Launch {
    let ready = r#"{"ready":{"socket":"x","token":"y"}}"#;
    std::fs::create_dir_all(dir).expect("the folder");
    let (file, text) = if cfg!(windows) {
        (
            "zookeepr.cmd",
            format!("@if \"%1\"==\"ssh-ask\" echo {ready}\r\n@more > nul\r\n"),
        )
    } else {
        let script = format!("#!/bin/sh\n[ \"$1\" = ssh-ask ] && echo '{ready}'\ncat >/dev/null\n:\n");
        ("zookeepr", script)
    };
    let program = dir.join(file);
    std::fs::write(&program, text).expect("the stand-in");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    Launch {
        program,
        args: Vec::new(),
        ..silent("native", None)
    }
}

impl App {
    pub(crate) fn start(text: &str) -> App {
        App::start_with(text, Vec::new())
    }

    pub(crate) fn start_with(text: &str, distros: Vec<Distro>) -> App {
        App::launching(text, distros, |server| silent(server.destination.as_str(), None))
    }

    /// Servers are connected with what `launch` makes for them.
    pub(crate) fn launching(text: &str, distros: Vec<Distro>, launch: impl Fn(&Server) -> Launch + 'static) -> App {
        let file = MemConfig::new(text);
        let mut app_config = config(&file, distros);
        let attempts = Attempts::default();
        let made = attempts.clone();
        app_config.set_server_launch(Box::new(move |server, asking| {
            if asking {
                made.borrow_mut().push((server.destination.as_str().to_owned(), true));
            }
            let mut launch = launch(server);
            if asking {
                launch.env.push(("ZK_ASKING".into(), "1".into()));
            }
            launch
        }));
        // Never the real one, which prepares the computer the tests run on.
        app_config = app_config.with_setup(Setup {
            text: || ("the setup".to_owned(), true),
            here: || {
                SET_UP.with(|times| times.set(times.get() + 1));
                Ok(())
            },
        });
        app_config.set_ssh_hosts(Arc::new(|| ["build", "web-1", "web-2"].map(str::to_owned).to_vec()));
        let home = crate::harness::test_home(true);
        let native = zookeepr(&home);
        let envs = app_config.environments(native);
        let backend = match std::env::var_os(PICTURES) {
            Some(_) => Backend::selected(),
            None => Backend::NoGpu,
        };
        let (mut d, root) = open_root_on(backend, "s-servers", app_config);
        d.cx.update_window(d.window, |_, window, cx| {
            root.update(cx, |r, cx| r.connect(envs, Settings::default(), window, cx));
        })
        .expect("connect");
        d.capture();
        App {
            d,
            root,
            file,
            attempts,
            _home: Home(home),
        }
    }

    /// Waits until the connection of the server `id` the user asked for runs.
    pub(crate) fn asking(&mut self, id: &str) {
        let start = Instant::now();
        while !self.read(|root, _| root.bridge_pids().iter().any(|(env, _)| env == id)) {
            assert!(start.elapsed() < Duration::from_secs(20), "{id} is never connected");
            std::thread::sleep(Duration::from_millis(5));
            self.d.cx.run_until_parked();
        }
        self.d.capture();
    }

    pub(crate) fn read<R>(&mut self, f: impl FnOnce(&RootView, &gpui::App) -> R) -> R {
        let root = self.root.clone();
        self.d.cx.update(|cx| f(root.read(cx), cx))
    }

    pub(crate) fn rail(&mut self) -> Vec<(String, EnvState)> {
        self.read(|root, cx| root.rail_envs(cx).into_iter().map(|e| (e.id, e.state)).collect())
    }

    pub(crate) fn selected(&mut self) -> String {
        self.read(|root, _| root.selected_env().map(str::to_owned))
            .expect("an environment")
    }

    pub(crate) fn shown_banner(&mut self) -> Option<Banner> {
        let root = self.root.clone();
        self.d.cx.update(|cx| root.update(cx, |root, cx| root.banner(cx)))
    }

    /// What the open dialog says: its error, else its line.
    pub(crate) fn told(&mut self) -> Option<(bool, String)> {
        self.read(|root, cx| {
            let dialog = root.server_dialog()?.read(cx).dialog();
            Some(match dialog.error() {
                Some(error) => (true, error.to_owned()),
                None => (false, dialog.line().to_owned()),
            })
        })
    }

    /// The link of environment `env` brings `item`.
    pub(crate) fn deliver(&mut self, env: usize, item: Item) {
        let root = self.root.clone();
        self.d.cx.update(|cx| root.read(cx).deliver(env, item));
        self.d.capture();
    }

    pub(crate) fn fail(&mut self, env: usize, end: End) {
        self.deliver(env, Item::Why(end));
        self.deliver(env, Item::Ended("it ended".into()));
    }

    pub(crate) fn welcome(&mut self, env: usize, uid: u32) {
        self.welcome_of(env, uid, env);
    }

    /// Environment `env` is welcomed by the core `core`.
    fn welcome_of(&mut self, env: usize, uid: u32, core: usize) {
        let welcome = json!({
            "proto": 2, "build": "0.1.0+00000000", "pid": 7, "started_ms": core, "ghostty": "x", "safe_mode": false,
            "live_terminals": 0, "persistence": "durable",
            "env": {"id": "native", "kind": "native", "home": "/home/dev", "shell": "/bin/sh", "uid": uid},
        });
        let welcome = serde_json::from_value(welcome).expect("a welcome");
        self.deliver(env, Item::Msg(DaemonMsg::Welcome(welcome)));
    }

    pub(crate) fn run(&mut self, action: &str) -> bool {
        let root = self.root.clone();
        let ran = self.d.cx.update_window(self.d.window, |_, window, cx| {
            root.update(cx, |r, cx| r.run_action(action, window, cx))
        });
        self.d.capture();
        ran.expect("the window")
    }

    pub(crate) fn picture(&mut self, name: &str) {
        if let Some(dir) = std::env::var_os(PICTURES) {
            let dir = std::path::Path::new(&dir).join(name);
            std::fs::create_dir_all(&dir).expect("the folder");
            self.d.capture().save(&dir);
        }
    }
}

/// AC-KEY-17: after `+` was clicked and the dialog cancelled, what is typed opens nothing.
#[test]
fn typing_after_a_cancelled_server_adds_none() {
    case(
        "typing_after_a_cancelled_server_adds_none",
        Some("AC-KEY-17"),
        "s-servers",
        "interact",
        || {
            let mut app = App::start("# mine\n");
            app.d.click("rail.add");
            assert_eq!(app.d.capture().focus(), Some("server.address"));
            app.d.keys("escape");
            app.d.capture();
            app.d.type_text("git status").keys("enter");
            assert_eq!(app.d.capture().focus(), None);
            assert_eq!(app.file.text(), "# mine\n");
        },
    );
}

/// AC-RAIL-14: a press that travels within the button, or comes back to it, selects; one released beside the rail does not.
#[test]
fn a_press_that_travels_on_an_environment_selects_it() {
    case(
        "a_press_that_travels_on_an_environment_selects_it",
        Some("AC-RAIL-14"),
        "s-servers",
        "interact",
        || {
            let mut app = App::start(TWO);
            let first = app.selected();
            let (x, y) = app.d.hold("rail.env:ssh:b");
            app.d
                .drag_to((x + 6.0, y))
                .drag_to((x + 200.0, y))
                .release((x + 200.0, y));
            assert_eq!(app.selected(), first, "released beside the rail");

            for (id, path) in [
                ("ssh:b", &[(3.0, 0.0)][..]),
                ("ssh:a", &[(-9.0, 9.0), (10.0, -10.0)]),
                ("ssh:b", &[(0.0, -40.0), (0.0, 4.0)]),
            ] {
                let (x, y) = app.d.hold(&format!("rail.env:{id}"));
                let mut at = (x, y);
                for (dx, dy) in path {
                    at = (x + dx, y + dy);
                    app.d.drag_to(at);
                }
                app.d.release(at);
                assert_eq!(app.selected(), id, "{path:?}");
            }
            assert_eq!(
                app.read(|root, _| root.ui_state().env_order.clone()),
                Vec::<String>::new()
            );
        },
    );
}

fn row(id: &str, state: EnvState) -> (String, EnvState) {
    (id.to_owned(), state)
}

/// AC-SSH-40, AC-SSH-44, AC-RAIL-26: from `+` a server is typed, connected in front of the user, corrected after a failure
/// and there at the end; signing in as root is said once.
#[test]
fn a_server_is_added_with_one_field() {
    case(
        "a_server_is_added_with_one_field",
        None,
        "s-servers",
        "interact",
        || {
            let mut app = App::start("# mine\n");
            app.d.click("rail.add");
            app.picture("add-empty");
            assert_eq!(app.d.capture().focus(), Some("server.address"));

            // Refused at the field, nothing saved.
            app.d.type_text("-oProxyCommand=x");
            app.d.keys("enter");
            app.picture("add-refused");
            assert_eq!(app.told(), Some((true, "A server cannot start with a dash.".into())));
            assert_eq!(app.file.text(), "# mine\n");

            // A host of the ssh config behind the user that was typed.
            app.d.keys("ctrl-a");
            app.d.type_text("dev@web");
            app.d.keys("down");
            app.picture("add-hosts");
            app.d.keys("down enter enter");
            assert_eq!(
                app.file.text(),
                "# mine\n\n[servers.web-2]\ndestination = \"dev@web-2\"\n"
            );
            assert_eq!(*app.attempts.borrow(), [("dev@web-2".to_owned(), true)]);
            assert_eq!(app.told(), Some((false, "Checking web-2…".into())));
            assert_eq!(app.selected(), "ssh:web-2", "a question shows over its server");
            app.asking("ssh:web-2");
            app.deliver(1, Item::Installing(40));
            app.picture("add-installing");
            assert_eq!(app.told(), Some((false, "Installing zookeepr on web-2, 40 %…".into())));
        },
    );
}

#[test]
fn a_server_that_fails_is_corrected_in_place() {
    case(
        "a_server_that_fails_is_corrected_in_place",
        None,
        "s-servers",
        "interact",
        || {
            let mut app = App::start("# mine\n");
            app.d.click("rail.add");
            app.d.type_text("dev@web-2");
            app.d.keys("enter");
            app.asking("ssh:web-2");

            // It fails: the reason, what was typed, and no further attempt by itself.
            app.fail(
                1,
                End::Unreachable("connect to host web-2 port 22: Connection timed out".into()),
            );
            app.picture("add-failed");
            let (error, text) = app.told().expect("the dialog stays");
            assert!(error && text.starts_with("web-2 does not answer."), "{text}");
            assert_eq!(app.rail()[1], row("ssh:web-2", EnvState::Stopped));
            app.d.advance(Duration::from_secs(60));
            assert!(!app.read(|root, _| root.bridge_pids().iter().any(|(id, _)| id == "ssh:web-2")));

            // Corrected, the new entry takes the place of the old one.
            app.d.keys("ctrl-a");
            app.d.type_text("root@build:2222");
            app.d.keys("tab");
            app.d.type_text("Build box");
            app.d.keys("enter");
            assert_eq!(
                app.file.text(),
                "# mine\n\n[servers.build]\ndestination = \"root@build:2222\"\nname = \"Build box\"\n"
            );
            assert_eq!(app.attempts.borrow().len(), 2);
            app.asking("ssh:build");
            app.welcome(2, 0);
            app.picture("add-root");
            let told = app.told();
            assert!(
                told.as_ref()
                    .is_some_and(|(error, text)| !error && text.contains("sign in as root")),
                "{told:?}"
            );
            app.d.keys("enter");
            assert_eq!(app.told(), None);
            assert_eq!(app.selected(), "ssh:build");
            assert_eq!(
                app.rail(),
                [row("native", EnvState::Starting), row("ssh:build", EnvState::Connected)]
            );
            app.picture("added");
        },
    );
}

#[test]
fn a_server_that_is_there_already_is_refused_and_no_root_leaves_nothing_to_read() {
    case(
        "a_server_that_is_there_already_is_refused_and_no_root_leaves_nothing_to_read",
        None,
        "s-servers",
        "interact",
        || {
            let mut app =
                App::start("[servers.build]\ndestination = \"ssh://root@build:2222\"\nname = \"Build box\"\n");
            // The same server again.
            assert!(app.run("server.add"));
            app.d.type_text("root@build:2222");
            app.d.keys("enter");
            assert_eq!(
                app.told(),
                Some((true, "This server is there already: Build box.".into()))
            );
            app.d.keys("escape");
            assert_eq!(app.told(), None);
            assert_eq!(app.rail().len(), 2);

            // Without root nothing is left to read.
            assert!(app.run("server.add"));
            app.d.type_text("dev@web-1");
            app.d.keys("enter");
            app.asking("ssh:web-1");
            app.welcome(2, 1000);
            assert_eq!((app.told(), app.selected()), (None, "ssh:web-1".to_owned()));
            app.d.keys("ctrl-shift-p");
            assert!(crate::pal::palette_focused(&mut app.d), "AC-KEY-17: the keys arrive");
        },
    );
}

/// AC-SSH-40: cancelling takes a server that never connected back, and shows what was shown before.
/// A cancelled dialog's server is gone: the file, the rail and every connection of it.
fn cancelled_leaves_nothing(name: &str, fail_first: bool) {
    case(name, None, "s-servers", "interact", || {
        let mut app = App::start("# mine\n");
        assert!(app.run("server.add"));
        app.d.type_text("dev@build");
        app.d.keys("enter");
        assert_eq!(app.selected(), "ssh:build");
        if fail_first {
            app.asking("ssh:build");
            app.fail(1, End::SignIn);
            assert!(
                app.told()
                    .is_some_and(|(error, text)| error && text.contains("sign-in"))
            );
        }
        app.d.keys("escape");
        assert_eq!(app.told(), None);
        assert_eq!((app.selected().as_str(), app.rail().len()), ("native", 1));
        assert_eq!(app.file.text(), "# mine\n");
        assert!(app.read(|root, _| root.bridge_pids().iter().all(|(id, _)| id == "native")));
    });
}

#[test]
fn a_cancelled_server_leaves_nothing() {
    cancelled_leaves_nothing("a_cancelled_server_leaves_nothing", false);
}

#[test]
fn a_cancelled_server_that_failed_leaves_nothing() {
    cancelled_leaves_nothing("a_cancelled_server_that_failed_leaves_nothing", true);
}

/// A file that cannot be written: said at the field.
#[test]
fn a_server_that_cannot_be_saved_is_not_added() {
    case(
        "a_server_that_cannot_be_saved_is_not_added",
        None,
        "s-servers",
        "interact",
        || {
            let mut app = App::start("# mine\n");
            app.file.set_read_only(true);
            assert!(app.run("server.add"));
            app.d.type_text("dev@build");
            app.d.keys("enter");
            assert!(
                app.told()
                    .is_some_and(|(error, text)| error && text.starts_with("Not saved"))
            );
            assert_eq!(app.rail().len(), 1);
        },
    );
}

pub(crate) const TWO: &str =
    "[servers.a]\ndestination = \"dev@a\"\n\n[servers.b]\ndestination = \"dev@b\"\nname = \"Bee\"\n";

/// The two servers of `TWO` with `ssh:b`, the last of the rail, selected and connected.
fn two_with_b_connected() -> App {
    let mut app = App::start(TWO);
    app.d.click("rail.env:ssh:b");
    app.welcome(2, 1000);
    app
}

/// The two servers of `TWO`, `ssh:b` moved up to the top with the keys and connected.
fn two_with_b_on_top() -> App {
    let mut app = App::start(TWO);
    let starting = |id: &str| row(id, EnvState::Starting);
    assert_eq!(app.rail(), [starting("native"), starting("ssh:a"), starting("ssh:b")]);
    assert!(app.attempts.borrow().is_empty(), "nothing may ask at the start");

    // Up with the keys on the rail, down in the palette.
    app.d.click("rail.env:ssh:b");
    app.run("env.move_up");
    assert_eq!(app.rail(), [starting("native"), starting("ssh:b"), starting("ssh:a")]);
    assert!(app.run("env.move_up") && !app.run("env.move_up"));
    assert_eq!(app.rail()[0], starting("ssh:b"));
    app.welcome(2, 1000);
    app
}

#[test]
fn a_server_is_moved_and_renamed_where_it_is() {
    case(
        "a_server_is_moved_and_renamed_where_it_is",
        None,
        "s-servers",
        "interact",
        || {
            let mut app = two_with_b_on_top();
            // Renamed: the same environment at its place, connected as it was.
            assert!(app.run("env.edit"));
            assert_eq!(app.d.capture().focus(), Some("modal.name"));
            app.picture("edit");
            app.d.keys("ctrl-a");
            app.d.type_text("Hive");
            app.d.keys("enter");
            assert!(!app.d.capture().has_id("modal"));
            assert_eq!(app.rail()[0], row("ssh:b", EnvState::Connected));
            assert_eq!(
                app.read(|root, cx| root.rail_envs(cx)[0].tooltip.title.clone()),
                "SSH · Hive"
            );
            assert!(app.file.text().contains("name = \"Hive\""));
            assert!(app.attempts.borrow().is_empty());
        },
    );
}

#[test]
fn a_server_is_connected_anew_by_a_new_address() {
    case(
        "a_server_is_connected_anew_by_a_new_address",
        None,
        "s-servers",
        "interact",
        || {
            let mut app = two_with_b_connected();
            let starting = |id: &str| row(id, EnvState::Starting);
            // Another address: a new connection, by the user's click.
            assert!(app.run("env.edit"));
            app.d.keys("shift-tab ctrl-a");
            app.d.type_text("-x");
            app.d.keys("enter");
            assert!(app.d.capture().has_id("modal.address.error"));
            app.d.keys("ctrl-a");
            app.d.type_text("dev@c");
            app.d.keys("enter");
            assert!(!app.d.capture().has_id("modal"));
            assert_eq!(app.rail()[2], starting("ssh:b"));
            assert_eq!(*app.attempts.borrow(), [("dev@c".to_owned(), true)]);
        },
    );
}

#[test]
fn a_disconnected_server_stays_away_until_it_is_connected() {
    case(
        "a_disconnected_server_stays_away_until_it_is_connected",
        None,
        "s-servers",
        "interact",
        || {
            let mut app = two_with_b_connected();
            let starting = |id: &str| row(id, EnvState::Starting);
            // Disconnected it stays away until it is connected.
            assert!(!app.run("server.connect") && app.run("server.disconnect"));
            assert_eq!(app.rail()[2], row("ssh:b", EnvState::Stopped));
            app.picture("not-connected");
            app.d.advance(Duration::from_secs(60));
            assert_eq!(app.rail()[2], row("ssh:b", EnvState::Stopped));
            app.d.click("panel.notice.action:stopped");
            assert_eq!(app.rail()[2], starting("ssh:b"));
            assert_eq!(app.attempts.borrow().len(), 1);
        },
    );
}

/// AC-SSH-95: a server that waits long for its next attempt is tried as soon as the computer woke up or has a network
/// again, not when its wait is over.
#[test]
fn a_waiting_server_is_tried_at_once_when_the_computer_is_back() {
    case(
        "a_waiting_server_is_tried_at_once_when_the_computer_is_back",
        None,
        "s-servers",
        "interact",
        || {
            let mut app = two_with_b_connected();
            let trying = |app: &mut App| app.read(|root, _| root.bridge_pids().iter().any(|(id, _)| id == "ssh:b"));
            app.fail(2, End::Lost);
            // Away for over ten minutes: every attempt fails, and the next is five minutes off.
            for _ in 0..2 {
                assert!(trying(&mut app));
                app.fail(2, End::Lost);
                app.d.advance(Duration::from_secs(700));
            }
            assert!(trying(&mut app));
            app.fail(2, End::Lost);
            app.d.advance(Duration::from_secs(90));
            assert!(!trying(&mut app), "it waits");

            let root = app.root.clone();
            app.d.cx.update(|cx| root.update(cx, |root, cx| root.hurry_servers(cx)));
            app.d.capture();
            assert!(trying(&mut app), "tried at once");
        },
    );
}

/// What a program copies reaches the clipboard, from a server that is not shown too and with no notice; with the
/// setting off the clipboard keeps what it held. A server that does not keep the limit is not believed.
#[test]
fn a_program_of_a_server_writes_the_clipboard_unless_switched_off() {
    case(
        "a_program_of_a_server_writes_the_clipboard_unless_switched_off",
        Some("AC-SEC-10"),
        "s-servers",
        "interact",
        || {
            for (setting, kept) in [
                ("", "from a program"),
                ("[terminal]\nclipboard_write = false\n", "mine"),
            ] {
                let mut app = App::start(&format!("{setting}{TWO}"));
                app.d.click("rail.env:ssh:b");
                app.welcome(1, 1000);
                let read = |app: &mut App| app.d.cx.update(|cx| cx.read_from_clipboard().and_then(|i| i.text()));
                let told = |app: &mut App, text: String| {
                    let event = json!({"seq": 1, "ev": "clipboard", "terminal": "t_00000001", "text": text});
                    let event = serde_json::from_value(event).expect("an event");
                    app.deliver(1, Item::Msg(DaemonMsg::Event(event)));
                };
                app.d
                    .cx
                    .update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("mine".into())));
                told(&mut app, "from a program".into());
                assert_eq!(read(&mut app).as_deref(), Some(kept), "{setting:?}");
                told(&mut app, "x".repeat((1 << 20) + 1));
                assert_eq!(read(&mut app).as_deref(), Some(kept), "over the limit");
                assert!(app.read(|root, _| root.notice().is_none()), "no notice");
            }
        },
    );
}

#[test]
fn servers_follow_a_file_edited_by_hand() {
    case(
        "servers_follow_a_file_edited_by_hand",
        None,
        "s-servers",
        "interact",
        || {
            let mut app = two_with_b_on_top();
            let starting = |id: &str| row(id, EnvState::Starting);
            // By hand: one wrong, one gone, one new.
            app.file
                .put("[servers.b]\ndestination = \"-x\"\n[servers.new]\ndestination = \"dev@new\"\n");
            app.run("config.reload");
            assert_eq!(app.rail(), [starting("native"), starting("ssh:new")]);
            assert_eq!(app.selected(), "native");
            let problem = app.read(|root, cx| root.config_problem(cx)).expect("a banner");
            assert!(
                problem.starts_with("config.toml, line 1: [servers.b] has a wrong destination"),
                "{problem}"
            );
            app.file
                .put("[environments]\nhidden = [\"ssh:new\"]\n[servers.new]\ndestination = \"dev@new\"\n");
            app.run("config.reload");
            assert_eq!(app.rail(), [starting("native")]);
            assert!(app.attempts.borrow().is_empty(), "a file edited by hand asks nothing");
        },
    );
}

/// AC-SSH-42: the question before a server goes, connected or not; then nothing of it is left here.
#[test]
fn a_server_is_removed_from_the_list() {
    case(
        "a_server_is_removed_from_the_list",
        None,
        "s-servers",
        "interact",
        || {
            let mut app = App::start(TWO);
            app.run("settings.open");
            app.d.click("settings.category:Environments");
            app.picture("settings");
            app.d.click("settings.server.remove:ssh:a");
            app.picture("remove-away");
            let shot = app.d.capture();
            assert!(
                !shot.has_id("dialog.option"),
                "nothing can be done there while it is away"
            );
            app.d.keys("escape");
            assert_eq!(app.rail().len(), 3);
            app.d.click("settings.server.remove:ssh:a");
            app.d.click("dialog.btn:action");
            assert_eq!(
                app.rail(),
                [row("native", EnvState::Starting), row("ssh:b", EnvState::Starting)]
            );
            assert_eq!(app.file.text(), &TWO[TWO.find("[servers.b]").expect("b")..]);

            app.d.click("rail.env:ssh:b");
            app.welcome(2, 1000);
            assert!(app.run("server.remove"));
            app.picture("remove-connected");
            assert!(app.d.capture().has_id("dialog.option"));
            app.d.click("dialog.btn:action");
            assert_eq!((app.rail().len(), app.selected().as_str()), (1, "native"));
            assert_eq!(app.file.text(), "");
            assert!(!app.run("server.remove"), "the shown environment is no server");
        },
    );
}

/// AC-SSH-73: an entry that leads to the core of another environment says which one, lists nothing and has no tick; this
/// computer's own core stays with it, whoever comes first.
#[test]
fn an_entry_for_a_core_that_is_there_leads_to_it() {
    case(
        "an_entry_for_a_core_that_is_there_leads_to_it",
        None,
        "s-servers",
        "interact",
        || {
            let mut app = App::start(TWO);
            let states = |app: &mut App| app.rail().into_iter().map(|(_, state)| state).collect::<Vec<_>>();
            app.welcome_of(1, 1000, 1);
            app.welcome_of(2, 1000, 1);
            use EnvState::{Connected, Starting, Stopped};
            assert_eq!(states(&mut app), [Starting, Connected, Stopped]);
            app.d.click("rail.env:ssh:b");
            let shot = app.d.capture();
            assert!(shot.has_id("term.banner:server_same"));
            app.picture("same-server");
            assert!(app.d.text_dump().has("Bee is the same server as a."));
            assert!(app.run("server.remove"));
            assert!(!app.d.capture().has_id("dialog.option"));
            app.d.keys("escape");

            // The first one turns out to be this computer.
            app.welcome_of(0, 1000, 1);
            assert_eq!(states(&mut app), [Connected, Stopped, Stopped]);
            app.d.click("rail.env:ssh:a");
            app.d.capture();
            assert!(app.d.text_dump().has("a is this computer."));
            app.picture("this-computer");
        },
    );
}

/// AC-RAIL-27: an environment dragged over another takes its place.
#[test]
fn ac_rail_27_environments_are_dragged() {
    use crate::splitter::{move_to, press, release};
    case(
        "ac_rail_27_environments_are_dragged",
        Some("AC-RAIL-27"),
        "s-servers",
        "interact",
        || {
            let mut app = App::start(TWO);
            let shot = app.d.capture();
            let center = |id: &str| {
                let b = shot.bounds_of(id);
                (b.x + b.w / 2.0, b.y + b.h / 2.0)
            };
            let (from, to) = (center("rail.env:ssh:b"), center("rail.env:native"));
            press(&mut app.d, from);
            move_to(&mut app.d, (from.0, from.1 - 10.0), true);
            move_to(&mut app.d, to, true);
            app.d.capture();
            app.picture("dragging");
            release(&mut app.d, to);
            app.d.capture();
            let ids: Vec<String> = app.rail().into_iter().map(|(id, _)| id).collect();
            assert_eq!(ids, ["ssh:b", "native", "ssh:a"]);
            assert_eq!(
                app.read(|root, _| root.ui_state().env_order.clone()),
                ["ssh:b", "native", "ssh:a"]
            );
        },
    );
}

/// AC-SSH-101: the text for another PC is only copied, and this one is prepared only by the click on it.
#[test]
fn a_windows_pc_is_prepared_from_the_dialog() {
    case(
        "a_windows_pc_is_prepared_from_the_dialog",
        None,
        "s-server-dialog",
        "interact",
        || {
            let mut app = App::start("");
            app.d.cx.update(|cx| set_test_native_os(cx, NativeOs::Linux));
            assert!(app.run("server.add"));
            assert!(
                !app.d.capture().has_id("server.setup:copy"),
                "Linux connects to no Windows PC yet"
            );
            app.d.keys("escape");
            app.d.cx.update(|cx| set_test_native_os(cx, NativeOs::Windows));
            assert!(app.run("server.add"));
            app.picture("dialog-windows");
            app.d.click("server.setup:copy");
            let copied = app
                .d
                .cx
                .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
            assert_eq!(copied.as_deref(), Some("the setup"));
            // What an administrator pastes next is not replaced by a program.
            app.welcome(0, 1000);
            let event = json!({"seq": 1, "ev": "clipboard", "terminal": "t_00000001", "text": "planted"});
            let event = serde_json::from_value(event).expect("an event");
            app.deliver(0, Item::Msg(DaemonMsg::Event(event)));
            let kept = app
                .d
                .cx
                .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
            assert_eq!(kept.as_deref(), Some("the setup"));
            let line = |app: &mut App| {
                app.read(|root, cx| {
                    root.server_dialog()
                        .map(|view| view.read(cx).dialog().line().to_owned())
                })
            };
            assert_eq!(line(&mut app).as_deref(), Some(SETUP_TOLD[0]));
            assert_eq!(SET_UP.with(std::cell::Cell::get), 0);
            app.picture("dialog-windows-copied");
            app.d.click("server.setup:here");
            assert_eq!(SET_UP.with(std::cell::Cell::get), 1);
            assert_eq!(line(&mut app).as_deref(), Some(SETUP_TOLD[2]));
        },
    );
}
