//! Root wiring through a headless root with a scripted config: stopped distro notices, font and key reloads.

use super::*;
use zookeepr_app::vm::distro_list::DistroList;

/// A root in a headless window with `config` as the app's [`AppConfig`].
pub(super) fn open_root(scenario: &str, config: AppConfig) -> (Driver, Entity<RootView>) {
    open_root_on(Backend::selected(), scenario, config)
}

/// [`open_root`] drawn by `backend`.
pub(crate) fn open_root_on(backend: Backend, scenario: &str, config: AppConfig) -> (Driver, Entity<RootView>) {
    let (mut cx, missing) = new_context(backend);
    let notifies = Rc::new(Cell::new(0));
    let slot = Rc::new(RefCell::new(None));
    let built = slot.clone();
    let window = Driver::open_view(&mut cx, WINDOW, notifies.clone(), move |window, cx| {
        cx.set_global(config);
        let root = cx.new(|cx| {
            let mut root = RootView::new(UiState::default(), None, window, cx);
            root.show_layout(cx);
            root
        });
        *built.borrow_mut() = Some(root.clone());
        root
    });
    let root = slot.borrow_mut().take().expect("root view built");
    let fixture = Fixture {
        id: scenario.into(),
        available: "M1".into(),
        base: None,
        scene: "app-root".into(),
        size: Some([WINDOW.0, WINDOW.1]),
        scales: vec![1.0],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    let driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, WINDOW, missing, notifies);
    (driver, root)
}

pub(crate) fn config(fs: &MemConfig, distros: impl Into<DistroList>) -> AppConfig {
    AppConfig::new(
        Box::new(fs.clone()),
        ConfigPaths::new(Path::new("/cfg"), Path::new("/state")),
        distros,
    )
}

