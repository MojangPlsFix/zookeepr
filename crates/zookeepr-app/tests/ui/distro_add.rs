//! A WSL distro is added and taken out by the user alone (AC-RAIL-23, AC-RAIL-26, AC-RAIL-29 to 31, AC-CONFIG-22), through
//! the root as in `servers.rs`: until he chooses one, no distro has a launch, a bridge or a place in the rail. With
//! `ZK_SERVER_PICTURES=<dir>` its states are saved there.

use std::sync::atomic::Ordering;
use std::time::Duration;

use zookeepr_app::conn::Item;
use zookeepr_app::ui::root::set_test_native_os;
use zookeepr_app::ui::window::AppConfig;
use zookeepr_app::vm::distro_list::{Added, DistroList, Registered};
use zookeepr_app::vm::rail::{Distro, EnvState, NativeOs};

use crate::harness::case;
use crate::pal::palette;
use crate::root_wiring::through_root::silent;
use crate::servers::App;

fn distro(name: &str, state: EnvState) -> Distro {
    Distro {
        name: name.into(),
        state,
        guid: Some(format!("{{{name}}}")),
    }
}

fn registered(name: &str, setting_up: bool) -> Registered {
    Registered {
        name: name.into(),
        guid: format!("{{{name}}}"),
        setting_up,
    }
}

/// The app over `text` and `distros`; one that is added from now on is reached over a bridge that says nothing.
fn start(text: &str, distros: impl Into<DistroList>) -> App {
    let mut app = App::start_with(text, distros);
    app.d.cx.update(|cx| {
        set_test_native_os(cx, NativeOs::Windows);
        let config = cx.global_mut::<AppConfig>();
        config.set_distro_launch(Box::new(|name| silent(name, None)));
    });
    app
}

/// The first start on a PC where Ubuntu runs and Arch does not.
fn first_start(text: &str) -> App {
    let found = vec![distro("Ubuntu", EnvState::Connected), distro("Arch", EnvState::Stopped)];
    start(text, DistroList::found(found, Vec::new()))
}

impl App {
    fn rail_ids(&mut self) -> Vec<String> {
        self.rail().into_iter().map(|(id, _)| id).collect()
    }

    /// The distros that `wsl.exe` was called for.
    fn entered(&mut self) -> Vec<String> {
        let pids = self.read(|root, _| root.bridge_pids());
        pids.into_iter().map(|(id, _)| id).filter(|id| id != "native").collect()
    }

    fn added(&mut self) -> Vec<String> {
        let added = self.read(|root, _| root.ui_state().distros.clone());
        added.unwrap_or_default().into_iter().map(|a: Added| a.name).collect()
    }

    /// The open question's title, text and button.
    fn question(&mut self) -> [String; 3] {
        self.d.cx.run_until_parked();
        self.d.capture();
        let dialog = self.read(|root, cx| root.dialog(cx).cloned()).expect("a question");
        [dialog.title, dialog.body, dialog.confirm]
    }

    fn asks(&mut self) -> bool {
        self.d.cx.run_until_parked();
        self.d.capture();
        self.read(|root, cx| root.dialog(cx).is_some())
    }

    fn rows(&mut self) -> Option<Vec<String>> {
        let rows = palette(&mut self.d)?;
        let row = |item: &zookeepr_app::vm::palette::PaletteItem| match &item.end {
            Some(end) => format!("{} · {end}", item.title),
            None => item.title.to_string(),
        };
        Some(rows.items().iter().map(row).collect())
    }

    /// Whether the tooltip of `+` reads `text`.
    fn plus_reads(&mut self, text: &str) -> bool {
        self.d.hover("rail.add");
        self.d.advance(Duration::from_millis(600));
        assert!(self.d.capture().has_id("tooltip"));
        let reads = self.d.text_dump().has(text);
        self.d.hover("rail.config");
        reads
    }

