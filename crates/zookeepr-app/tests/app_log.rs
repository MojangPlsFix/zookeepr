//! `app.log` (M1.D2, AC-PERSIST-19 app part): a bridge's stderr lines land in `<state>/app.log` prefixed
//! `bridge[<env>]`. One test per binary: it owns the process's global subscriber.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use zookeepr_app::applog::{self, LOG_FILE};
use zookeepr_app::conn::{Inbox, Item, Launch, Link};

/// A fake `core connect` that writes one stderr line (then, on Unix, a blank one) and exits without a frame.
fn fake_bridge() -> Launch {
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        ("cmd", &["/d", "/c", "1>&2 echo boom: no core"])
    } else {
        ("/bin/sh", &["-c", "printf 'boom: no core\\r\\n\\n' >&2"])
    };
    let mut launch = Launch::native(PathBuf::from(program));
    launch.label = "Ubuntu-24.04".to_owned();
    launch.args = args.iter().map(OsString::from).collect();
    launch.zookeepr = None;
    launch
}

#[test]
fn bridge_stderr_lines_reach_app_log_with_their_env() {
    let state = std::env::temp_dir().join(format!("zk-app-log-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&state);
    applog::init(&state, None).expect("init app.log");
    tracing::info!("app-log-sentinel");

    let inbox = Inbox::default();
    let link = Link::spawn(&fake_bridge(), &inbox, 0, 1).expect("spawn the fake bridge");
    let batch = zookeepr_testkit::wait_for("the bridge's end", Duration::from_secs(10), || {
        Some(inbox.drain()).filter(|batch| !batch.is_empty())
    });
    assert!(
        matches!(&batch[..], [item] if matches!(item.item, Item::Ended(_))),
        "{batch:?}"
    );
    drop(link);

    let path = state.join(LOG_FILE);
    let text = zookeepr_testkit::wait_for("the bridge line in app.log", Duration::from_secs(10), || {
        let text = std::fs::read_to_string(&path).ok()?;
        text.contains("bridge[Ubuntu-24.04]").then_some(text)
    });
    assert!(text.contains("app-log-sentinel"), "{text}");
    let bridge: Vec<&str> = text.lines().filter(|l| l.contains("bridge[")).collect();
    assert_eq!(bridge.len(), 1, "the blank line is dropped: {text}");
    assert!(
        bridge[0].contains(" WARN ") && bridge[0].ends_with(" bridge: bridge[Ubuntu-24.04] boom: no core"),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(&state);
}
