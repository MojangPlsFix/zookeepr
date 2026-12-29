//! The number on the taskbar's button through the root (AC-TRAY-34); its picture is `vm/tray/count.rs`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use serde_json::json;
use zookeepr_app::conn::Item;
use zookeepr_app::ui::root::Taskbar;
use zookeepr_proto::msg::{DaemonMsg, Event, EventBody};

use crate::harness::render::Driver;
use crate::harness::{Backend, Scenario, case, fake_core::real_id};

/// The agent `t` of the scene is in `state` from now on.
fn turn(d: &mut Driver, t: &str, state: &str, seq: u64) {
    let body = EventBody::Status {
        terminal: real_id("base-c3", t).parse().expect("a terminal id"),
        status: json!({"word": state, "seq": seq, "since_ms": 1_797_172_320_000_u64, "state": state}),
    };
    d.deliver(Item::Msg(DaemonMsg::Event(Event { seq: 90_000, body })));
    // A state that ends is told a moment later.
    d.advance(Duration::from_secs(5));
}

#[test]
fn ac_tray_34_the_button_says_how_many_agents_wait() {
    case(
        "ac_tray_34_the_button_says_how_many_agents_wait",
        Some("AC-TRAY-34"),
        "c3-main",
        "unit",
        || {
            let mut d = Scenario::new("c3-main").backend(Backend::NoGpu).open();
            d.settle_cores();
            d.advance(Duration::from_secs(5));
            let shown: Rc<RefCell<Vec<(bool, u32)>>> = Rc::default();
            let record = shown.clone();
            let show = move |window: Option<&gpui::Window>, count| record.borrow_mut().push((window.is_some(), count));
            d.cx.update(|cx| Taskbar::install(cx, Box::new(show)));
            let taken = || std::mem::take(&mut *shown.borrow_mut());

            // One waits in the scene, and nothing was said of it yet.
            turn(&mut d, "t_login_codex", "blocked", 1_000_000);
            assert_eq!(taken(), [(true, 2)]);
            turn(&mut d, "t_login_codex", "working", 1_000_001);
            assert_eq!(taken(), [(true, 1)]);
            turn(&mut d, "t_update_ui_plan", "working", 1_000_002);
            assert_eq!(taken(), [(true, 0)], "nobody waits any more");
            turn(&mut d, "t_login_codex", "idle", 1_000_003);
            assert_eq!(taken(), [], "told once");

            // It goes with the window.
            turn(&mut d, "t_login_codex", "blocked", 1_000_004);
            assert_eq!(taken(), [(true, 1)]);
            let root = crate::tree::root_of(&mut d);
            d.cx.update(|cx| root.update(cx, |root, cx| root.detach_window(cx)));
            assert_eq!(taken(), [(false, 0)]);
        },
    );
}
