//! Distros installed and unregistered while the app runs (AC-RAIL-23): registry readings through the
//! root, with connect stand-ins that never answer.

use zookeepr_app::vm::distro_list::DistroList;
use zookeepr_app::wsl_deploy::Deploy;

use super::through_root::{open_root, selected_env, silent};
use super::*;

/// AC-RAIL-23: a distro still in its first-run setup when the app starts is not connected although it runs, and neither
/// is it when asked to start it, which says why; it connects once the setup ends.
#[test]
fn ac_rail_23_a_distro_being_set_up_waits_at_the_start_too() {
    case(
        "ac_rail_23_a_distro_being_set_up_waits_at_the_start_too",
        Some("AC-RAIL-23"),
        "s-wsl-stopped",
        "interact",
        || {
            let dir = crate::harness::test_home();
            let marker = dir.join("new-started");
            let new = Distro {
                name: "New".into(),
                state: EnvState::Connected,
                guid: Some("{n}".into()),
            };
            let mut config = AppConfig::new(
                Box::new(MemConfig::new("")),
                ConfigPaths::new(Path::new("/cfg"), Path::new("/state")),
                DistroList::new(vec![new], vec!["New".into()]),
            );
            config.set_distro_query(Arc::new(|| Some(vec!["New".into()])));
            let spec = |id: &str, name: &str, marker| EnvSpec {
                id: id.into(),
                name: name.into(),
                launch: Some(silent(name, marker)),
            };
            let envs = vec![spec("native", "native", None), spec("wsl:New", "New", Some(&marker))];
            let (mut driver, root) = open_root("s-wsl-stopped", config);
            driver
                .cx
                .update_window(driver.window, |_, window, cx| {
                    root.update(cx, |r, cx| r.connect(envs, Settings::default(), window, cx))
                })
                .expect("connect");
            let linked = |driver: &mut Driver| {
                let pids = driver.cx.update(|cx| root.read(cx).bridge_pids());
                pids.iter().any(|(env, _)| env == "wsl:New")
            };
            driver.capture();
            assert!(!linked(&mut driver), "connected at the start");

            driver.click("rail.env:wsl:New");
            driver.capture();
            driver.click("term.banner.action:Start New");
            driver.capture();
            let stopped = Some(("wsl:New".to_owned(), EnvState::Stopped));
            assert_eq!(selected_env(&mut driver, &root), stopped);
            assert!(!linked(&mut driver), "connected when asked to start");
            let notice = driver
                .cx
                .update(|cx| root.read(cx).notice().map(|n| n.text.clone()))
                .expect("why nothing started");
            assert!(notice.contains("New is still being set up"), "{notice}");

            let ended = Registered {
                name: "New".into(),
                guid: "{n}".into(),
                setting_up: false,
            };
            driver
                .cx
                .update(|cx| root.update(cx, |r, cx| r.distros_registered(vec![ended], cx)));
            let start = Instant::now();
            while !marker.exists() {
                assert!(start.elapsed() < PATIENCE, "never connected");
                std::thread::sleep(POLL);
                driver.cx.run_until_parked();
            }
            let _ = std::fs::remove_dir_all(&dir);
        },
    );
}

