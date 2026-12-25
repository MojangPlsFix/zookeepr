//! E2E-41 · Two computers on one server: two real apps, each with its own home and its own `ssh`, and one real core. The
//! laptop's way to it goes through a relay that can keep what is sent.

use std::path::Path;
use std::time::Duration;

use serde_json::json;
use zookeepr_proto::layout::{hash8, normalize_windows_path};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::relay::Relay;
use zookeepr_testkit::{Instance, Must as _, Sshd, eventually, skip_without, zk_journey};

use crate::app_steps::{connected, copy};
use crate::env_steps::{echo_product, screen_has};
use crate::git_steps::until;
use crate::mouse_steps::{dialog, press};
use crate::server_steps::{back, furnish, launch, on_server, running_from, told, with_server, work};

const PATIENCE: Duration = zookeepr_testkit::PATIENCE;

/// How many notifications `app` raised that say `body`.
fn toasts(app: &mut AppDriver, body: &str) -> usize {
    let state = app.query();
    let toasts = state["toasts"].as_array().must("the toasts").iter();
    toasts.filter(|toast| toast.to_string().contains(body)).count()
}

/// The core that an isolated app starts on a server has a home of its own there, by the app's: `other` finds the one that
/// is there under its name too.
fn one_core(server: &Path, other: &Instance) {
    let homes = server.join(".zookeepr-home");
    let mut there = std::fs::read_dir(&homes).must("the cores' homes").flatten();
    let first = there.next().must("the first app's").file_name();
    let home = other.home().root().to_str().must("UTF-8 <h>").to_owned();
    let name = hash8(&normalize_windows_path(&home));
    std::os::unix::fs::symlink(first, homes.join(name)).must("link the core's home");
}

/// Waits until `app` has the question `Quit and stop all terminals` open, and says yes.
fn stop_all(app: &mut AppDriver) {
    app.tray("quit_and_stop");
    dialog(app, &copy("confirm_title_quit_stop"));
    // The app may be gone before it could be asked anything more.
    let clicked = app.try_request(json!({"cmd": "click", "ui_id": "dialog.btn:action"}), PATIENCE);
    assert!(clicked.is_ok(), "{clicked:?}");
}

fn prints(app: &mut AppDriver, text: &str) {
    until(app, text, |state| screen_has(state, text).then_some(()));
}

zk_journey! {
    id = "E2E-41", milestone = "M5", platforms = "linux", tier = "fast",
    fn e2e_41_two_computers_on_one_server(j) {
        let mut sshd = match Sshd::start() {
            Ok(sshd) => sshd,
            Err(why) => return skip_without("sshd", &why),
        };
        let (home, _fake) = furnish(&sshd);
        let ran = home.join("ran");
        let desk_home = with_server(j);
        let mut desk = launch(&desk_home, &sshd);
        connected(&mut desk);
        on_server(&mut desk);
        work(&mut desk);
        echo_product(&mut desk, 6, 7);
        let relay = Relay::to(sshd.addr());
        sshd.via(relay.addr());
        let laptop_home = with_server(j);
        one_core(&home, &laptop_home);
        let mut laptop = launch(&laptop_home, &sshd);
        connected(&mut laptop);
        on_server(&mut laptop);
        laptop.ensure_project();

        j.step("the tab moves to the laptop, the desk says so, and Enter takes it back", &["AC-SSH-75"], || {
            prints(&mut laptop, "zk42");
            told(&mut desk, "taken");
            desk.window_focus(false);
            desk.window_focus(true);
            desk.type_text("echo lost >> ~/ran");
            assert_eq!(desk.query()["banners"], json!(["taken"]), "the focus alone takes nothing");
            back(&mut laptop);
            desk.keys("enter");
            back(&mut desk);
            told(&mut laptop, "taken");
            desk.type_text("echo desk >> ~/ran\n");
            echo_product(&mut desk, 7, 8);
            assert_eq!(std::fs::read_to_string(&ran).must("what ran"), "desk\n");
            laptop.click_shown(&format!("term.banner.action:{}", copy("tab_taken_action")));
            back(&mut laptop);
            prints(&mut laptop, "zk56");
            told(&mut desk, "taken");
        });
        j.step("a notification reaches both, also the desk whose tab the laptop shows", &["AC-SSH-76"], || {
            laptop.window_focus(false);
            laptop.type_text("zookeepr notify both-of-them\n");
            for app in [&mut desk, &mut laptop] {
                eventually("the notification", PATIENCE, || toasts(app, "both-of-them") == 1);
            }
        });
        j.step("a server that is out of reach is not stopped, then or later", &["AC-SSH-56", "AC-SSH-78"], || {
            relay.cut();
            stop_all(&mut laptop);
            laptop.advance(Duration::from_secs(6));
            let state = dialog(&mut laptop, &copy("confirm_title_unstopped"));
            let body = state["dialog"]["body"].as_str().must("the question");
            assert_eq!(body, "Build box does not answer. What runs there goes on.");
            relay.heal();
            press(&mut laptop, "cancel");
            back(&mut laptop);
            // The laptop's new connection comes after everything the old one still brought.
            desk.click_shown(&format!("term.banner.action:{}", copy("tab_taken_action")));
            back(&mut desk);
            echo_product(&mut desk, 8, 9);
        });
        j.step("everything stopped from the laptop stays stopped until the desk's user starts it", &["AC-SSH-77"], || {
            stop_all(&mut laptop);
            laptop.wait_exit(PATIENCE).must("the laptop's app quits");
            told(&mut desk, "server_stopped");
            let runs = || running_from(&home.join(".zookeepr-home"));
            eventually("nothing runs on the server", PATIENCE, || runs().is_empty());
            desk.advance(Duration::from_secs(700));
            desk.window_focus(false);
            desk.window_focus(true);
            assert_eq!(desk.query()["banners"], json!(["server_stopped"]));
            assert_eq!(runs(), [] as [std::path::PathBuf; 0]);
            desk.click_shown(&format!("term.banner.action:{}", copy("stopped_elsewhere_action")));
            back(&mut desk);
            echo_product(&mut desk, 9, 10);
            stop_all(&mut desk);
            desk.wait_exit(PATIENCE).must("the desk's app quits");
            eventually("nothing runs on the server", PATIENCE, || runs().is_empty());
        });
    }
}
