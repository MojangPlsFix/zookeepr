//! OS notifications end to end (M3.U9; D30, D28a): the real app (`AppDriver`, `--e2e-control stdio`) closed to the
//! tray, a fake `claude` agent going blocked, the daemon's `attention` event, the app's toast, and a click.
//!
//! - AC-TRAY-15, AC-NOTIF-08: tray-only, the blocked agent raises one toast with the `[copy]` payload (AC-TRAY-17).
//! - AC-PKG-10, AC-NOTIF-17 (Linux): the toast is one `org.freedesktop.Notifications.Notify` on the session bus (a
//!   `FakeSessionBus`) with app name `zookeepr`, the Huddle image as `app_icon` and a `default` action, and the
//!   server's `ActionInvoked(id, "default")` is the click. Windows records the toast (route `app_logo_override`: the
//!   recorded platform has no registry) and clicks it with `toast activate`.
//! - AC-TRAY-18, AC-NOTIF-09: the click opens the window on that exact tab, not the first one.
//! - M3.C1: `zookeepr notify` from a managed terminal is a toast tagged with that terminal.
//! - AC-NOTIF-22: the notification of the agent the user looked at is taken back, on Linux with `CloseNotification`; the
//!   one of another agent stays, until that agent goes on or the app does.
//! - AC-TRAY-21: after Quit, a status change raises no notification.
//! - AC-TRAY-28 to 30: the tray's menu names the blocked agent, its icon and tooltip say so, and a click on the row
//!   opens that tab, with the window closed and with it open; Settings opens the settings page from the tray.
//! - AC-TRAY-16, AC-NOTIF-07: a config of alpha 7 with `notify.os_toasts = false` stays silent.
//!
//! It drives `target/e2e/bin/` (`just e2e-build`), so it runs only with the `int-tests` feature (`just test-int`).
#![cfg(all(feature = "int-tests", any(target_os = "linux", windows)))]

use std::fs;
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::fake::Ctl;
use zookeepr_testkit::{Instance, PATIENCE, wait_for};

/// Long enough for a notification to arrive if one were raised.
const QUIET: Duration = Duration::from_millis(100);
const MSG: &str = "Allow edit to docs/PLAN.md?";

/// The tray host and notification server: a `FakeSessionBus` on Linux, the recorded platform on Windows.
#[cfg(target_os = "linux")]
struct Host(zookeepr_testkit::bus::FakeSessionBus);
#[cfg(windows)]
struct Host;

impl Host {
    #[cfg(target_os = "linux")]
    fn start() -> Host {
        Host(zookeepr_testkit::bus::FakeSessionBus::start().expect("notify_dbus needs dbus-daemon"))
    }

    #[cfg(windows)]
    fn start() -> Host {
        Host
    }

    #[cfg(target_os = "linux")]
    fn env(&self) -> Vec<(String, String)> {
        vec![self.0.env()]
    }

    #[cfg(windows)]
    fn env(&self) -> Vec<(String, String)> {
        Vec::new()
    }
}

/// An instance with fake `claude` agents that wait for control lines.
fn instance() -> Instance {
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"ctl.zkfake\"\n");
    inst.fake().script("ctl.zkfake", "wait ctl\n");
    inst
}

/// The app with its window, connected, then closed to the tray.
fn tray_only(inst: &Instance, host: &Host) -> AppDriver {
    let mut app = AppDriver::launch_env(inst, &[], &host.env());
    app.wait(json!({"path": "$.phase", "eq": "connected"}));
    app.window_close();
    app.wait(json!({"path": "$.window_open", "eq": false}));
    app
}

/// A fake `claude` agent in `<h>/src/<dir>`, a folder project (no tab outside a project): its terminal id and
/// control channel.
fn agent(inst: &Instance, dir: &str) -> (String, Ctl) {
    let cwd = inst.path(&format!("src/{dir}"));
    fs::create_dir_all(&cwd).expect("agent dir");
    inst.cli()
        .args(["project", "add", "--folder", cwd.to_str().expect("UTF-8")])
        .run()
        .assert_ok();
    let spawned = inst
        .cli()
        .args(["agent", "spawn", "claude", "--cwd", cwd.to_str().expect("UTF-8")])
        .run()
        .assert_ok()
        .clone();
    let t = spawned["terminal"]["id"].as_str().expect("terminal id").to_owned();
    let launch = wait_for("the fake launch", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t.as_str())
    });
    (t, inst.fake().ctl(launch["pid"].as_u64().expect("pid")))
}