    fn reads(&mut self, now: Vec<Registered>) {
        let root = self.root.clone();
        self.d
            .cx
            .update(|cx| root.update(cx, |r, cx| r.distros_registered(now, cx)));
        self.d.cx.run_until_parked();
        self.d.capture();
    }
}

/// AC-RAIL-30, AC-RAIL-29: a first start shows this computer alone and enters no distro, also not the running one. `+` lists
/// both with their state; the chosen one is asked about, and after the yes it is started, connected, shown and saved, the other is
/// left alone.
#[test]
fn a_first_start_shows_this_computer_and_adds_what_is_chosen() {
    case(
        "a_first_start_shows_this_computer_and_adds_what_is_chosen",
        Some("AC-RAIL-29"),
        "s-servers",
        "interact",
        || {
            let mut app = first_start("");
            // Read again, the rail names the computer it is on.
            app.run("config.reload");
            app.picture("first-start");
            assert_eq!(app.rail_ids(), ["native"]);
            assert_eq!(app.entered(), Vec::<String>::new());
            assert_eq!(app.asked.load(Ordering::Relaxed), 0, "nothing is asked of WSL either");
            assert!(app.plus_reads("Add WSL distro or server"));

            app.d.click("rail.add");
            app.d.capture();
            assert_eq!(app.asked.load(Ordering::Relaxed), 1, "one question for the step");
            app.picture("plus");
            assert_eq!(
                app.rows().expect("the step"),
                ["Ubuntu · Running", "Arch · Stopped", "Server over SSH…"]
            );
            assert_eq!(app.entered(), Vec::<String>::new(), "looking at it adds nothing");

            // Left again: nothing happened.
            app.d.keys("escape");
            assert_eq!((app.rail_ids().len(), app.added().len()), (1, 0));

            // Said no to: still nothing.
            for yes in [false, true] {
                app.d.click("rail.add");
                app.d.type_text("arch").keys("enter");
                assert_eq!(
                    app.question(),
                    [
                        "Set up zookeepr in Arch?",
                        "Puts zookeepr's program and command into your folder there. Starts Arch.",
                        "Set up"
                    ]
                );
                assert_eq!((app.entered().len(), app.added().len()), (0, 0));
                app.picture("question");
                app.d.keys(if yes { "enter" } else { "escape" });
            }
            app.asking("wsl:Arch");
            app.deliver(1, Item::Installing(0));
            app.picture("setting-up");
            assert!(app.d.text_dump().has("Setting up Arch…"));
            assert_eq!(app.entered(), ["wsl:Arch"]);
            assert_eq!(
                app.rail(),
                [
                    ("native".to_owned(), EnvState::Starting),
                    ("wsl:Arch".to_owned(), EnvState::Starting)
                ]
            );
            assert_eq!(
                (app.selected().as_str(), app.added()),
                ("wsl:Arch", vec!["Arch".to_owned()])
            );
            app.welcome(1, 1000);
            app.picture("added");
            assert_eq!(app.rail()[1].1, EnvState::Connected);
            assert_eq!(app.file.text(), "", "config.toml is not touched");
        },
    );
}

/// AC-RAIL-26, AC-RAIL-29: the row for a server goes on to the dialog, and with nothing to add `+` opens it at once. The
/// palette has both.
#[test]
fn the_step_leads_to_the_server_dialog_too() {
    case(
        "the_step_leads_to_the_server_dialog_too",
        Some("AC-RAIL-26"),
        "s-servers",
        "interact",
        || {
            let mut app = first_start("");
            assert!(app.run("distro.add"), "the palette's action opens the same step");
            assert_eq!(app.rows().expect("the step").len(), 3);
            app.d.keys("end up up down down enter");
            assert_eq!(app.d.capture().focus(), Some("server.address"));
            app.d.keys("escape");
            assert_eq!(app.rail_ids(), ["native"]);

            let mut app = start("", vec![distro("Ubuntu", EnvState::Stopped)]);
            assert!(app.plus_reads("Add server"));
            assert!(!app.run("distro.add"), "there is none to add");
            app.d.click("rail.add");
            assert_eq!(app.d.capture().focus(), Some("server.address"));
        },
    );
}

