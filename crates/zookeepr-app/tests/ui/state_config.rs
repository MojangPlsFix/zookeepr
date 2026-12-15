//! AC-STATE-26 (`s-config-reload`) on the app's `TrayApp`, with an in-memory `config.toml`.

use std::rc::Rc;
use std::time::{Duration, Instant};

use zookeepr_app::ui::root::RootView;
use zookeepr_app::vm::conn_state::Phase;
use zookeepr_app::vm::ui_state::UiState;

use crate::conn::Home;
use crate::harness::{Backend, case, kill_pid, render::new_context, report::untimed};
use crate::state::{PATIENCE, POLL, WINDOW};

/// `config.toml` in memory: each write bumps its mtime; reads are counted.
#[derive(Clone, Default)]
struct MemConfig(Rc<std::cell::RefCell<(u64, String, usize)>>);

impl MemConfig {
    fn put(&self, text: &str) {
        let mut file = self.0.borrow_mut();
        file.0 += 1;
        file.1 = text.to_owned();
    }

    fn reads(&self) -> usize {
        self.0.borrow().2
    }
}

impl zookeepr_app::vm::config::ConfigFs for MemConfig {
    fn mtime(&self, _: &std::path::Path) -> std::io::Result<zookeepr_app::vm::config::Stamp> {
        Ok(Some(
            std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(self.0.borrow().0),
        ))
    }

    fn read(&self, _: &std::path::Path) -> std::io::Result<Option<String>> {
        let mut file = self.0.borrow_mut();
        file.2 += 1;
        Ok(Some(file.1.clone()))
    }

    fn create_new(&self, _: &std::path::Path, _: &str) -> std::io::Result<()> {
        Err(std::io::ErrorKind::AlreadyExists.into())
    }
}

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