/// The agent reports `state` (OSC 7501); waits until the daemon has it.
fn report(inst: &Instance, t: &str, ctl: &Ctl, state: &str) {
    ctl.send(&format!("emit 7501 state={state} msg=\"{MSG}\""));
    wait_for(&format!("{t} {state}"), PATIENCE, || {
        let list = inst.cli().args(["terminal", "list"]).run().assert_ok().clone();
        list.as_array()
            .into_iter()
            .flatten()
            .any(|x| x["id"] == t && x["status"]["word"] == state)
            .then_some(())
    });
}

#[test]
fn ac_tray_15_18_21_tray_only_toast_and_click_open_the_exact_tab() {
    // The bus goes before the instance checks for leaked processes.
    let inst = instance();
    let host = Host::start();
    let mut app = tray_only(&inst, &host);
    let (first, _first_ctl) = agent(&inst, "claude-a");
    let (blocked, ctl) = agent(&inst, "claude-b");
    report(&inst, &blocked, &ctl, "working");
    ctl.send(&format!("emit 7501 state=blocked msg=\"{MSG}\""));

    let state = app.wait(json!({"path": "$.toasts", "len": 1}));
    let toast = &state["toasts"][0];
    assert_eq!(toast["kind"], "blocked", "{toast}");
    assert_eq!(toast["terminal"], blocked.as_str(), "{toast}");
    assert_eq!(toast["title"], "claude-b waits for you", "{toast}");
    assert_eq!(toast["body"], MSG, "{toast}");
    let attribution = toast["attribution"].as_str().expect("attribution");
    assert!(attribution.starts_with("Claude Code · "), "{toast}");
    #[cfg(target_os = "linux")]
    {
        assert_eq!(toast["route"], "fdo_app_icon", "{toast}");
        let call = wait_for("one Notify", PATIENCE, || host.0.notify_calls().into_iter().next());
        assert_eq!(call.app_name, "zookeepr");
        assert_eq!(call.summary, "claude-b waits for you");
        assert_eq!(call.body, format!("{MSG}\n{attribution}"));
        assert!(call.actions.iter().any(|a| a == "default"), "{call:?}");
        let icon = call.app_icon.strip_prefix("file://").expect("a file URI app_icon");
        assert!(icon.ends_with("/zookeepr-toast.png"), "{icon}");
        let png = fs::read(icon).expect("the Huddle image exists");
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        // The server numbers its notifications from 1.
        host.0.invoke_action(1, "default");
    }
    #[cfg(windows)]
    {
        assert_eq!(toast["route"], "app_logo_override", "{toast}");
        app.toast_activate(toast["id"].as_str().expect("toast id"))
            .expect("toast activate");
    }

    app.wait(json!({"path": "$.window_open", "eq": true}));
    let state = app.wait(json!({"path": "$.active_tab", "eq": blocked}));
    assert_eq!(state["toasts"].as_array().map(Vec::len), Some(1), "{state:#}");
    assert_ne!(first, blocked);
    // AC-NOTIF-22: the tab shows in the focused window, so its notification goes.
    app.wait(json!({"path": "$.toasts[0].withdrawn", "eq": true}));
    #[cfg(target_os = "linux")]
    wait_for("the notification to close", PATIENCE, || {
        (host.0.closed() == [1]).then_some(())
    });

    // M3.C1: `zookeepr notify` from the other agent's terminal is a toast tagged with that terminal.
    let shown = inst
        .cli()
        .env("ZOOKEEPR_SOCKET", inst.socket().to_str().expect("UTF-8"))
        .env("ZOOKEEPR_TERMINAL_ID", first.as_str())
        .args(["notify", "build done", "--title", "CI"])
        .run()
        .assert_ok()
        .clone();
    assert_eq!(shown, json!({"shown": true}));
    let state = app.wait(json!({"path": "$.toasts", "len": 2}));
    let toast = &state["toasts"][1];
    assert_eq!(
        (&toast["kind"], &toast["terminal"], &toast["title"], &toast["body"]),
        (&json!("notify"), &json!(first), &json!("CI"), &json!("build done")),
        "{toast}"
    );
    // Attributed to the terminal it came from, in its own project.
    let attribution = toast["attribution"].as_str().expect("attribution");
    assert!(attribution.starts_with("Claude Code · claude-a"), "{toast}");
    #[cfg(target_os = "linux")]
    {
        let call = wait_for("a second Notify", PATIENCE, || host.0.notify_calls().get(1).cloned());
        assert_eq!(
            (call.summary.as_str(), call.body.as_str()),
            ("CI", format!("build done\n{attribution}").as_str())
        );
    }

    // AC-NOTIF-22: nobody looked at that one, so it stands. A third agent asks and goes on by itself.
    let (third, third_ctl) = agent(&inst, "claude-d");
    report(&inst, &third, &third_ctl, "working");
    report(&inst, &third, &third_ctl, "blocked");
    app.wait(json!({"path": "$.toasts", "len": 3}));
    report(&inst, &third, &third_ctl, "working");
    let state = app.wait(json!({"path": "$.toasts[2].withdrawn", "eq": true}));
    assert_eq!(state["toasts"][1]["withdrawn"], false, "{state:#}");

    // AC-TRAY-21: without the app no status change raises a notification.
    app.leave();
    // A terminal that never raised one: the daemon limits attention per terminal (5 s), so re-blocking `blocked`
    // would be quiet with the app running too.
    let (fresh, fresh_ctl) = agent(&inst, "claude-c");
    report(&inst, &fresh, &fresh_ctl, "working");
    report(&inst, &fresh, &fresh_ctl, "blocked");
    std::thread::sleep(QUIET);
    assert_eq!(
        inst.daemon().core_status()["app_attached"],
        false,
        "no app is left to show a toast"
    );
    #[cfg(target_os = "linux")]
    {
        assert_eq!(host.0.notify_calls().len(), 3, "no Notify after Quit");
        // AC-NOTIF-22: the one that stood went with the app.
        assert_eq!(host.0.closed(), [1, 3, 2]);
    }
}

