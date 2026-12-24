//! `Quit and stop all terminals` through the root (AC-MODAL-40): what it counts over the scene's two cores, that it follows
//! them while it is open, and its picture. The ways out over a real core are in `tray.rs` and `tests/tray_lifecycle.rs`.

use serde_json::json;
use zookeepr_app::conn::Item;
use zookeepr_app::ui::root::RootView;
use zookeepr_app::vm::close::Action;
use zookeepr_proto::msg::{DaemonMsg, Event, TerminalInfo};

use crate::harness::render::Driver;
use crate::harness::{Scenario, case};

const SCENE: &str = "s-confirm-quit-stop-all";

fn tell(d: &mut Driver, event: serde_json::Value) {
    let event: Event = serde_json::from_value(event).expect("an event");
    d.deliver(Item::Msg(DaemonMsg::Event(event)));
}

fn read<R>(d: &mut Driver, f: impl FnOnce(&RootView, &gpui::App) -> R) -> R {
    let root = crate::tree::root_of(d);
    d.cx.update(|cx| f(root.read(cx), cx))
}

fn body(d: &mut Driver) -> String {
    read(d, |root, cx| {
        let dialog = root.dialog(cx).expect("the dialog");
        assert_eq!(dialog.action, Action::QuitAndStop);
        dialog.body.clone()
    })
}

fn tabs(d: &mut Driver) -> Vec<TerminalInfo> {
    read(d, |root, _| root.terminals().to_vec())
}

fn reports(tab: &TerminalInfo) -> Option<String> {
    tab.status.as_ref()?.status.harness.clone()
}

/// The scene's agents are programs that only report as one. From here on their core says that it started them.
fn spawned(d: &mut Driver) {
    for tab in tabs(d) {
        if let Some(harness) = reports(&tab) {
            let value = TerminalInfo {
                harness: Some(harness),
                sessions: 1,
                ..tab
            };
            tell(
                d,
                json!({"seq": 1_000_000, "ev": "upsert", "kind": "terminal", "value": value}),
            );
        }
    }
}

#[test]
fn ac_modal_40_it_says_what_is_at_stake_and_follows_the_cores() {
    case(
        "ac_modal_40_it_says_what_is_at_stake_and_follows_the_cores",
        Some("AC-MODAL-40"),
        SCENE,
        "interact, text",
        || {
            let mut d = Scenario::new(SCENE).open();
            // base-c3: five agents and two shells in Ubuntu, one shell in Windows; Arch is not connected.
            let rest = "Everything running in a terminal is lost.";
            assert_eq!(
                body(&mut d),
                format!(
                    "5 agents (2 working) and 3 other terminals end. The agents do not come back by themselves. {rest}"
                )
            );
            spawned(&mut d);
            let back = "The agents come back with their conversation at the next start. Everything else running in a \
                        terminal is lost.";
            assert_eq!(
                body(&mut d),
                format!("5 agents (2 working) and 3 other terminals end. {back}")
            );
            let shot = d.capture();
            assert_eq!(shot.focus(), Some("dialog.btn:cancel"));
            for button in ["dialog.btn:cancel", "dialog.btn:alternate", "dialog.btn:action"] {
                shot.assert_inside(button, "dialog");
            }
            // A working agent's tab closes: the question counts again and keeps the focus where it was.
            d.keys("tab");
            let working = tabs(&mut d)
                .into_iter()
                .find(|tab| {
                    let state = tab.status.as_ref().and_then(|s| s.state);
                    state == Some(zookeepr_proto::model::Shown::Working)
                })
                .expect("a working agent");
            tell(
                &mut d,
                json!({"seq": 1_000_001, "ev": "remove", "kind": "terminal", "id": working.id}),
            );
            assert_eq!(
                body(&mut d),
                format!("4 agents (1 working) and 3 other terminals end. {back}")
            );
            assert_eq!(d.capture().focus(), Some("dialog.btn:alternate"));
        },
    );
}

#[test]
fn ac_modal_40_golden_s_confirm_quit_stop_all() {
    case(
        "ac_modal_40_golden_s_confirm_quit_stop_all",
        Some("AC-MODAL-40"),
        SCENE,
        "golden",
        || {
            let mut d = Scenario::new(SCENE).open();
            spawned(&mut d);
            assert!(body(&mut d).contains("come back with their conversation"));
            d.capture().golden();
        },
    );
}
