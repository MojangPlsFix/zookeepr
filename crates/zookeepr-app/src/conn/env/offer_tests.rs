//! What only some cores take: an older one is offered none of it and sent none of it; and what the user gets of it from a
//! newer one.

use zookeepr_proto::closed::{TERMINAL_CLOSED, TERMINAL_REOPEN};
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::files::FILES_LIST;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::TERMINAL_JOBS;
use zookeepr_proto::notes::CHANGES_NOTES;
use zookeepr_proto::since::WHEEL;
use zookeepr_proto::workspace::OWN_STYLES;

use super::*;

/// A connection to a core of environment `id` with `features`; `uid` as its `welcome` gives it.
fn core(id: &str, uid: Option<u32>, features: &[&str]) -> (EnvConn, Receiver<Vec<u8>>, u64) {
    let (mut c, rx, link) = conn();
    c.spec.id = id.into();
    let Item::Msg(DaemonMsg::Welcome(mut core)) = welcome(Persistence::Durable) else {
        unreachable!("a welcome")
    };
    core.env.uid = uid;
    core.features = features.iter().map(|&feature| feature.to_owned()).collect();
    c.on_item(link, Item::Msg(DaemonMsg::Welcome(core)), 1);
    sent(&rx);
    (c, rx, link)
}

fn refused(id: u64, code: ErrorCode, why: &str) -> Item {
    Item::Msg(DaemonMsg::Response(Response {
        id,
        reply: Reply::Err(ErrorBody::new(code, why)),
    }))
}

#[test]
fn the_sidebar_comments_and_closed_tabs_are_there_where_the_core_has_them() {
    let offered = |features: &[&str]| {
        let (c, _rx, _) = core("native", Some(1000), features);
        [c.shows_files(), c.has_comments(), c.keeps_closed(), c.keeps_styles()]
    };
    assert_eq!(offered(&[]), [false; 4]);
    assert_eq!(offered(&[FILES_LIST]), [true, false, false, false]);
    assert_eq!(offered(&[CHANGES_NOTES]), [false, true, false, false]);
    assert_eq!(offered(&[TERMINAL_CLOSED]), [false, false, true, false]);
    assert_eq!(offered(&[OWN_STYLES]), [false, false, false, true]);
}

#[test]
fn closed_tabs_are_listed_and_one_is_opened_again() {
    let (mut old, rx, _) = core("native", Some(1000), &[]);
    assert!(!old.closed_tabs());
    assert_eq!(old.reopen_tab(None, None), None);
    assert!(sent(&rx).is_empty(), "an older core is asked nothing");

    let (mut c, rx, link) = core("native", Some(1000), &[TERMINAL_CLOSED]);
    assert!(c.closed_tabs());
    let request = last_request(&rx);
    assert_eq!(request.m, TERMINAL_CLOSED);
    let tab = json!({"id": "t_00000005", "title": "sub", "cwd": "/w/sub", "worktree": "/w", "closed_ms": 7});
    let [Update::ClosedTabs(tabs)] = &c.on_item(link, ok(request.id, json!([tab])), 2)[..] else {
        panic!("no list")
    };
    assert_eq!((tabs.len(), tabs[0].cwd.as_str()), (1, "/w/sub"));

    let id: TerminalId = "t_00000005".parse().expect("an id");
    let asked = c.reopen_tab(Some(id), Some((100, 30))).expect("sent");
    let request = last_request(&rx);
    assert_eq!((request.id, request.m.as_str()), (asked, TERMINAL_REOPEN));
    assert_eq!(
        (&request.p["id"], &request.p["cols"], &request.p["rows"]),
        (&json!("t_00000005"), &json!(100), &json!(30))
    );

    c.closed_tabs();
    let id = last_request(&rx).id;
    let [Update::Refused(notice)] = &c.on_item(link, refused(id, ErrorCode::Internal, "the disk is full"), 3)[..]
    else {
        panic!("the user reads nothing")
    };
    assert_eq!(notice.text, "Could not list the closed tabs: the disk is full.");
}

/// A core from before the frame kind ends the connection at one: it gets the wheel as typed input.
#[test]
fn the_wheel_goes_to_an_older_core_as_input() {
    for (features, kind) in [
        (&[][..], Kind::Data),
        (&[WHEEL], Kind::Wheel),
        (&[FILES_LIST], Kind::Data),
    ] {
        let (c, rx, _) = core("native", Some(1000), features);
        c.wire().expect("a wire").wheel(4, b"\x1b[B");
        let frames = sent(&rx);
        assert_eq!(frames.len(), 1, "{features:?}");
        assert_eq!((frames[0].stream(), frames[0].kind()), (4, kind), "{features:?}");
        assert_eq!(frames[0].payload(), b"\x1b[B");
    }
}

/// A paste is written the way the shell of the core's system reads it, and a question about what still runs counts on it.
#[test]
fn a_windows_core_is_known_for_one() {
    let on = |id, uid, features: &[&str]| {
        let (c, _rx, _) = core(id, uid, features);
        (c.on_windows(), c.tells_jobs())
    };
    let here = cfg!(windows);
    assert_eq!(on("native", Some(1000), &[]), (here, here));
    assert_eq!(on("wsl:Ubuntu", Some(1000), &[]), (false, false));
    assert_eq!(on("ssh:build", Some(1000), &[]), (false, false));
    assert_eq!(on("ssh:build", None, &[]), (true, false));
    assert_eq!(on("wsl:Ubuntu", Some(1000), &[TERMINAL_JOBS]), (false, true));
}

#[test]
fn a_copy_and_new_comments_reach_the_window() {
    let (mut c, _rx, link) = live();
    let copy = json!({"terminal": "t_00000005", "text": "copied"});
    let copy = EventBody::Clipboard(serde_json::from_value(copy).expect("a write"));
    assert_eq!(c.on_item(link, event(copy), 2), [Update::Clipboard("copied".into())]);
    let notes = json!({"ev": "notes", "worktree": "w_00000001"});
    let notes: EventBody = serde_json::from_value(notes).expect("an event");
    assert_eq!(
        c.on_item(link, event(notes), 2),
        [Update::Comments("w_00000001".into())]
    );
}

/// The server's row on the settings page.
#[test]
fn a_server_stopped_or_removed_by_another_app_says_which() {
    for (removed, key) in [(false, "server_stopped"), (true, "server_gone")] {
        let (mut c, _rx, link) = core("ssh:build", Some(1000), &[]);
        let why = |c: &EnvConn| c.why_away().map(|banner| banner.key);
        assert_eq!(why(&c), None, "connected");
        c.on_item(link, event(EventBody::CoreStopped { removed }), 2);
        c.on_item(link, Item::Ended("eof".into()), 3);
        assert_eq!(why(&c), Some(key));
    }
}
