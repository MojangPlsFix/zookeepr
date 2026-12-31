//! The app over a scripted `config.toml` with servers and distros, whose connections do nothing until the test speaks for the
//! other end.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::Entity;
use serde_json::json;
use zookeepr_app::conn::{Item, Launch};
use zookeepr_app::ui::root::RootView;
use zookeepr_app::vm::conn_state::Banner;
use zookeepr_app::vm::distro_list::DistroList;
use zookeepr_app::vm::rail::{Distro, EnvState};
use zookeepr_app::vm::server::{End, Server};
use zookeepr_app::windows_setup::Setup;
use zookeepr_app::wsl_deploy::Deploy;
use zookeepr_proto::msg::{DaemonMsg, Settings};

use crate::harness::{Backend, config::MemConfig, render::Driver};
use crate::root_wiring::through_root::{config, open_root_on, silent};

std::thread_local! {
    /// How often this computer would have been prepared as a server.
    pub(super) static SET_UP: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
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
    /// The distros that `wsl.exe -l --running -q` would name, and how often it was asked.
    pub(crate) running: Arc<Mutex<Vec<String>>>,
    pub(crate) asked: Arc<AtomicUsize>,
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
    #[cfg(unix)]
    crate::harness::script(&program, &text);
    #[cfg(windows)]
    std::fs::write(&program, text).expect("the stand-in");
    Launch {
        program,
        args: Vec::new(),
        ..silent("native", None)
    }
}

/// The launch of a distro through a stand-in for `wsl.exe` in `dir` that is called and never answers.
fn quiet_wsl(dir: &Path, name: &str) -> Launch {
    let block = crate::harness::test_bin("zk-test-block");
    #[cfg(unix)]
    let (program, prefix) = ("/bin/sh", vec!["-c".into(), r#"exec "$0""#.into(), block.into()]);
    #[cfg(windows)]
    let (program, prefix) = {
        let script = dir.join("wsl.cmd");
        std::fs::write(&script, format!("@\"{}\"\r\n", block.display())).expect("the stand-in");
        (
            "cmd",
            vec!["/d".into(), "/c".into(), "call".into(), script.into_os_string()],
        )
    };
    let bundle = dir.join("bundle");
    std::fs::write(&bundle, "core").expect("what would be deployed");
    Launch::wsl(Deploy {
        label: name.into(),
        program: program.into(),
        prefix,
        bundle,
        root: ".local/share/zookeepr".into(),
        isolated: false,
    })
}

impl App {
    pub(crate) fn start(text: &str) -> App {
        App::start_with(text, Vec::new())
    }

    /// A list of distros: they are added. A [`DistroList`] says itself which are.
    pub(crate) fn start_with(text: &str, distros: impl Into<DistroList>) -> App {
        App::launching(text, distros, |server| silent(server.destination.as_str(), None))
    }

    /// Servers are connected with what `launch` makes for them.
    pub(crate) fn launching(
        text: &str,
        distros: impl Into<DistroList>,
        launch: impl Fn(&Server) -> Launch + 'static,
    ) -> App {
        let backend = match std::env::var_os(PICTURES) {
            Some(_) => Backend::selected(),
            None => Backend::NoGpu,
        };
        App::open(backend, text, distros.into(), launch)
    }

    /// Drawn by `backend`, for a test that reads its pixels.
    pub(crate) fn drawn(backend: Backend, text: &str, distros: Vec<Distro>) -> App {
        App::open(backend, text, distros.into(), |server| {
            silent(server.destination.as_str(), None)
        })
    }

    fn open(backend: Backend, text: &str, distros: DistroList, launch: impl Fn(&Server) -> Launch + 'static) -> App {
        let file = MemConfig::new(text);
        let up = distros.distros().iter().chain(distros.offered());
        let up = up.filter(|d| d.state == EnvState::Connected);
        let running = Arc::new(Mutex::new(up.map(|d| d.name.clone()).collect::<Vec<_>>()));
        let asked = Arc::new(AtomicUsize::new(0));
        let home = crate::harness::test_home();
        let mut app_config = config(&file, distros);
        let (answer, count) = (running.clone(), asked.clone());
        app_config.set_distro_query(Arc::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
            Some(answer.lock().expect("the running distros").clone())
        }));
        let dir = home.clone();
        app_config.set_distro_launch(Box::new(move |name| quiet_wsl(&dir, name)));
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
        let native = zookeepr(&home);
        let mut envs = app_config.environments(native);
        for env in &mut envs {
            // Never through the real `wsl.exe`.
            if let Some(name) = env.id.strip_prefix("wsl:") {
                env.launch = Some(quiet_wsl(&home, name));
            }
        }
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
            running,
            asked,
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
    pub(super) fn welcome_of(&mut self, env: usize, uid: u32, core: usize) {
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
            root.update(cx, |r, cx| r.hand(cx).run_action(action, window, cx))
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