/// AC-STATE-26 (`s-config-reload`): a window focus reloads `config.toml` only when its mtime changed, `Reload
/// config` reloads regardless; a reload applies `[keys]` (the chord runs its action, the palette label follows)
/// and `[environments] hidden` without a restart; an unparsable file keeps the settings in force.
#[test]
fn ac_state_26_config_reloads_on_focus_and_by_action() {
    use zookeepr_app::ui::tray::{self, TrayApp};
    use zookeepr_app::ui::window::AppConfig;
    use zookeepr_app::vm::close::TrayHost;
    use zookeepr_app::vm::config::ConfigPaths;
    use zookeepr_app::vm::palette::Mode;
    use zookeepr_app::vm::rail::{Distro, EnvState};

    case(
        "ac_state_26_config_reloads_on_focus_and_by_action",
        Some("AC-STATE-26"),
        "s-config-reload",
        "interact, unit",
        || {
            let mut home = untimed(Home::new);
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
                        config,
                    },
                )
            });
            let root = cx.update(|cx| app.read(cx).root().clone());
            cx.update(|cx| {
                app.update(cx, |app, cx| {
                    app.on_tray(
                        zookeepr_app::tray_sys::TrayEvent::Command(zookeepr_app::vm::close::TrayCommand::Open),
                        cx,
                    )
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
            let wait = |cx: &mut gpui::HeadlessAppContext, what: &str, done: &dyn Fn(&RootView, &gpui::App) -> bool| {
                untimed(|| {
                    let start = Instant::now();
                    loop {
                        cx.run_until_parked();
                        let _ = cx.update_window(window, |_, window, cx| {
                            window.refresh();
                            window.draw(cx).clear(cx);
                        });
                        if cx.update(|cx| done(root.read(cx), cx)) {
                            return;
                        }
                        let state = cx.update(|cx| {
                            let r = root.read(cx);
                            format!("phase {:?}, env {:?}", r.phase(), r.selected_env())
                        });
                        assert!(start.elapsed() < PATIENCE, "timed out waiting for {what}: {state}");
                        std::thread::sleep(POLL);
                    }
                })
            };
            wait(&mut cx, "the core's welcome", &|r, _| {
                r.phase() == Some(Phase::Connected)
            });
            home.pids.extend(cx.update(|cx| root.read(cx).core_pid()));
            let keys = |cx: &mut gpui::HeadlessAppContext, keys: &'static str| {
                for key in keys.split_whitespace() {
                    let stroke = gpui::Keystroke::parse(key).expect("keystroke");
                    cx.update_window(window, |_, window, cx| window.dispatch_keystroke(stroke, cx))
                        .expect("keys");
                    cx.run_until_parked();
                }
            };
            let focus = |cx: &mut gpui::HeadlessAppContext| {
                cx.update(|cx| app.update(cx, |app, cx| app.on_window_focus(cx)));
                cx.run_until_parked();
            };
            let arch = |cx: &mut gpui::HeadlessAppContext| {
                cx.update(|cx| root.read(cx).rail_envs(cx).iter().any(|e| e.id == "wsl:Arch"))
            };
            let mode = |cx: &mut gpui::HeadlessAppContext| {
                cx.update(|cx| root.read(cx).palette().map(|p| p.read(cx).palette().mode().clone()))
            };
            let tab_new_chord = |cx: &mut gpui::HeadlessAppContext| {
                cx.update(|cx| {
                    let p = root.read(cx).palette()?.read(cx).palette().clone();
                    p.items()
                        .iter()
                        .find(|i| i.id == "tab.new")?
                        .chord
                        .map(|c| c.to_string())
                })
            };
            assert!(arch(&mut cx), "Arch is listed before the reload");
            let start_reads = file.reads();

            // 1–2: the file changes, the window gains focus: both settings apply.
            let keyed = "[keys]\n\"tab.new\" = \"Ctrl+Shift+Y\"\n";
            file.put(&format!("{keyed}\n[environments]\nhidden = [\"wsl:Arch\"]\n"));
            focus(&mut cx);
            assert_eq!(file.reads(), start_reads + 1, "one read on the changed file");
            assert!(!arch(&mut cx), "hidden = [\"wsl:Arch\"] applied");
            // 3: the new chord reaches its action (the new-tab chooser).
            // `tab.new` opens the new-tab chooser, or with only a shell on PATH the shell tab itself.
            let tabs = |cx: &mut gpui::HeadlessAppContext| cx.update(|cx| root.read(cx).tab_ids(cx).len());
            let before = tabs(&mut cx);
            keys(&mut cx, "ctrl-shift-y");
            if !matches!(mode(&mut cx), Some(Mode::NewTab)) {
                wait(&mut cx, "the new tab", &|r, cx| r.tab_ids(cx).len() > before);
            }
            keys(&mut cx, "escape");
            // 4: focus with the file unchanged reads nothing.
            focus(&mut cx);
            assert_eq!(file.reads(), start_reads + 1, "an unchanged mtime reloads nothing");
            // 5–6: `Reload config` reloads regardless of focus.
            file.put(&format!("{keyed}\n[environments]\nhidden = []\n"));
            let ran = cx
                .update_window(window, |_, window, cx| {
                    root.update(cx, |r, cx| r.run_action("config.reload", window, cx))
                })
                .expect("window open");
            assert!(ran);
            cx.run_until_parked();
            assert!(arch(&mut cx), "Arch is back");
            keys(&mut cx, "ctrl-shift-p");
            assert_eq!(
                tab_new_chord(&mut cx).as_deref(),
                Some("Ctrl+Shift+Y"),
                "the palette label follows"
            );
            keys(&mut cx, "escape");
            // An unparsable file keeps the previous settings in force.
            file.put("[keys\n\"tab.new\" = ");
            let _ = cx.update_window(window, |_, window, cx| {
                root.update(cx, |r, cx| r.run_action("config.reload", window, cx))
            });
            cx.run_until_parked();
            assert!(arch(&mut cx), "still listed");
            let before = tabs(&mut cx);
            keys(&mut cx, "ctrl-shift-y");
            if !matches!(mode(&mut cx), Some(Mode::NewTab)) {
                wait(&mut cx, "the chord still works", &|r, cx| r.tab_ids(cx).len() > before);
            }
            keys(&mut cx, "escape");
            for (_, pid) in cx.update(|cx| root.read(cx).bridge_pids()) {
                kill_pid(pid);
            }
            for pid in &home.pids {
                kill_pid(*pid);
            }
        },
    );
}
