//! M3.U4 against a real daemon: the app's confirmed close of a tab whose agent is working (the one the daemon
//! refuses as `busy` without `force`, D44, AC-CLI-25) removes the tab. The real `EnvConn` runs `core connect`
//! against an isolated instance and closes through its own `close_terminal` request.
//!
//! It drives `target/e2e/bin/` (`just e2e-build`), so it runs only with the `int-tests` feature (`just test-int`).
#![cfg(all(feature = "int-tests", any(target_os = "linux", windows)))]

use std::ffi::OsString;
use std::time::{Duration, Instant};

use zookeepr_app::conn::env::{EnvConn, EnvSpec};
use zookeepr_app::conn::{Inbox, Launch};
use zookeepr_proto::model::Shown;
use zookeepr_proto::msg::{Display, Rgb, Settings};
use zookeepr_testkit::Instance;

const PATIENCE: Duration = Duration::from_secs(20);

/// Feeds what the link delivered into `conn` until `done`.
fn pump(conn: &mut EnvConn, inbox: &Inbox, started: Instant, what: &str, done: impl Fn(&EnvConn) -> bool) {
    while !done(conn) {
        assert!(started.elapsed() < PATIENCE, "timed out waiting for {what}");
        for item in inbox.drain() {
            conn.on_item(item.link, item.item, 0);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn confirmed_close_removes_a_working_agent_tab() {
    let inst = Instance::builder().build();
    inst.start_daemon_direct();
    #[cfg(unix)]
    let argv: Vec<String> = ["sh", "-c", "printf '\\033]7501;state=working\\033\\\\'; exec sleep 600"]
        .map(String::from)
        .to_vec();
    #[cfg(windows)]
    let argv: Vec<String> = vec![
        zookeepr_testkit::instance::pwsh().to_string_lossy().into_owned(),
        "-NoProfile".into(),
        "-Command".into(),
        "[Console]::Out.Write([char]27+']7501;state=working'+[char]27+'\\'); Start-Sleep 600".into(),
    ];
    inst.project();
    let mut args = vec!["terminal", "new", "--"];
    args.extend(argv.iter().map(String::as_str));
    let created = inst.cli().args(args).run().assert_ok().clone();
    let tab = created["id"].as_str().expect("terminal id").to_owned();

    let mut launch = Launch::native(inst.zookeepr());
    launch.clear_env = true;
    launch.env = inst
        .env()
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect();
    let spec = EnvSpec {
        id: "native".into(),
        name: "Linux".into(),
        launch: Some(launch),
    };
    let display = Display {
        fg: Rgb([0xd0; 3]),
        bg: Rgb([0; 3]),
        cursor: Rgb([0xd0; 3]),
        palette: Vec::new(),
        cell: [8, 17],
        grid: [80, 24],
    };
    let mut conn = EnvConn::new(0, spec, Settings::default(), display);
    let inbox = Inbox::default();
    conn.connect(&inbox, 0).expect("start the bridge");
    let started = Instant::now();
    pump(&mut conn, &inbox, started, "the working tab", |c| {
        c.terminals
            .iter()
            .any(|t| t.id.as_str() == tab && t.status.as_ref().is_some_and(|s| s.state == Some(Shown::Working)))
    });

    assert!(conn.close_terminal(&tab), "a connected app sends the close");
    pump(&mut conn, &inbox, started, "the tab's removal", |c| {
        c.terminals.iter().all(|t| t.id.as_str() != tab)
    });
}
