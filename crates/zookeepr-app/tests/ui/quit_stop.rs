//! `Quit zookeepr` through the root (AC-MODAL-40): what it names over the scene's two cores, that it follows
//! them while it is open, and its picture. The ways out over a real core are in `tray.rs` and `tests/tray_lifecycle.rs`.

use serde_json::json;
use zookeepr_app::conn::Item;
use zookeepr_app::ui::root::RootView;
use zookeepr_app::vm::close::Action;
use zookeepr_proto::msg::{DaemonMsg, Event, TerminalInfo, TerminalKind};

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
        assert_eq!(dialog.action, Action::Quit);
        dialog.body.clone()
    })
}

fn tabs(d: &mut Driver) -> Vec<TerminalInfo> {
    read(d, |root, _| root.terminals().to_vec())
}

fn reports(tab: &TerminalInfo) -> Option<String> {
    tab.status.as_ref()?.status.harness.clone()
}

/// The scene's agents and shells are programs that only look like one. From here on their core says that it started agents
/// and a shell.
fn spawned(d: &mut Driver) {
    for tab in tabs(d) {
        let harness = reports(&tab);
        if harness.is_some() || tab.title == "zsh" {
            let agent = harness.is_some();
            let value = TerminalInfo {
                kind: if agent {
                    TerminalKind::Command
                } else {
                    TerminalKind::Shell
                },
                harness,
                sessions: u32::from(agent),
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
            // base-c3: five agents, zsh and nvim in Ubuntu, pwsh in Windows; Arch is not connected.
            assert_eq!(
                body(&mut d),
                "5 agents (Update UI plan, pi, codex and 2 more) and 3 programs (pwsh, zsh, nvim) end and do not come \
                 back by themselves."
            );
            spawned(&mut d);
            let interrupted = |n: usize| {
                format!(
                    "{n} agents stop in the middle of their work. They come back with their conversation. 2 programs \
                     (pwsh, nvim) end and do not come back by themselves. Everything else comes back."
                )
            };
            assert_eq!(body(&mut d), interrupted(3));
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
            assert_eq!(body(&mut d), interrupted(2));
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
