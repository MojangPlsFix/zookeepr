//! What a notification does where its display or its bus is missing, or changes under it (AC-NOTIF-07, 27, 28), with the real
//! app on X11.

use std::process::{Child, Command};

use zookeepr_testkit::bus::FakeSessionBus;
use zookeepr_testkit::{Instance, PATIENCE, skip_without, wait_for};

use crate::screen::Screen;
use crate::{Run, Stdio};

/// `zookeepr-app` with `args` in `inst` and `env`.
fn app(inst: &Instance, args: &[&str], env: &[(String, String)]) -> Child {
    std::fs::create_dir_all(inst.path("config")).expect("config dir");
    std::fs::write(inst.path("config/config.toml"), "[notify]\nsound_volume = 0\n").expect("config.toml");
    let mut app: Command = inst.command(zookeepr_testkit::bin("zookeepr-app"));
    app.args(args)
        .envs(env.iter().cloned())
        .env("ZOOKEEPR_TEST_DESKTOP", "free");
    app.stdout(Stdio::null()).stderr(Stdio::null());
    app.spawn().expect("zookeepr-app")
}

/// AC-NOTIF-07: zookeepr's own notification needs no session bus.
#[test]
fn it_is_shown_without_a_session_bus() {
    let inst = Instance::builder().build();
    let screen = match Screen::start() {
        Ok(screen) => screen,
        Err(why) => return skip_without("xvfb", &why),
    };
    let run = Run::with(&inst, |inst| {
        let env = [
            ("DISPLAY".to_owned(), screen.display.clone()),
            ("DBUS_SESSION_BUS_ADDRESS".to_owned(), "unix:path=/nowhere".to_owned()),
        ];
        app(inst, &[], &env)
    });
    run.say(1);
    wait_for("the notification", PATIENCE, || screen.notices(run.app.0.id()));
}

/// AC-NOTIF-27: a monitor that is unplugged takes no notification along: without a new one they go to the other.
#[test]
fn it_leaves_a_monitor_that_is_unplugged() {
    let inst = Instance::builder().build();
    let screen = match Screen::start() {
        Ok(screen) => screen,
        Err(why) => return skip_without("xvfb", &why),
    };
    let run = Run::start(&inst, &screen);
    let pid = run.app.0.id();
    screen.work_on(1, 2);
    run.say(1);
    let left = |at: i32| {
        wait_for(&format!("the notification from {at} on"), PATIENCE, || {
            let window = screen.notices(pid)?;
            (screen.rect(window)[0] == at).then_some(())
        });
    };
    left(2_560 - 16 - 432);
    screen.unplug();
    left(1_280 - 16 - 432);
}

/// AC-NOTIF-07: one that comes to the tray while the display cannot be reached is shown by the desktop, and the app opens its
/// window once it can be.
#[test]
fn a_display_that_is_away_for_a_moment_costs_no_window() {
    let inst = Instance::builder().build();
    let bus = match FakeSessionBus::start() {
        Ok(bus) => bus,
        Err(why) => return skip_without("dbus", &why),
    };
    // Far above the numbers the other tests' servers take: nobody is there yet.
    let display = format!(":{}", 20_000 + std::process::id() % 30_000);
    let env = [("DISPLAY".to_owned(), display.clone()), bus.env()];
    let run = Run::with(&inst, |inst| app(inst, &["--background"], &env));
    run.say(1);
    wait_for("the desktop's notification", PATIENCE, || {
        (bus.notify_calls().len() == 1).then_some(())
    });
    let screen = match Screen::at(&display) {
        Ok(screen) => screen,
        Err(why) => return skip_without("xvfb", &why),
    };
    // A second launch asks the first to show itself.
    let mut second = app(&inst, &[], &env);
    assert!(second.wait().expect("the second launch").success());
    wait_for("the app's window", PATIENCE, || screen.shown());
}
