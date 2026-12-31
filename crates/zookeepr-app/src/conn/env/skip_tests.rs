//! What a newer core sends and this build cannot read (the phase's compatibility gate): a bad row and an unknown
//! event cost only themselves.

use serde_json::{Value, json};
use zookeepr_proto::frame::{Frame, Kind};

use super::tests::{live, ok};
use super::*;
use crate::conn::decode;
use crate::vm::conn_state::Phase;

fn msg(value: &Value) -> Result<Item, String> {
    decode(&Frame::new(0, Kind::Msg, serde_json::to_vec(value).expect("json")).expect("frame"))
}

fn row(id: &str) -> Value {
    json!({"id": id, "title": "sh", "env": "native", "cwd": "/", "kind": "shell", "running": true,
           "persistence": "durable"})
}

fn ids(c: &EnvConn) -> Vec<&str> {
    c.terminals.iter().map(|t| t.id.as_str()).collect()
}

#[test]
fn a_bad_row_and_an_unknown_event_keep_the_rest_and_the_link() {
    let (mut c, _rx, link) = live();
    let mut bad = row("t_2");
    bad["cwd"] = json!({"reshaped": true});
    let mut future = row("t_3");
    future["kind"] = json!("zz_future");
    future["persistence"] = json!("zz_future");
    let updates = c.on_item(link, ok(4, json!([row("t_1"), bad, future])), 2);
    assert_eq!(updates, [Update::Terminals]);
    assert_eq!(ids(&c), ["t_1", "t_3"]);

    for event in [
        json!({"ev": "zz_new", "seq": 2, "anything": [1]}),
        json!({"ev": "activity", "seq": 3, "terminal": 7}),
        json!({"ev": "upsert", "seq": 4, "kind": "zz_future", "value": {}}),
    ] {
        let item = msg(&event).unwrap_or_else(|why| panic!("{event}: {why}"));
        assert_eq!(c.on_item(link, item, 3), [], "{event}");
    }
    // A list that is no list leaves what is held.
    c.set_terminals(json!({"no": "list"}), 0);
    assert_eq!(ids(&c), ["t_1", "t_3"]);
    assert_eq!(c.state.phase(), Phase::Connected);

    let upsert = json!({"ev": "upsert", "seq": 5, "kind": "terminal", "value": row("t_4")});
    let item = msg(&upsert).expect("a readable event");
    assert_eq!(c.on_item(link, item, 4), [Update::Terminals]);
    assert_eq!(ids(&c), ["t_1", "t_3", "t_4"]);
}

#[test]
fn a_frame_that_breaks_the_protocol_still_ends_the_link() {
    for broken in [
        json!(["not", "an", "object"]),
        json!({"ev": 1, "seq": 1}),
        json!({"ev": "activity", "terminal": "t_1"}),
        json!({"id": 1, "zz_new_reply": {}}),
        json!({"welcome": {}}),
    ] {
        assert!(msg(&broken).is_err(), "{broken}");
    }
    let skipped = msg(&json!({"ev": "activity", "seq": 1, "terminal": 7}));
    assert!(
        matches!(&skipped, Ok(Item::BadEvent { ev, .. }) if ev == "activity"),
        "{skipped:?}"
    );
}