#[test]
fn ac_tray_16_a_config_that_had_them_off_stays_silent() {
    let inst = instance();
    let host = Host::start();
    let config = inst.path("config");
    fs::create_dir_all(&config).expect("config dir");
    fs::write(config.join("config.toml"), "[notify]\nos_toasts = false\n").expect("config.toml");
    let mut app = tray_only(&inst, &host);
    let (blocked, ctl) = agent(&inst, "claude-b");
    report(&inst, &blocked, &ctl, "working");
    report(&inst, &blocked, &ctl, "blocked");
    app.wait(json!({"path": "$.attention", "len": 1}));
    // What a program says is told at once, an agent that asks only after a while (AC-NOTIF-26).
    inst.cli()
        .env("ZOOKEEPR_SOCKET", inst.socket().to_str().expect("UTF-8"))
        .env("ZOOKEEPR_TERMINAL_ID", blocked.as_str())
        .args(["notify", "build done"])
        .run()
        .assert_ok();
    // The daemon sends its events in order: once the app shows a later change, it has handled this one's `notify`.
    report(&inst, &blocked, &ctl, "working");
    app.wait(json!({"path": "$.attention", "len": 0}));
    let state: Value = app.query();
    assert_eq!(state["toasts"], json!([]), "{state:#}");
    #[cfg(target_os = "linux")]
    assert_eq!(host.0.notify_calls(), [], "no Notify");
}