/// AC-RAIL-29, AC-RAIL-22: a hidden distro is behind `+` too, and choosing it shows it again. The same for one that was
/// hidden before anybody added it.
#[test]
fn a_hidden_distro_comes_back_through_the_step() {
    case(
        "a_hidden_distro_comes_back_through_the_step",
        Some("AC-RAIL-29"),
        "s-servers",
        "interact",
        || {
            let hidden = "[environments]\nhidden = [\"wsl:Ubuntu\"]\n";
            let mut added = start(hidden, vec![distro("Ubuntu", EnvState::Stopped)]);
            let mut offered = first_start(hidden);
            for app in [&mut added, &mut offered] {
                assert_eq!(app.rail_ids(), ["native"]);
                app.d.click("rail.add");
                app.d.type_text("ubuntu").keys("enter");
                // The added one was asked about when it was added.
                if app.asks() {
                    app.d.keys("enter");
                }
                app.asking("wsl:Ubuntu");
                assert_eq!(app.rail_ids(), ["native", "wsl:Ubuntu"]);
                assert!(!app.file.text().contains("wsl:Ubuntu"), "{}", app.file.text());
            }
        },
    );
}

/// AC-RAIL-31: the menu of a distro removes it after a question; its link ends, nothing of it is kept here, and it can be
/// added again.
#[test]
fn a_distro_is_taken_out_again() {
    case(
        "a_distro_is_taken_out_again",
        Some("AC-RAIL-31"),
        "s-servers",
        "interact",
        || {
            let mut app = start("", vec![distro("Ubuntu", EnvState::Connected)]);
            app.d.click("rail.env:wsl:Ubuntu");
            app.welcome(1, 1000);
            assert!(app.run("distro.remove"));
            app.picture("remove");
            app.d.keys("escape");
            assert_eq!(app.rail_ids(), ["native", "wsl:Ubuntu"]);

            assert!(app.run("distro.remove"));
            app.d.click("dialog.btn:action");
            app.d.capture();
            assert_eq!(
                (app.rail_ids(), app.selected()),
                (vec!["native".to_owned()], "native".to_owned())
            );
            assert_eq!(app.entered(), Vec::<String>::new());
            assert_eq!(app.read(|root, _| root.ui_state().distros.clone()), Some(Vec::new()));
            assert!(!app.run("distro.remove"), "this computer stays");
            // The window comes back and the config is read again: it stays out.
            app.run("config.reload");
            assert_eq!(app.rail_ids(), ["native"]);

            app.d.click("rail.add");
            app.d.type_text("ubuntu").keys("enter");
            app.d.keys("enter");
            app.asking("wsl:Ubuntu");
            assert_eq!(app.rail_ids(), ["native", "wsl:Ubuntu"]);
        },
    );
}

/// AC-CONFIG-22: the settings page adds and removes a distro and stays, with the focus on that distro's row.
#[test]
fn the_settings_page_adds_and_removes_a_distro() {
    case(
        "the_settings_page_adds_and_removes_a_distro",
        Some("AC-CONFIG-22"),
        "s-servers",
        "interact",
        || {
            let mut app = first_start("");
            app.run("config.reload");
            app.run("settings.open");
            app.d.click("settings.category:Environments");
            app.picture("settings");
            app.d.click("settings.distro.add:wsl:Arch");
            assert!(app.asks());
            app.d.click("dialog.btn:action");
            app.asking("wsl:Arch");
            app.picture("settings-added");
            assert!(app.read(|root, _| root.settings().is_some()), "the page stays");
            assert_eq!((app.selected().as_str(), app.rail_ids().len()), ("native", 2));
            let focus = |app: &mut App| app.d.capture().focus().map(str::to_owned);
            assert_eq!(
                focus(&mut app).as_deref(),
                Some("settings.control:environments.hidden:wsl:Arch")
            );
            app.d.click("settings.distro.remove:wsl:Arch");
            app.d.click("dialog.btn:action");
            assert_eq!(app.rail_ids(), ["native"]);
            assert_eq!(focus(&mut app).as_deref(), Some("settings.distro.add:wsl:Arch"));
        },
    );
}

