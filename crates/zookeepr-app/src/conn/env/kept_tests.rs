//! What a connection asks and tells its core about kept errors, and what a refused request leaves behind.

use std::io;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::errors::{ERRORS_LIST, ErrorsChanged, KeptError};
use zookeepr_proto::msg::{ClientMsg, DaemonMsg, Event, EventBody, Reply, Response, decode_client_msg};

use super::super::tests::{last_request, live, ok, sent};
use super::super::{EnvConn, Item, Update};
use crate::vm::notice::{Notice, NoticeKind};

fn kept(message: &str) -> KeptError {
    serde_json::from_value(
        json!({"message": message, "count": 1, "first_ms": 1, "last_ms": 1, "build": "1", "system": "s"}),
    )
    .unwrap()
}

/// The requests sent since the last call.
fn requests(rx: &std::sync::mpsc::Receiver<Vec<u8>>) -> Vec<(String, Value)> {
    let decode = |f: &zookeepr_proto::frame::Frame| match decode_client_msg(f.payload()) {
        Ok(ClientMsg::Request(r)) => (r.m, r.p),
        other => panic!("{other:?}"),
    };
    sent(rx).iter().map(decode).collect()
}

fn keeps_errors(c: &mut EnvConn) {
    c.welcome.as_mut().unwrap().features.push(ERRORS_LIST.to_owned());
}

fn changed(cleared: bool) -> Item {
    Item::Msg(DaemonMsg::Event(Event {
        seq: 1,
        body: EventBody::Errors(ErrorsChanged { cleared }),
    }))
}

/// AC-ERR-05: the core's list is read again whenever it says that it changed.
#[test]
fn a_changed_list_is_read_again() {
    let (mut c, rx, link) = live();
    keeps_errors(&mut c);
    assert_eq!(c.on_item(link, changed(false), 2), []);
    let read = last_request(&rx);
    assert_eq!((read.m.as_str(), read.p), ("errors.list", json!({})));
    let errors = vec![kept("a")];
    assert_eq!(
        c.on_item(link, ok(read.id, json!({ "errors": errors })), 3),
        [Update::Errors(errors)]
    );
    assert_eq!(c.on_item(link, changed(true), 4), [Update::ErrorsCleared]);
    assert_eq!(requests(&rx), [("errors.list".to_owned(), json!({}))]);
}

/// AC-ERR-07: the app's errors go to the core of a distro; the native core reads the app's own file. A server
/// learns nothing of them, and a core that keeps none is asked for nothing.
#[test]
fn only_a_distro_that_keeps_errors_gets_the_apps() {
    for (id, keeps, clears, takes) in [
        ("native", true, true, false),
        ("wsl:Ubuntu", true, true, true),
        ("wsl:Ubuntu", false, false, false),
        ("ssh:build", true, true, false),
    ] {
        let (mut c, rx, _) = live();
        c.spec.id = id.to_owned();
        if keeps {
            keeps_errors(&mut c);
        }
        c.clear_errors();
        let clear = clears.then(|| ("errors.clear".to_owned(), json!({})));
        assert_eq!(requests(&rx), Vec::from_iter(clear), "{id} {keeps}");
        c.send_app_errors(&[kept("a")]);
        let app = takes.then(|| ("errors.app".to_owned(), json!({"errors": [kept("a")]})));
        assert_eq!(requests(&rx), Vec::from_iter(app), "{id} {keeps}");
    }
}

/// AC-ERR-05: what the user asked for and the core refused says why, and the tab that could not be shown is free again.
#[test]
fn a_refusal_of_what_the_user_did_becomes_a_notice() {
    let (mut c, rx, link) = live();
    let refused = |c: &mut EnvConn, what: &str| {
        let id = last_request(&rx).id;
        let reply = Reply::Err(ErrorBody::new(ErrorCode::Internal, "disk full"));
        let answer = Item::Msg(DaemonMsg::Response(Response { id, reply }));
        let notice = Notice::new(NoticeKind::Error, format!("Could not {what}: disk full"));
        assert_eq!(c.on_item(link, answer, 2), [Update::Refused(notice)]);
    };
    c.show(Some("t_a"), (80, 24), |_| false);
    refused(&mut c, "show the terminal");
    assert!(!c.plan.is_attached("t_a"));
    assert!(c.resume_all());
    refused(&mut c, "resume the terminals");
    assert!(c.resume_terminal("t_a"));
    refused(&mut c, "resume the agent");
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// What `run` logs.
fn logged(run: impl FnOnce()) -> String {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, run);
    let bytes = log.0.lock().unwrap().clone();
    String::from_utf8(bytes).unwrap()
}

/// AC-ERR-07: a distro that cannot keep its copy of the app's errors adds none to them: an error there is sent to every
/// distro, which would refuse it again, without end.
#[test]
fn a_copy_that_was_not_kept_is_no_new_error() {
    let (mut c, rx, link) = live();
    c.spec.id = "wsl:Ubuntu".to_owned();
    keeps_errors(&mut c);
    let text = logged(|| {
        c.send_app_errors(&[kept("a")]);
        let id = last_request(&rx).id;
        let reply = Reply::Err(ErrorBody::new(ErrorCode::Internal, "disk full"));
        let answer = Item::Msg(DaemonMsg::Response(Response { id, reply }));
        assert_eq!(c.on_item(link, answer, 2), []);
    });
    assert!(text.contains("errors.app") && text.contains("disk full"), "{text}");
    assert!(!text.contains("ERROR"), "{text}");
}

/// AC-ERR-01, AC-ERR-04: a failed request is in the log, its text in `detail`, which is not kept; a rule the user met
/// is only a warning.
#[test]
fn a_refusal_is_logged_with_its_text_in_detail() {
    let (mut c, rx, link) = live();
    let text = logged(|| {
        for code in [ErrorCode::Internal, ErrorCode::Conflict] {
            assert!(c.resume_terminal("t_a"));
            let id = last_request(&rx).id;
            let reply = Reply::Err(ErrorBody::new(code, "acme"));
            c.on_item(link, Item::Msg(DaemonMsg::Response(Response { id, reply })), 2);
        }
    });
    let lines: Vec<&str> = text.lines().map(str::trim_start).collect();
    assert_eq!(lines.len(), 2, "{text}");
    for (line, start, message) in [
        (lines[0], "ERROR", "terminal.resume failed (internal)"),
        (lines[1], "WARN", "terminal.resume was refused (conflict)"),
    ] {
        assert!(line.starts_with(start) && line.contains(message), "{line}");
        assert!(line.contains(r#"detail="acme""#), "{line}");
    }
}
