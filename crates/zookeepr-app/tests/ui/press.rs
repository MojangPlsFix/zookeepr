//! A click lands on what was pressed (`ui::press`): what the cores send while the left button is down on the chrome
//! shows at the release, so a row that appears above a button does not move it from under the pointer in between.

use std::time::Duration;

use serde_json::json;
use zookeepr_app::conn::Item;
use zookeepr_app::vm::press::LIMIT_MS;
use zookeepr_app::vm::rail::{Distro, EnvState};
use zookeepr_proto::msg::{DaemonMsg, Event, EventBody, RecordKind};

use crate::env_snapshot::{connect, open, spec};
use crate::harness::{
    Backend, Scenario,
    fake_core::{config, real_id},
    render::Driver,
};
use crate::panel::state_dir;
use crate::root_wiring::through_root::silent;
use crate::tree::row;

const ADD: &str = "panel.tree.add_project";
const SEARCH: &str = "panel.search";

/// c3-main's Codex tab in Login rework, which works, and that worktree: not the current one.
const AGENT: &str = "t_login_codex";
const PLACE: &str = "w_login";

fn event(body: EventBody) -> Item {
    Item::Msg(DaemonMsg::Event(Event { seq: 90_000, body }))
}

/// The agent's state is `state` now.
fn told(state: &str, seq: u64) -> Item {
    told_of(AGENT, state, seq)
}

fn told_of(agent: &str, state: &str, seq: u64) -> Item {
    event(EventBody::Status {
        terminal: real_id("base-c3", agent).parse().expect("a terminal id"),
        status: json!({"word": state, "seq": seq, "since_ms": 1_797_172_320_000_u64, "state": state}),
    })
}

fn main_app() -> Driver {
    let mut d = Scenario::new("c3-main").backend(Backend::NoGpu).open();
    d.settle_cores();
    d.advance(Duration::from_secs(5));
    d
}

/// The agent's row in Attention, above the tree.
fn asks(d: &mut Driver) -> bool {
    let id = format!("panel.attention.row:{}", real_id("base-c3", AGENT));
    d.layout().has_id(&id)
}

/// The first run with a distro that has a project already (E2E-18 on CI): the list of its core arrives between the
/// press on `Add project…` and the release, and with it the search row on top of the panel, which moves the button down.
#[test]
fn ac_state_02_a_project_listed_during_the_press_does_not_lose_the_click() {
    let dir = state_dir("press-add-project");
    let distro = Distro {
        name: "Fake".into(),
        state: EnvState::Connected,
        guid: None,
    };
    let (mut d, root) = open(Backend::NoGpu, &dir, Some(config(vec![distro])));
    let fake = spec("wsl:Fake", "Fake", Some(silent("Fake", None)));
    connect(&mut d, &root, vec![spec("native", "native", None), fake]);
    let before = d.bounds_now(ADD);

    let at = d.hold(ADD);
    let project = json!({"env": "wsl:Fake", "id": "p_0000000a", "name": "lib", "root": "/src/lib", "kind": "git",
                         "order": 0});
    let listed = event(EventBody::Upsert {
        kind: RecordKind::Project,
        value: project,
    });
    d.cx.update(|cx| root.update(cx, |root, _| root.deliver(1, listed)));
    d.cx.run_until_parked();
    let held = d.layout();
    assert_eq!(held.bounds_of(ADD), before, "nothing moves under the press");
    d.release(at);

    let shot = d.layout();
    assert!(shot.has_id("palette.query.path"), "the click opened the prompt");
    assert!(shot.has_id(SEARCH), "what waited shows");
    assert!(shot.bounds_of(ADD).y > before.y);
}

