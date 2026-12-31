//! AC-STATE-26 (`s-config-reload`) on the app's `TrayApp`, with an in-memory `config.toml`: a window focus reloads
//! `config.toml` only when its mtime changed, `Reload config` reloads regardless; a reload applies `[keys]` (the
//! chord runs its action, the palette label follows) and `[environments] hidden` without a restart; an unparsable
//! file keeps the settings in force. One test per step, each within `limits.max_test_ms`.

use std::time::Instant;

use gpui::{AnyWindowHandle, Entity, HeadlessAppContext};
use zookeepr_app::ui::file_manager;
use zookeepr_app::ui::root::RootView;
use zookeepr_app::ui::tray::{self, TrayApp};
use zookeepr_app::ui::window::AppConfig;
use zookeepr_app::vm::close::{TrayCommand, TrayHost};
use zookeepr_app::vm::config::ConfigPaths;
use zookeepr_app::vm::conn_state::Phase;
use zookeepr_app::vm::palette::{Mode, Step};
use zookeepr_app::vm::rail::{Distro, EnvState};
use zookeepr_app::vm::ui_state::UiState;

use crate::conn::Home;
use crate::harness::{Backend, case, config::MemConfig, kill_pid, render::new_context, report::untimed};
use crate::state::{PATIENCE, POLL, WINDOW};

const KEYED: &str = "[keys]\n\"tab.new\" = \"Ctrl+Shift+Y\"\n";

fn tray_options(_: &UiState, _: &gpui::App) -> gpui::WindowOptions {
    gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
            gpui::point(gpui::px(0.0), gpui::px(0.0)),
            gpui::size(gpui::px(WINDOW.0), gpui::px(WINDOW.1)),
        ))),
        focus: false,
        show: false,
        ..Default::default()
    }
}

/// The connected app with an empty `config.toml` and two WSL distros. `cx` comes before `home`, so the app goes before
/// the home, which stops the core.
struct Tray {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    app: Entity<TrayApp>,
    root: Entity<RootView>,
    file: MemConfig,
    home: Home,
}

impl Drop for Tray {
    fn drop(&mut self) {
        let root = self.root.clone();
        for (_, pid) in self.cx.update(|cx| root.read(cx).bridge_pids()) {
            kill_pid(pid);
        }
    }
}

fn open() -> Tray {
    let home = untimed(Home::new);
    let file = MemConfig::default();
    file.put("");
    let distros = ["Ubuntu", "Arch"].map(|name| Distro {
        name: name.into(),
        state: EnvState::Stopped,
        guid: None,
    });
    let config = AppConfig::new(
        Box::new(file.clone()),
        ConfigPaths::new(&home.root.join("app-config"), &home.root.join("app-state")),
        distros.to_vec(),
    );
    let (mut cx, _) = new_context(Backend::NoGpu);
    cx.update(|cx| zookeepr_app::ui::text_input::bind_keys(cx).unwrap_or_else(|e| panic!("bind_keys: {e:?}")));
    let spec = home.spec();
    let app = cx.update(|cx| {
        TrayApp::start(
            cx,
            tray::Launch {
                // Tray-only first, so the core connects at once; Open then shows the window.
                background: true,
                host: TrayHost::Present,
                ui: UiState::default(),
                store: None,
                first_run: false,
                envs: vec![spec],
                options: tray_options,
                icon: None,
                desktop: file_manager::Desktop {
                    open: Box::new(|_| unreachable!("no case here opens a folder")),
                    find: std::sync::Arc::new(|_| Ok(None)),
                },
                config,
            },
        )
    });
    let root = cx.update(|cx| app.read(cx).root().clone());
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.on_tray(zookeepr_app::tray_sys::TrayEvent::Command(TrayCommand::Open), cx)
        })
    });
    let window = untimed(|| {
        let start = Instant::now();
        loop {
            cx.run_until_parked();
            if let Some(w) = cx.update(|cx| app.read(cx).window()) {
                return w;
            }
            assert!(start.elapsed() < PATIENCE, "the window never opened");
            std::thread::sleep(POLL);
        }
    });
    let mut tray = Tray {
        cx,
        window,
        app,
        root,
        file,
        home,
    };
    tray.wait("the core's welcome", |r| r.phase() == Some(Phase::Connected));
    let root = tray.root.clone();
    let core = tray.cx.update(|cx| root.read(cx).core_pid());
    tray.home.pids.extend(core);
    assert!(tray.arch(), "Arch is listed before a reload");
    tray
}