/// AC-RAIL-23 through the root: a distro registered while the app runs joins the rail and connects only if
/// it runs, never when hidden and not while it is being set up; an unregistered one leaves it, running or stopped,
/// selected or not, without reconnecting; a name registered again is a new distro; all of it with the window closed
/// too.
#[test]
fn ac_rail_23_distros_join_and_leave_while_the_app_runs() {
    case(
        "ac_rail_23_distros_join_and_leave_while_the_app_runs",
        Some("AC-RAIL-23"),
        "s-wsl-stopped",
        "interact",
        || {
            let dir = crate::harness::test_home();
            let marker = |name: &str| dir.join(format!("{name}-started"));
            let fs = MemConfig::default();
            fs.put("[environments]\nhidden = [\"wsl:Hidden\"]\n");
            let ubuntu = Distro {
                name: "Ubuntu".into(),
                state: EnvState::Connected,
                guid: Some("{u}".into()),
            };
            let mut config = config(&fs, vec![ubuntu]);
            // Which distros are stopped; every query is counted.
            let stopped = Arc::new(Mutex::new(vec!["Arch".to_owned()]));
            let asked = Arc::new(Mutex::new(0));
            let (answers, log) = (stopped.clone(), asked.clone());
            config.set_distro_query(Arc::new(move || {
                *log.lock().expect("log") += 1;
                let mut running: Vec<String> = ["Ubuntu", "Debian", "Arch", "Hidden", "New", "Extra"]
                    .map(str::to_owned)
                    .into();
                running.retain(|name| !answers.lock().expect("answers").contains(name));
                Some(running)
            }));
            let home = dir.clone();
            config.set_distro_launch(Box::new(move |name| {
                silent(name, Some(&home.join(format!("{name}-started"))))
            }));
            let envs = vec![
                EnvSpec {
                    id: "native".into(),
                    name: NativeOs::CURRENT.name().into(),
                    launch: Some(silent("native", None)),
                },
                EnvSpec {
                    id: "wsl:Ubuntu".into(),
                    name: "Ubuntu".into(),
                    launch: Some(silent("Ubuntu", None)),
                },
            ];
            let (mut driver, root) = open_root("s-wsl-stopped", config);
            driver
                .cx
                .update_window(driver.window, |_, window, cx| {
                    root.update(cx, |r, cx| r.connect(envs, Settings::default(), window, cx))
                })
                .expect("connect");
            driver.capture();

            let read = |driver: &mut Driver, distros: &[(&str, &str, bool)]| {
                let now = distros
                    .iter()
                    .map(|&(name, guid, setting_up)| Registered {
                        name: name.into(),
                        guid: guid.into(),
                        setting_up,
                    })
                    .collect();
                driver
                    .cx
                    .update(|cx| root.update(cx, |r, cx| r.distros_registered(now, cx)));
                driver.cx.run_until_parked();
            };
            let started = |driver: &mut Driver, marker: &Path| {
                let start = Instant::now();
                while !marker.exists() {
                    assert!(start.elapsed() < PATIENCE, "{} never started", marker.display());
                    std::thread::sleep(POLL);
                    driver.cx.run_until_parked();
                }
            };
            let rail = |driver: &mut Driver| -> Vec<(String, EnvState)> {
                driver
                    .cx
                    .update(|cx| root.read(cx).rail_envs(cx))
                    .into_iter()
                    .filter(|e| e.id != "native")
                    .map(|e| (e.id, e.state))
                    .collect()
            };
            let linked = |driver: &mut Driver, id: &str| {
                driver
                    .cx
                    .update(|cx| root.read(cx).bridge_pids())
                    .iter()
                    .any(|(env, _)| env == id)
            };
            let selected = |driver: &mut Driver| selected_env(driver, &root).map(|(id, _)| id);
            let env = |id: &str, state| (format!("wsl:{id}"), state);
            let (u, d, a, h) = (
                ("Ubuntu", "{u}", false),
                ("Debian", "{d}", false),
                ("Arch", "{a}", false),
                ("Hidden", "{h}", false),
            );

            // Registered while running: connected; while stopped: listed, not booted; hidden: neither.
            read(&mut driver, &[u, d, a, h]);
            started(&mut driver, &marker("Debian"));
            assert_eq!(
                rail(&mut driver),
                [
                    env("Ubuntu", EnvState::Starting),
                    env("Debian", EnvState::Starting),
                    env("Arch", EnvState::Stopped),
                ]
            );
            assert_eq!(*asked.lock().expect("asked"), 2, "nobody asks for the hidden one");
            assert!(!marker("Arch").exists() && !marker("Hidden").exists());

            // Unregistered while selected and connected: the native one is shown, and nothing reconnects.
            driver.capture();
            driver.click("rail.env:wsl:Debian");
            assert_eq!(selected(&mut driver).as_deref(), Some("wsl:Debian"));
            std::fs::remove_file(marker("Debian")).expect("marker");
            read(&mut driver, &[u, a, h]);
            assert_eq!(selected(&mut driver).as_deref(), Some("native"));
            assert!(!linked(&mut driver, "wsl:Debian"));
            driver.advance(Duration::from_secs(120));
            assert!(!linked(&mut driver, "wsl:Debian") && !marker("Debian").exists());

            // Unregistered while stopped.
            read(&mut driver, &[u, h]);
            assert_eq!(rail(&mut driver), [env("Ubuntu", EnvState::Starting)]);

            // The same name with another GUID: the old link ends and the new distro is asked like any other.
            driver.capture();
            driver.click("rail.env:wsl:Ubuntu");
            stopped.lock().expect("answers").push("Ubuntu".into());
            let u = ("Ubuntu", "{u2}", false);
            read(&mut driver, &[u, h]);
            assert_eq!(rail(&mut driver), [env("Ubuntu", EnvState::Stopped)]);
            assert_eq!(selected(&mut driver).as_deref(), Some("native"));
            assert!(!linked(&mut driver, "wsl:Ubuntu"));

            // In its first-run setup it is not asked; once that ends it is, and connects.
            *asked.lock().expect("asked") = 0;
            read(&mut driver, &[u, ("New", "{n}", true), h]);
            assert_eq!(rail(&mut driver)[1], env("New", EnvState::Stopped));
            assert!(*asked.lock().expect("asked") == 0 && !marker("New").exists());
            let new = ("New", "{n}", false);
            read(&mut driver, &[u, new, h]);
            started(&mut driver, &marker("New"));
            assert_eq!(*asked.lock().expect("asked"), 1);

            // With the window closed to the tray.
            driver.capture();
            driver.click("rail.env:wsl:New");
            driver.cx.update(|cx| root.update(cx, |r, cx| r.detach_window(cx)));
            read(&mut driver, &[u, ("Extra", "{e}", false), h]);
            assert_eq!(selected(&mut driver).as_deref(), Some("native"));
            started(&mut driver, &marker("Extra"));
            assert_eq!(
                rail(&mut driver),
                [env("Ubuntu", EnvState::Stopped), env("Extra", EnvState::Starting)]
            );
            assert!(!linked(&mut driver, "wsl:New"));
            let _ = std::fs::remove_dir_all(&dir);
        },
    );
}

