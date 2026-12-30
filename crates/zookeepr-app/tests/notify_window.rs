//! AC-NOTIF-27, AC-NOTIF-29: the window of zookeepr's own notifications as the system has it: the real app and
//! `zookeepr notify`, on Windows on the desktop the tests run on, on Linux on a private Xvfb with a private session bus.
//! It stands in the lower right corner of what the taskbar leaves, never gets the focus, not by a click either, keeps its
//! corner when its size changes, and is gone with its last notification. What stands in it is `tests/ui/notices.rs`.
//!
//! It is silent: the volume is 0.
#![cfg(any(target_os = "linux", windows))]
#![cfg_attr(windows, allow(unsafe_code))]

use std::process::{Child, Stdio};
use std::time::Duration;

use zookeepr_app::vm::notices::{GAP, LIFE_MS, MARGIN, WIDTH};
use zookeepr_testkit::{Instance, PATIENCE, wait_for};

#[cfg(target_os = "linux")]
#[path = "notify_window/linux.rs"]
mod screen;
#[cfg(windows)]
#[path = "notify_window/windows.rs"]
mod screen;

use screen::Screen;

/// `[left, top, right, bottom]` in the screen's pixels.
type Rect = [i32; 4];

/// The app, killed on drop.
struct App(Child);

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Whether `at` has the width of the notifications and ends in the corner of `work`, but for the rounding of a scale.
fn in_corner(at: Rect, work: Rect, scale: f32) -> bool {
    let device = |logical: f32| (logical * scale).round() as i32;
    let want = [
        at[2] - device(WIDTH),
        work[2] - device(MARGIN),
        work[3] - device(MARGIN),
    ];
    [at[0], at[2], at[3]].iter().zip(want).all(|(a, b)| (a - b).abs() <= 1)
}

#[test]
fn the_window_stands_in_the_corner_and_never_has_the_focus() {
    let inst = Instance::builder().build();
    let screen = match Screen::start() {
        Ok(screen) => screen,
        Err(why) => return zookeepr_testkit::skip_without("xvfb", &why),
    };
    std::fs::create_dir_all(inst.path("config")).expect("config dir");
    std::fs::write(inst.path("config/config.toml"), "[notify]\nsound_volume = 0\n").expect("config.toml");
    let mut app = inst.command(zookeepr_testkit::bin("zookeepr-app"));
    app.env("ZOOKEEPR_TEST_DESKTOP", "free");
    app.envs(screen.env()).stdout(Stdio::null()).stderr(Stdio::null());
    let app = App(app.spawn().expect("zookeepr-app"));
    let pid = app.0.id();
    inst.project();
    let tabs = [(); 3].map(|()| {
        let made = inst.cli().args(["terminal", "new"]).run().assert_ok().clone();
        made["id"].as_str().expect("terminal id").to_owned()
    });
    // The core has no one to tell until the app knows its tabs.
    let say = |tab: &str| {
        wait_for("the app to be told", PATIENCE, || {
            let cli = inst.cli();
            let told = cli
                .env("ZOOKEEPR_TERMINAL_ID", tab)
                .args(["notify", "tests passed"])
                .run();
            (told.assert_ok()["shown"] == true).then_some(())
        });
    };
    let focus = screen.focus(pid);
    say(&tabs[1]);
    let window = wait_for("the window", PATIENCE, || screen.notices(pid));
    let (work, scale) = (screen.work_area(window), screen.scale(window));
    let device = |logical: f32| (logical * scale).round() as i32;
    let high = || {
        let [_, top, _, bottom] = screen.rect(window);
        bottom - top
    };
    assert!(
        in_corner(screen.rect(window), work, scale),
        "{:?} in {work:?}",
        screen.rect(window)
    );
    screen.assert_passive(window);
    assert_eq!(screen.focus(pid), focus, "it came without the focus");

    // How high one is depends on whether the app knows its tab by then; `tests/ui/notices.rs` has the heights.
    let first = high();
    say(&tabs[2]);
    wait_for("the second one", PATIENCE, || (high() > first).then_some(()));
    let second = high() - first - device(GAP);
    assert!(
        in_corner(screen.rect(window), work, scale),
        "{:?} in {work:?}",
        screen.rect(window)
    );
    assert_eq!(screen.notices(pid), Some(window), "the same window");

    // Its cross closes one, long before its time does. A click before the new size is drawn hits nothing.
    let soon = Duration::from_millis(LIFE_MS / 4);
    let click_until = |what: &str, lowest: i32, done: &dyn Fn() -> bool| {
        wait_for(what, soon, || {
            if done() {
                return Some(());
            }
            let [left, top, right, bottom] = screen.rect(window);
            screen.click(
                window,
                right - left - device(18.0),
                bottom - top - lowest + device(22.0),
            );
            None
        });
        assert_eq!(screen.focus(pid), focus, "a click does not give it the focus");
    };
    click_until("the lower one to close", second, &|| (high() - first).abs() <= 1);
    assert!(
        in_corner(screen.rect(window), work, scale),
        "{:?} in {work:?}",
        screen.rect(window)
    );
    click_until("the window to go", first, &|| screen.notices(pid).is_none());
    screen.assert_gone(window);
}
