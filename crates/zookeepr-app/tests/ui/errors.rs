//! The kept errors in the window (AC-ERR-05, AC-ERR-06) against a scripted core that lists some: the count at the
//! gear, the list it opens, its keys, and a refused action's notice.

use serde_json::{Value, json};
use zookeepr_app::vm::errors::{ABOUT, CLEAR, LOGS, REPORT};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::errors::ERRORS_LIST;
use zookeepr_proto::frame::encode_msg;
use zookeepr_proto::handshake::{Handshake, Persistence};
use zookeepr_proto::msg::{Reply, Response};

use crate::harness::case;
use crate::resume::{Frames, open, script, shell};
use crate::state::App;
use crate::state_banner::welcome;

const TAB: &str = "t_00000001";

fn error(message: &str, last_ms: u64) -> Value {
    json!({"message": message, "count": 2, "first_ms": 1, "last_ms": last_ms, "build": "1", "system": "Linux"})
}

/// The app over a core that keeps errors and answers request `id` with `reply` after its first lists.
fn app(name: &str, id: u64, reply: Reply) -> (Frames, App) {
    let mut welcome = welcome(Persistence::Durable, false);
    if let Handshake::Welcome(welcome) = &mut welcome {
        welcome.features = vec![ERRORS_LIST.to_owned()];
    }
    let mut bytes = script(&welcome, &[], vec![shell(1)]);
    encode_msg(&mut bytes, &Response { id, reply }).expect("encode the answer");
    open("s-errors", name, &bytes, TAB)
}

/// The request id of the first `errors.list`: it follows the settings, the display, the subscription and two lists.
const ERRORS_REQUEST: u64 = 6;

#[test]
fn ac_err_05_the_count_at_the_gear_opens_the_list_and_goes() {
    case(
        "ac_err_05_the_count_at_the_gear_opens_the_list_and_goes",
        Some("AC-ERR-05"),
        "s-errors",
        "interact",
        || {
            let listed = json!({"errors": [error("cannot write", 10), error("cannot read", 20)]});
            let (_log, mut app) = app("errors", ERRORS_REQUEST, Reply::Ok(listed));
            app.wait("the count", |a| a.read(|r, cx| r.errors_shown(cx).1) == 2);
            let shot = app.driver.capture();
            shot.assert_vertical_order(&["rail.errors", "rail.config"]);
            shot.assert_inside("rail.errors.count", "rail.errors");

            app.driver.click("rail.errors");
            let shot = app.driver.capture();
            shot.assert_inside("errors.row:0", "errors.page");
            shot.assert_vertical_order(&["errors.row:0", "errors.row:1", "errors.clear"]);
            shot.assert_absent("rail.errors");
            for text in ["cannot read", "cannot write", ABOUT, REPORT, CLEAR, LOGS] {
                assert!(app.driver.text_dump().has(text), "{text}");
            }

            // The list is modal: its keys walk its buttons and nothing reaches the tab.
            assert_eq!(shot.focus(), Some("errors.report:0"));
            app.driver.keys("tab tab");
            assert_eq!(app.driver.capture().focus(), Some("errors.clear"));
            app.driver.keys("enter");
            let shot = app.driver.capture();
            shot.assert_absent("errors.row:0");
            shot.assert_inside("errors.none", "errors.page");
            assert_eq!(shot.focus(), Some("errors.logs"));
            app.driver.keys("escape");
            app.wait("the list closed", |a| !a.driver.capture().has_id("errors.page"));
        },
    );
}

/// Both at once: the count keeps its place at the gear, the update's button and card go above it.
#[test]
fn ac_rail_24_the_update_stands_above_the_count() {
    case(
        "ac_rail_24_the_update_stands_above_the_count",
        Some("AC-RAIL-24"),
        "s-errors",
        "layout, interact",
        || {
            let listed = json!({"errors": [error("cannot write", 10)]});
            let (_log, mut app) = app("both", ERRORS_REQUEST, Reply::Ok(listed));
            app.wait("the count", |a| a.read(|r, cx| r.errors_shown(cx).1) == 1);
            crate::update::watch(&mut app.driver, crate::update::offer(), None, true);
            app.wait("the button", |a| a.driver.capture().has_id("rail.update"));
            app.driver.click("rail.update");
            let shot = app.driver.capture();
            shot.assert_vertical_order(&["rail.update", "rail.errors", "rail.config"]);
            let (card, button) = (shot.bounds_of("update.card"), shot.bounds_of("rail.update"));
            assert!((card.bottom() - button.bottom()).abs() <= shot.layout_tolerance());
            app.driver.click("rail.update");
            app.driver.capture().assert_absent("update.card");
        },
    );
}

#[test]
fn ac_err_05_a_refused_action_says_so_in_the_window() {
    case(
        "ac_err_05_a_refused_action_says_so_in_the_window",
        Some("AC-ERR-05"),
        "s-errors",
        "interact",
        || {
            // An answer to nothing the connection waits for: the strip's own rename or move.
            let refused = ErrorBody::new(ErrorCode::Internal, "disk full");
            let (_log, mut app) = app("refused", 1 << 48, Reply::Err(refused));
            let notice = |a: &mut App| a.read(|r, _| r.notice().map(|n| n.text.clone()));
            app.wait("the notice", |a| {
                notice(a).as_deref() == Some("Could not change the tab: disk full.")
            });
            assert!(app.driver.capture().has_id("term.notice"));
        },
    );
}