/// Ubuntu's launch with a stand-in for `wsl.exe` in `dir`: every call adds a line to `dir/calls` and fails, so the link is
/// lost. The real one boots the distro with each call.
fn failing_wsl(dir: &Path) -> Launch {
    #[cfg(unix)]
    let (program, prefix) = {
        let call = format!("echo call >> '{}'; exit 1", dir.join("calls").display());
        ("/bin/sh", ["-c".into(), call.into()])
    };
    #[cfg(windows)]
    let (program, prefix) = {
        let script = dir.join("wsl.cmd");
        std::fs::write(&script, "@echo call>>\"%~dp0calls\"\r\n@exit /b 1\r\n").expect("the stand-in");
        (
            "cmd",
            ["/d".into(), "/c".into(), "call".into(), script.into_os_string()],
        )
    };
    let bundle = dir.join("bundle");
    std::fs::write(&bundle, "core").expect("what would be deployed");
    Launch::wsl(Deploy {
        label: "Ubuntu".into(),
        program: program.into(),
        prefix: prefix.into(),
        bundle,
        root: ".local/share/zookeepr".into(),
        isolated: false,
    })
}

/// Ubuntu's link ends, with the window or (`tray`) without one. While the distro runs it is connected again. Once it does
/// not, it is drawn stopped and `wsl.exe` is not called again, also when it is started outside the app, before the user is
/// back; `Start Ubuntu` connects it.
fn ubuntu_is_lost(tray: bool) {
    let dir = crate::harness::test_home();
    let calls = || std::fs::read_to_string(dir.join("calls")).map_or(0, |text| text.lines().count());
    let running = Arc::new(Mutex::new(true));
    let answer = running.clone();
    let ubuntu = Distro {
        name: "Ubuntu".into(),
        state: EnvState::Connected,
        guid: None,
    };
    let mut config = super::through_root::config(&MemConfig::default(), vec![ubuntu]);
    config.set_distro_query(Arc::new(move || {
        let runs = *answer.lock().expect("answer");
        Some(runs.then(|| "Ubuntu".to_owned()).into_iter().collect())
    }));
    let env = |id: &str, name: &str, launch| EnvSpec {
        id: id.into(),
        name: name.into(),
        launch: Some(launch),
    };
    let envs = vec![
        env("native", "native", silent("native", None)),
        env("wsl:Ubuntu", "Ubuntu", failing_wsl(&dir)),
    ];
    let (mut driver, root) = open_root("s-wsl-stopped", config);
    let in_window =
        |driver: &mut Driver, act: &mut dyn FnMut(&mut RootView, &mut gpui::Window, &mut gpui::Context<RootView>)| {
            driver
                .cx
                .update_window(driver.window, |_, window, cx| {
                    root.update(cx, |r, cx| act(r, window, cx))
                })
                .expect("window");
        };
    let mut envs = Some(envs);
    in_window(&mut driver, &mut |r, window, cx| {
        r.connect(envs.take().expect("once"), Settings::default(), window, cx)
    });
    // Nothing of the lost link was handled yet.
    if tray {
        driver.cx.update(|cx| root.update(cx, |r, cx| r.detach_window(cx)));
    }
    let pass = |driver: &mut Driver, seconds| {
        std::thread::sleep(POLL);
        driver.cx.advance_clock(Duration::from_secs(seconds));
        driver.cx.run_until_parked();
    };
    let state = |driver: &mut Driver| {
        let envs = driver.cx.update(|cx| root.read(cx).rail_envs(cx));
        envs.into_iter().find(|e| e.id == "wsl:Ubuntu").map(|e| e.state)
    };
    let start = Instant::now();
    while calls() < 3 {
        assert!(start.elapsed() < PATIENCE, "a running distro is connected again");
        pass(&mut driver, 1);
    }

    *running.lock().expect("answer") = false;
    let start = Instant::now();
    while state(&mut driver) != Some(EnvState::Stopped) {
        assert!(start.elapsed() < PATIENCE, "still connecting after {} calls", calls());
        pass(&mut driver, 1);
    }
    let stopped = calls();
    for started_outside in [true, false] {
        *running.lock().expect("answer") = started_outside;
        for _ in 0..3 {
            pass(&mut driver, 60);
        }
        assert_eq!(
            (calls(), state(&mut driver)),
            (stopped, Some(EnvState::Stopped)),
            "{started_outside}"
        );
    }

    if tray {
        in_window(&mut driver, &mut |r, window, cx| r.attach_window(window, cx));
    }
    driver.capture();
    driver.click("rail.env:wsl:Ubuntu");
    driver.capture();
    assert_eq!(calls(), stopped, "selecting is no start");
    driver.click("term.banner.action:Start Ubuntu");
    let start = Instant::now();
    while calls() == stopped {
        assert!(start.elapsed() < PATIENCE, "not started");
        pass(&mut driver, 1);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// AC-STATE-06, D37: a distro that was stopped while the app runs is not started again by the reconnect.
#[test]
fn ac_state_06_a_lost_distro_stays_stopped_with_the_window() {
    case(
        "ac_state_06_a_lost_distro_stays_stopped_with_the_window",
        Some("AC-STATE-06"),
        "s-wsl-stopped",
        "interact",
        || ubuntu_is_lost(false),
    );
}

/// AC-STATE-06, D37: nor with the window closed to the tray.
#[test]
fn ac_state_06_a_lost_distro_stays_stopped_in_the_tray() {
    case(
        "ac_state_06_a_lost_distro_stays_stopped_in_the_tray",
        Some("AC-STATE-06"),
        "s-wsl-stopped",
        "interact",
        || ubuntu_is_lost(true),
    );
}