impl Tray {
    fn wait(&mut self, what: &str, done: impl Fn(&RootView) -> bool) {
        let (window, root) = (self.window, self.root.clone());
        let cx = &mut self.cx;
        untimed(|| {
            let start = Instant::now();
            loop {
                cx.run_until_parked();
                let _ = cx.update_window(window, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
                if cx.update(|cx| done(root.read(cx))) {
                    // not-a-skip: the awaited state is there
                    return;
                }
                let state = cx.update(|cx| {
                    let r = root.read(cx);
                    format!("phase {:?}, env {:?}", r.phase(), r.selected_env())
                });
                assert!(start.elapsed() < PATIENCE, "timed out waiting for {what}: {state}");
                std::thread::sleep(POLL);
            }
        });
    }

    fn keys(&mut self, keys: &'static str) {
        for key in keys.split_whitespace() {
            let stroke = gpui::Keystroke::parse(key).expect("keystroke");
            self.cx
                .update_window(self.window, |_, window, cx| window.dispatch_keystroke(stroke, cx))
                .expect("keys");
            self.cx.run_until_parked();
        }
    }

    fn focus(&mut self) {
        let app = self.app.clone();
        self.cx.update(|cx| app.update(cx, |app, cx| app.on_window_focus(cx)));
        self.cx.run_until_parked();
    }

    /// Runs the `Reload config` action.
    fn reload(&mut self) -> bool {
        let root = self.root.clone();
        let ran = self
            .cx
            .update_window(self.window, |_, window, cx| {
                root.update(cx, |r, cx| r.hand(cx).run_action("config.reload", window, cx))
            })
            .expect("window open");
        self.cx.run_until_parked();
        ran
    }

    fn arch(&mut self) -> bool {
        let root = self.root.clone();
        self.cx
            .update(|cx| root.read(cx).rail_envs(cx).iter().any(|e| e.id == "wsl:Arch"))
    }

    fn mode(&mut self) -> Option<Mode> {
        let root = self.root.clone();
        self.cx
            .update(|cx| root.read(cx).palette().map(|p| p.read(cx).palette().mode().clone()))
    }

    fn tab_new_chord(&mut self) -> Option<String> {
        let root = self.root.clone();
        self.cx.update(|cx| {
            let p = root.read(cx).palette()?.read(cx).palette().clone();
            p.items()
                .iter()
                .find(|i| i.id == "tab.new")?
                .chord
                .map(|c| c.to_string())
        })
    }
}

#[test]
fn ac_state_26_config_reloads_on_focus_and_by_action() {
    case(
        "ac_state_26_config_reloads_on_focus_and_by_action",
        Some("AC-STATE-26"),
        "s-config-reload",
        "interact, unit",
        || {
            let mut t = open();
            let start_reads = t.file.reads();

            // 1–2: the file changes, the window gains focus: both settings apply.
            t.file
                .put(&format!("{KEYED}\n[environments]\nhidden = [\"wsl:Arch\"]\n"));
            t.focus();
            assert_eq!(t.file.reads(), start_reads + 1, "one read on the changed file");
            assert!(!t.arch(), "hidden = [\"wsl:Arch\"] applied");
            // 3: the new chord reaches its action: `tab.new` without a project opens the add-project prompt (no
            // terminals outside projects).
            t.keys("ctrl-shift-y");
            assert_eq!(t.mode(), Some(Mode::Text(Step::AddProject)));
            t.keys("escape");
            // 4: focus with the file unchanged reads nothing.
            t.focus();
            assert_eq!(t.file.reads(), start_reads + 1, "an unchanged mtime reloads nothing");
        },
    );
}

#[test]
fn ac_state_26_the_reload_action_applies_the_file_without_a_focus() {
    case(
        "ac_state_26_the_reload_action_applies_the_file_without_a_focus",
        Some("AC-STATE-26"),
        "s-config-reload",
        "interact, unit",
        || {
            let mut t = open();
            t.file
                .put(&format!("{KEYED}\n[environments]\nhidden = [\"wsl:Arch\"]\n"));
            t.focus();
            assert!(!t.arch(), "hidden");
            // 5–6: `Reload config` reloads regardless of focus.
            t.file.put(&format!("{KEYED}\n[environments]\nhidden = []\n"));
            assert!(t.reload());
            assert!(t.arch(), "Arch is back");
            t.keys("ctrl-shift-p");
            assert_eq!(
                t.tab_new_chord().as_deref(),
                Some("Ctrl+Shift+Y"),
                "the palette label follows"
            );
            t.keys("escape");
        },
    );
}

#[test]
fn ac_state_26_an_unparsable_file_keeps_the_settings_in_force() {
    case(
        "ac_state_26_an_unparsable_file_keeps_the_settings_in_force",
        Some("AC-STATE-26"),
        "s-config-reload",
        "interact, unit",
        || {
            let mut t = open();
            t.file.put(KEYED);
            t.focus();
            t.file.put("[keys\n\"tab.new\" = ");
            t.reload();
            assert!(t.arch(), "still listed");
            t.keys("ctrl-shift-y");
            assert_eq!(t.mode(), Some(Mode::Text(Step::AddProject)), "the chord still works");
            t.keys("escape");
        },
    );
}
