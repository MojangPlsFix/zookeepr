//! Distros installed and unregistered while the app runs (AC-RAIL-23): registry readings through the
//! root, with connect stand-ins that never answer.

use zookeepr_app::vm::distro_list::DistroList;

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
            let dir = crate::harness::test_home(true);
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
            config.set_distro_query(Arc::new(|_| Some(true)));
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
            driver.click("panel.notice.action:stopped");
            driver.keys("enter");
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
            let dir = crate::harness::test_home(true);
            let marker = |name: &str| dir.join(format!("{name}-started"));
            let fs = MemConfig::default();
            fs.put("[environments]\nhidden = [\"wsl:Hidden\"]\n");
            let ubuntu = Distro {
                name: "Ubuntu".into(),
                state: EnvState::Connected,
                guid: Some("{u}".into()),
            };
            let mut config = config(&fs, vec![ubuntu]);
            // Which distros are stopped; every query is recorded.
            let stopped = Arc::new(Mutex::new(vec!["Arch".to_owned()]));
            let asked = Arc::new(Mutex::new(Vec::new()));
            let (answers, log) = (stopped.clone(), asked.clone());
            config.set_distro_query(Arc::new(move |name| {
                log.lock().expect("log").push(name.to_owned());
                Some(!answers.lock().expect("answers").iter().any(|s| s == name))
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
            // Both are asked at the same time, in no given order.
            let mut both = asked.lock().expect("asked").clone();
            both.sort();
            assert_eq!(both, ["Arch", "Debian"]);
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
            asked.lock().expect("asked").clear();
            read(&mut driver, &[u, ("New", "{n}", true), h]);
            assert_eq!(rail(&mut driver)[1], env("New", EnvState::Stopped));
            assert!(asked.lock().expect("asked").is_empty() && !marker("New").exists());
            let new = ("New", "{n}", false);
            read(&mut driver, &[u, new, h]);
            started(&mut driver, &marker("New"));
            assert_eq!(*asked.lock().expect("asked"), ["New"]);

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