/// AC-RAIL-23: a distro registered while the app runs, running or not, is behind `+` and nowhere else. Added during its
/// first-run setup it says so and connects once that ends. An unregistered one leaves for good: another one under its name
/// is new.
#[test]
fn a_distro_installed_later_waits_behind_the_plus() {
    case(
        "a_distro_installed_later_waits_behind_the_plus",
        Some("AC-RAIL-23"),
        "s-servers",
        "interact",
        || {
            let mut app = start("", Vec::new());
            assert!(app.plus_reads("Add server"));
            app.running.lock().expect("the running distros").push("New".into());
            app.reads(vec![registered("New", true)]);
            assert_eq!((app.rail_ids().len(), app.entered().len()), (1, 0));
            assert_eq!(app.asked.load(Ordering::Relaxed), 0);
            assert!(app.plus_reads("Add WSL distro or server"));

            app.d.click("rail.add");
            app.d.type_text("new").keys("enter");
            assert_eq!(
                app.question()[1],
                "Puts zookeepr's program and command into your folder there."
            );
            app.d.keys("enter");
            app.d.capture();
            let notice = app.read(|root, _| root.notice().map(|n| n.text.clone()));
            assert!(notice.is_some_and(|n| n.contains("New is still being set up")));
            assert_eq!(app.entered(), Vec::<String>::new(), "its user is root until then");
            app.reads(vec![registered("New", false)]);
            app.asking("wsl:New");

            app.reads(Vec::new());
            assert_eq!((app.rail_ids().len(), app.added().len()), (1, 0));
            let again = Registered {
                guid: "{other}".into(),
                ..registered("New", false)
            };
            app.reads(vec![again]);
            assert_eq!((app.rail_ids().len(), app.entered().len()), (1, 0));
        },
    );
}

/// AC-RAIL-29: a running distro that has zookeepr is connected without a question. The app's own script looks, in a home that
/// stands for the distro's.
#[cfg(target_os = "linux")]
#[test]
fn a_distro_that_has_zookeepr_is_not_asked_about() {
    use zookeepr_app::conn::Launch;
    use zookeepr_app::wsl_deploy::Deploy;

    case(
        "a_distro_that_has_zookeepr_is_not_asked_about",
        Some("AC-RAIL-29"),
        "s-servers",
        "interact",
        || {
            let dir = crate::harness::test_home();
            let bundle = dir.join("zookeepr");
            std::fs::create_dir_all(&dir).expect("the home");
            std::fs::write(&bundle, "#!/bin/sh\nexec cat\n").expect("a stand-in for the program");
            let mut app = first_start("");
            let home = dir.clone();
            app.d.cx.update(|cx| {
                let launch = move |name: &str| {
                    let mut deploy = Deploy::wsl(name, bundle.clone(), None);
                    deploy.program = "env".into();
                    deploy.prefix = vec![format!("HOME={}", home.display()).into()];
                    Launch::wsl(deploy)
                };
                cx.global_mut::<AppConfig>().set_distro_launch(Box::new(launch));
            });
            let choose = |app: &mut App| {
                app.d.click("rail.add");
                app.d.type_text("ubuntu").keys("enter");
                app.asks()
            };
            assert!(choose(&mut app));
            app.d.keys("escape");
            assert!(!dir.join(".local").exists(), "looking and asking leave nothing");
            std::fs::create_dir_all(dir.join(".local/share/zookeepr/core")).expect("a folder of zookeepr");
            assert!(!choose(&mut app));
            assert_eq!(app.rail_ids(), ["native", "wsl:Ubuntu"]);
            let _ = std::fs::remove_dir_all(&dir);
        },
    );
}