/// A `core connect` stand-in that never answers (the attempt stays `Starting`: the shell keeps its output open); with `marker`, it creates that
/// file first, so a test sees whether the app ever started it.
pub(crate) fn silent(label: &str, marker: Option<&Path>) -> Launch {
    #[cfg(unix)]
    let (program, args) = {
        let mut args = vec!["-c".into(), r#"[ -n "$0" ] && touch "$0"; cat >/dev/null; :"#.into()];
        args.push(marker.map_or_else(Default::default, |m| m.as_os_str().to_owned()));
        ("/bin/sh", args)
    };
    // `cmd /c` takes the rest of its line as one command; `more > nul` swallows stdin until EOF.
    #[cfg(windows)]
    let (program, args) = {
        let touch = marker
            .map(|m| format!("type nul > {} & ", m.display()))
            .unwrap_or_default();
        (
            "cmd",
            vec!["/d".into(), "/c".into(), format!("{touch}more > nul").into()],
        )
    };
    Launch {
        label: label.into(),
        program: program.into(),
        args,
        env: Vec::new(),
        clear_env: false,
        deploy: None,
        zookeepr: None,
    }
}

/// AC-RAIL-22, D37: a reload that shows a hidden distro again connects it when it runs now, whatever start found, and
/// never boots one that does not or cannot be asked;
/// hiding the one shown disconnects it and shows the native environment.
#[test]
fn ac_rail_22_a_reload_connects_an_unhidden_distro_and_drops_a_hidden_one() {
    case(
        "ac_rail_22_a_reload_connects_an_unhidden_distro_and_drops_a_hidden_one",
        Some("AC-RAIL-22"),
        "s-hidden-distro",
        "interact",
        || {
            let dir = crate::harness::test_home();
            let (ubuntu, arch) = (dir.join("ubuntu-started"), dir.join("arch-started"));
            let hide = "[environments]\nhidden = [\"wsl:ubuntu\", \"wsl:Arch\"]\n";
            let fs = MemConfig::default();
            fs.put(hide);
            let distro = |name: &str, state| Distro {
                name: name.into(),
                state,
                guid: None,
            };
            let distros = vec![distro("Ubuntu", EnvState::Connected), distro("Arch", EnvState::Stopped)];
            let mut config = config(&fs, distros);
            // What `wsl.exe -l --running -q` answers now, per distro; `None` is a failed query.
            let running = Arc::new(Mutex::new(HashMap::from([
                ("Ubuntu", Some(true)),
                ("Arch", Some(false)),
            ])));
            let answers = running.clone();
            config.set_distro_query(Arc::new(move || {
                let answers = answers.lock().expect("answers");
                let runs = answers.iter().filter(|(_, runs)| **runs != Some(false));
                runs.map(|(name, runs)| runs.map(|_| (*name).to_owned())).collect()
            }));
            let (u, a) = (ubuntu.clone(), arch.clone());
            config.set_distro_launch(Box::new(move |name| {
                silent(name, Some(if name == "Ubuntu" { &u } else { &a }))
            }));
            let envs = config.environments(silent("native", None));
            let (mut driver, root) = open_root("s-hidden-distro", config);
            driver
                .cx
                .update_window(driver.window, |_, window, cx| {
                    root.update(cx, |r, cx| r.connect(envs, Settings::default(), window, cx))
                })
                .expect("connect");
            driver.frame();
            let reload = |driver: &mut Driver, text: &str| {
                fs.put(text);
                assert!(run(driver, &root, "config.reload"));
                driver.frame();
            };
            let started = |driver: &mut Driver, marker: &Path| {
                let start = Instant::now();
                while !marker.exists() {
                    assert!(start.elapsed() < PATIENCE, "{} never started", marker.display());
                    std::thread::sleep(POLL);
                    driver.frame();
                }
            };

            let state = |driver: &mut Driver, id: &str| {
                driver
                    .cx
                    .update(|cx| root.read(cx).rail_envs(cx).into_iter().find(|e| e.id == id))
                    .map(|e| e.state)
            };

            reload(&mut driver, "");
            started(&mut driver, &ubuntu);
            assert!(!arch.exists(), "a stopped distro is not booted (D37)");
            assert_eq!(state(&mut driver, "wsl:Arch"), Some(EnvState::Stopped));

            driver.capture();
            driver.click("rail.env:wsl:Ubuntu");
            assert_eq!(
                selected_env(&mut driver, &root).map(|(id, _)| id).as_deref(),
                Some("wsl:Ubuntu")
            );
            reload(&mut driver, hide);
            assert_eq!(
                selected_env(&mut driver, &root).map(|(id, _)| id).as_deref(),
                Some("native")
            );

            // Terminated while hidden, or the query fails: what start found is not reused.
            for answer in [Some(false), None] {
                std::fs::remove_file(&ubuntu).ok();
                running.lock().expect("answers").insert("Ubuntu", answer);
                reload(&mut driver, "");
                assert_eq!(state(&mut driver, "wsl:Ubuntu"), Some(EnvState::Stopped), "{answer:?}");
                assert!(!ubuntu.exists(), "{answer:?} never boots");
                reload(&mut driver, hide);
            }

            // Arch was started outside the app while hidden.
            running
                .lock()
                .expect("answers")
                .extend([("Arch", Some(true)), ("Ubuntu", Some(false))]);
            reload(&mut driver, "");
            started(&mut driver, &arch);
            assert_eq!(state(&mut driver, "wsl:Arch"), Some(EnvState::Starting));
        },
    );
}

fn palette_titles(driver: &mut Driver, root: &Entity<RootView>) -> Vec<String> {
    driver.cx.update(|cx| {
        root.read(cx)
            .palette()
            .map(|view| {
                let p = view.read(cx).palette();
                p.results()
                    .iter()
                    .map(|r| p.items()[r.index].title.to_string())
                    .collect()
            })
            .unwrap_or_default()
    })
}

pub(super) fn selected_env(driver: &mut Driver, root: &Entity<RootView>) -> Option<(String, EnvState)> {
    driver.cx.update(|cx| {
        root.read(cx)
            .rail_envs(cx)
            .into_iter()
            .find(|e| e.selected)
            .map(|e| (e.id, e.state))
    })
}

/// AC-STATE-06, AC-STATE-07 and the chooser through the root: the palette lists the rail's environments (the
/// discovered distros); choosing the stopped Arch selects it without starting it and the panel shows its notice;
/// the notice's action asks first, and only the confirmation starts Arch's core, which shows `Starting Arch`.
#[test]
fn ac_state_06_07_stopped_distro_notice_through_the_root() {
    case(
        "ac_state_06_07_stopped_distro_notice_through_the_root",
        Some("AC-STATE-06"),
        "s-wsl-stopped",
        "interact",
        || {
            let dir = crate::harness::test_home();
            let marker: PathBuf = dir.join("arch-started");
            let fs = MemConfig::default();
            fs.put("");
            let distros = vec![
                Distro {
                    name: "Ubuntu".into(),
                    state: EnvState::Connected,
                    guid: None,
                },
                Distro {
                    name: "Arch".into(),
                    state: EnvState::Stopped,
                    guid: None,
                },
            ];
            let (mut driver, root) = open_root("s-wsl-stopped", config(&fs, distros));
            let envs = vec![
                EnvSpec {
                    id: "native".into(),
                    name: NativeOs::CURRENT.name().into(),
                    launch: Some(silent("native", None)),
                },
                EnvSpec {
                    id: "wsl:Arch".into(),
                    name: "Arch".into(),
                    launch: Some(silent("Arch", Some(&marker))),
                },
            ];
            driver
                .cx
                .update_window(driver.window, |_, window, cx| {
                    root.update(cx, |r, cx| r.connect(envs, Settings::default(), window, cx))
                })
                .unwrap_or_else(|e| panic!("connect: {e:#}"));
            driver.capture();

            driver.keys("ctrl-shift-p");
            driver.type_text("Environment");
            let native = format!("Environment: {}", NativeOs::CURRENT.name());
            assert_eq!(
                palette_titles(&mut driver, &root),
                [
                    native.as_str(),
                    "Environment: Ubuntu",
                    "Environment: Arch",
                    "Edit environment…",
                    "Move environment down",
                    "Edit environment variables…"
                ]
            );
            driver.keys("escape");
            driver.keys("ctrl-shift-p");
            driver.type_text("Environment: Arch");
            driver.keys("enter");
            assert_eq!(
                selected_env(&mut driver, &root),
                Some(("wsl:Arch".into(), EnvState::Stopped))
            );
            let shot = driver.capture();
            assert!(shot.has_id("panel.notice:stopped") && shot.has_id("term.banner:distro_stopped"));
            assert!(!shot.has_id("panel.notice.action:stopped"), "the start is there once");
            assert!(!marker.exists(), "selecting a stopped distro never starts it");

            driver.click("term.banner.action:Start Arch");
            assert!(
                driver.cx.update(|cx| root.read(cx).palette().is_none()),
                "the click is the user's word"
            );
            let start = Instant::now();
            while !marker.exists() {
                assert!(start.elapsed() < PATIENCE, "the start never connected Arch");
                std::thread::sleep(POLL);
            }
            assert_eq!(driver.cx.update(|cx| root.read(cx).phase()), Some(Phase::Starting));
            assert_eq!(
                selected_env(&mut driver, &root),
                Some(("wsl:Arch".into(), EnvState::Starting))
            );
            let shot = driver.capture();
            assert!(shot.has_id("panel.notice:starting") && shot.has_id("panel.notice.line:starting"));
            assert!(!shot.has_id("panel.notice.action:starting") && !shot.has_id("panel.notice:stopped"));
            assert!(shot.has_id("term.banner:distro_starting") && !shot.has_id("term.banner:distro_stopped"));
            let _ = std::fs::remove_dir_all(&dir);
        },
    );
}

/// `Ctrl+Shift+<key>`.
fn chord(key: &str) -> Chord {
    let key = Key::parse(key).expect("key");
    Chord {
        ctrl: true,
        shift: true,
        alt: false,
        key,
    }
}

fn chord_of(driver: &mut Driver, root: &Entity<RootView>, title: &str) -> Option<Option<Chord>> {
    driver.cx.update(|cx| {
        let view = root.read(cx).palette()?;
        let p = view.read(cx).palette();
        p.items().iter().find(|i| i.title == title).map(|i| i.chord)
    })
}

fn panel_visible(driver: &mut Driver, root: &Entity<RootView>) -> bool {
    driver.cx.update(|cx| root.read(cx).ui_state().panel.visible)
}

/// AC-TYPE-10, AC-STATE-26 through the root: `[terminal] font_size` and `line_height` set the terminal cell at
/// start (8 × 17 at the defaults) and a reload applies new values without a restart (`s-line-height`: 1.2 → 20 px).
#[test]
fn ac_type_10_terminal_font_follows_config_and_reload() {
    case(
        "ac_type_10_terminal_font_follows_config_and_reload",
        Some("AC-TYPE-10"),
        "s-line-height",
        "interact",
        || {
            let fs = MemConfig::default();
            fs.put("");
            let (mut driver, root) = open_root("s-line-height", config(&fs, Vec::new()));
            let cell = |driver: &mut Driver| driver.cx.update(|cx| root.read(cx).terminal_cell());
            assert_eq!(cell(&mut driver), Some((8, 17)));
            fs.put("[terminal]\nline_height = 1.2\n");
            assert!(run(&mut driver, &root, "config.reload"));
            assert_eq!(cell(&mut driver), Some((8, 20)));
            fs.put("[terminal]\nfont_size = 16\nline_height = 9.0\n");
            assert!(run(&mut driver, &root, "config.reload"));
            assert_eq!(
                cell(&mut driver),
                Some((10, 42)),
                "16 px: 21 px natural, × 2.0 (clamped)"
            );
            fs.put("[terminal]\nline_height = nan\n");
            assert!(run(&mut driver, &root, "config.reload"));
            assert_eq!(
                cell(&mut driver),
                Some((8, 34)),
                "a wrong value alone keeps the one before; the size is the default again"
            );
        },
    );
}

/// AC-PAL-07, AC-STATE-26 through the root: `[keys]` binds `sidebar.toggle` to `Ctrl+Shift+Y` and unbinds
/// `worktree.next`; the palette shows that, the chord runs the action, and `config.reload` applies a new binding.
#[test]
fn ac_pal_07_keys_bind_and_reload_through_the_root() {
    case(
        "ac_pal_07_keys_bind_and_reload_through_the_root",
        Some("AC-PAL-07"),
        "s-palette-empty",
        "interact",
        || {
            let fs = MemConfig::default();
            fs.put("[keys]\n\"sidebar.toggle\" = \"Ctrl+Shift+Y\"\n\"worktree.next\" = \"none\"\n");
            let (mut driver, root) = open_root("s-palette-empty", config(&fs, Vec::new()));
            driver.keys("ctrl-shift-p");
            assert_eq!(chord_of(&mut driver, &root, "Hide panel"), Some(Some(chord("y"))));
            assert_eq!(chord_of(&mut driver, &root, "Next worktree"), Some(None));
            driver.keys("escape");
            let shown = panel_visible(&mut driver, &root);
            driver.keys("ctrl-shift-y");
            assert_eq!(
                panel_visible(&mut driver, &root),
                !shown,
                "the bound chord runs the action"
            );

            fs.put("[keys]\n\"sidebar.toggle\" = \"Ctrl+Shift+U\"\n");
            assert!(run(&mut driver, &root, "config.reload"));
            driver.keys("ctrl-shift-y");
            assert_eq!(panel_visible(&mut driver, &root), !shown, "the old chord is gone");
            driver.keys("ctrl-shift-u");
            assert_eq!(panel_visible(&mut driver, &root), shown, "the reloaded chord runs it");
            driver.keys("ctrl-shift-p");
            assert_eq!(chord_of(&mut driver, &root, "Hide panel"), Some(Some(chord("u"))));
            assert!(
                chord_of(&mut driver, &root, "Next worktree").is_some_and(|c| c.is_some()),
                "default again"
            );
        },
    );
}