/// AC-NOTIF-08 at a login start: the app started tray-only (`--background`, no window ever shown) raises the toast
/// of a blocked agent, and its click opens the window on that tab.
#[test]
fn login_start_toasts_before_any_window() {
    let inst = instance();
    let host = Host::start();
    let mut app = AppDriver::launch_env(&inst, &["--background"], &host.env());
    let state = app.wait(json!({"path": "$.phase", "eq": "connected"}));
    assert_eq!(state["window_open"], false, "{state:#}");
    let (blocked, ctl) = agent(&inst, "claude-b");
    report(&inst, &blocked, &ctl, "working");
    report(&inst, &blocked, &ctl, "blocked");
    let state = app.wait(json!({"path": "$.toasts", "len": 1}));
    let toast = &state["toasts"][0];
    assert_eq!(
        (&toast["kind"], &toast["terminal"]),
        (&json!("blocked"), &json!(blocked)),
        "{toast}"
    );
    assert_eq!(state["window_open"], false, "{state:#}");
    app.toast_activate(toast["id"].as_str().expect("toast id"))
        .expect("toast activate");
    app.wait(json!({"path": "$.window_open", "eq": true}));
    app.wait(json!({"path": "$.active_tab", "eq": blocked}));
}

/// Waits until the settings page is drawn, or gone.
fn settings_page(app: &mut AppDriver, open: bool) {
    wait_for(&format!("the settings page: {open}"), PATIENCE, || {
        let ids = app.query()["ids"].to_string();
        (ids.contains("\"settings.page\"") == open).then_some(())
    });
}

/// Clicks the tray menu's row `label`: on Linux in the real menu on the bus, on Windows in the recorded one.
fn click_row(app: &mut AppDriver, host: &Host, label: &str) {
    #[cfg(target_os = "linux")]
    {
        let _ = &app;
        let name = wait_for("the item to register", PATIENCE, || {
            host.0.registrations().first().cloned()
        });
        wait_for(&format!("the row {label}"), PATIENCE, || {
            host.0
                .menu(&name)
                .iter()
                .any(|(_, l)| l.as_deref() == Some(label))
                .then_some(())
        });
        host.0.click(&name, label);
    }
    #[cfg(windows)]
    {
        let _ = host;
        app.tray_row(label);
    }
}

/// AC-TRAY-28, AC-TRAY-29, AC-TRAY-30: tray-only, the menu, the dot and the tooltip follow the agents; a click on an
/// agent's row opens the window on that exact tab, and with the window open it goes there from another tab and from the
/// settings, which open from the tray too.
#[test]
fn ac_tray_30_a_row_opens_its_tab_and_settings_open_from_the_tray() {
    let inst = instance();
    let host = Host::start();
    let mut app = tray_only(&inst, &host);
    let (first, first_ctl) = agent(&inst, "claude-a");
    let (blocked, ctl) = agent(&inst, "claude-b");
    report(&inst, &first, &first_ctl, "working");
    report(&inst, &blocked, &ctl, "working");
    let state = app.wait(json!({"path": "$.tray_menu[0]", "eq": "2 working"}));
    assert_eq!(state["tray"]["attention"], false, "{state:#}");
    report(&inst, &blocked, &ctl, "blocked");
    let state = app.wait(json!({"path": "$.tray.attention", "eq": true}));
    assert_eq!(
        state["tray"]["tooltip"], "zookeepr · 1 waits for you · 1 working",
        "{state:#}"
    );
    let row = state["tray_menu"][0].as_str().expect("a row").to_owned();
    assert!(row.starts_with("Claude Code · claude-b"), "{state:#}");
    let rest: Vec<&str> = state["tray_menu"].as_array().expect("rows")[1..]
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let want = [
        "1 working",
        "-",
        "Open zookeepr",
        "Open settings",
        "-",
        "Quit zookeepr (stops terminals)",
    ];
    assert_eq!(rest, want, "{state:#}");

    click_row(&mut app, &host, "Open settings");
    app.wait(json!({"path": "$.window_open", "eq": true}));
    settings_page(&mut app, true);
    app.window_close();
    app.wait(json!({"path": "$.window_open", "eq": false}));

    click_row(&mut app, &host, &row);
    app.wait(json!({"path": "$.window_open", "eq": true}));
    app.wait(json!({"path": "$.active_tab", "eq": blocked}));
    // Reading it does not answer it: the row stays, and leads back from another place.
    click_row(&mut app, &host, "Open settings");
    settings_page(&mut app, true);
    click_row(&mut app, &host, &row);
    settings_page(&mut app, false);
    let state = app.wait(json!({"path": "$.active_tab", "eq": blocked}));
    assert_eq!(state["window_open"], true, "{state:#}");
}