/// An agent that asks gets a row in Attention, above the tree: the worktree pressed meanwhile is the one that opens. The
/// same when the row comes or goes with a status that was held back for the glyph's pace.
#[test]
fn a_worktree_pressed_as_an_agent_asks_is_the_one_that_opens() {
    let mut d = main_app();
    let place = row(&real_id("base-c3", PLACE));
    let at = d.hold(&place);
    d.deliver(told("blocked", 1));
    assert!(!asks(&mut d));
    d.release(at);
    assert!(asks(&mut d));
    assert_eq!(crate::pal::current(&mut d), Some(real_id("base-c3", PLACE)));

    // Working again within the glyph's quarter second: due while the button is down.
    d.deliver(told("working", 2));
    let other = row(&real_id("base-c3", "w_fix_pty"));
    let at = d.hold(&other);
    d.advance(Duration::from_millis(300));
    assert!(asks(&mut d), "it waits for the release");
    d.release(at);
    assert!(!asks(&mut d));
    assert_eq!(crate::pal::current(&mut d), Some(real_id("base-c3", "w_fix_pty")));
}

/// Only a click holds the window: a drag, a press longer than a click and one in a terminal do not.
#[test]
fn a_press_that_is_no_click_holds_nothing_back() {
    type Step = fn(&mut Driver, (f32, f32));
    let ends: [(&str, &str, Step); 3] = [
        ("a drag", "panel.head", |d, (x, y)| {
            d.drag_to((x + 10.0, y));
        }),
        ("a long press", "panel.head", |d, _| {
            d.advance(Duration::from_millis(LIMIT_MS));
        }),
        ("a press in the terminal", "term", |_, _| {}),
    ];
    for (what, id, step) in ends {
        let mut d = main_app();
        let at = d.hold(id);
        d.deliver(told("blocked", 1));
        step(&mut d, at);
        assert!(asks(&mut d), "{what}");
        d.release(at);
    }
}

fn at(d: &mut Driver) -> (Option<String>, bool) {
    d.cx.update_window(d.window, |view, _, cx| {
        let root = view.downcast::<zookeepr_app::ui::root::RootView>().expect("the root");
        let root = root.read(cx);
        (root.active_tab().map(str::to_owned), root.palette().is_some())
    })
    .expect("the window")
}

/// The second press of a double click belongs to what the first one was on: a row of Attention goes once it is seen, and
/// what is there then is left alone.
#[test]
fn a_double_click_opens_one_row_of_attention() {
    const ROW: &str = "panel.attention.row:";
    let mut d = main_app();
    d.deliver(told("done", 1));
    // Two are shown: the one that asks, and the older one of two results, which goes as it is seen.
    let rows = |d: &mut Driver| -> Vec<String> {
        let shot = d.layout();
        let rows = shot.ids_matching(ROW).into_iter();
        rows.map(|row| row.id.clone()).collect()
    };
    let before = rows(&mut d);
    let there = d.bounds_now(&before[1]).center();
    d.click_at(there);
    // What its core says to that comes first.
    d.settle_cores();
    d.deliver(told_of("t_zk_codex", "working", 90_000));
    d.advance(Duration::from_millis(300));
    d.second_click_at(there);
    assert_eq!(at(&mut d).0.as_deref(), before[1].strip_prefix(ROW));
    let after = rows(&mut d);
    assert_eq!(after.len(), 2);
    assert_ne!(after[1], before[1], "the other one came to its place");
}

/// Likewise the next step of the palette, and the menu that the first press opened.
#[test]
fn a_double_click_answers_no_step_that_it_opened() {
    let mut d = main_app();
    d.keys("ctrl-shift-p").type_text("move");
    let there = d.layout().bounds_of("palette.row:worktree.move").center();
    d.double_click_at(there);
    let shot = d.layout();
    assert!(
        at(&mut d).1 && !shot.has_id("palette.row:worktree.move"),
        "{:?}",
        shot.ids_matching("palette.")
    );
    d.keys("escape");
    let place = row(&real_id("base-c3", PLACE));
    d.hover(&place);
    let more = place.replacen("panel.tree.row", "panel.tree.row.actions.more.hit", 1);
    d.double_click(&more);
    assert!(!d.layout().ids_matching("menu.row:").is_empty());
    // Nor does it close a box that it opened beside itself.
    d.keys("escape").double_click("rail.add");
    assert!(
        d.layout().has_id("server.scrim"),
        "{:?}",
        d.layout().ids_matching("server.")
    );
    d.click_at((5.0, 5.0));
    assert!(!d.layout().has_id("server.scrim"));
}
