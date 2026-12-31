//! AC-NOTIF-27, AC-NOTIF-29: the window of zookeepr's own notifications as the system has it: the real app and
//! `zookeepr notify`, on Windows on the desktop the tests run on, on Linux on a private Xvfb with a private session bus.
//! It stands in the lower right corner of what the taskbar leaves of the display he works on, never gets the focus, not by a click either, keeps its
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

#[cfg(target_os = "linux")]
#[path = "notify_window/held.rs"]
mod held;
#[cfg(target_os = "linux")]
#[path = "notify_window/loss.rs"]
mod loss;
#[cfg(target_os = "linux")]
#[path = "notify_window/place.rs"]
mod place;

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

/// The app over a core with four terminals.
struct Run<'a> {
    app: App,
    tabs: [String; 4],
    inst: &'a Instance,
}

impl Run<'_> {
    fn start<'a>(inst: &'a Instance, screen: &Screen) -> Run<'a> {
        std::fs::create_dir_all(inst.path("config")).expect("config dir");
        std::fs::write(inst.path("config/config.toml"), "[notify]\nsound_volume = 0\n").expect("config.toml");
        let mut app = inst.command(zookeepr_testkit::bin("zookeepr-app"));
        app.env("ZOOKEEPR_TEST_DESKTOP", "free");
        app.envs(screen.env()).stdout(Stdio::null()).stderr(Stdio::null());
        Run::with(inst, |_| app.spawn().expect("zookeepr-app"))
    }

    fn with<'a>(inst: &'a Instance, app: impl FnOnce(&Instance) -> Child) -> Run<'a> {
        let app = App(app(inst));
        inst.project();
        let tabs = [(); 4].map(|()| {
            let made = inst.cli().args(["terminal", "new"]).run().assert_ok().clone();
            made["id"].as_str().expect("terminal id").to_owned()
        });
        Run { app, tabs, inst }
    }

    /// A program in the terminal `tab` says something. The first may be the one in view.
    fn say(&self, tab: usize) {
        // The core has no one to tell until the app knows its tabs.
        wait_for("the app to be told", PATIENCE, || {
            let cli = self.inst.cli().env("ZOOKEEPR_TERMINAL_ID", &self.tabs[tab]);
            let told = cli.args(["notify", "tests passed"]).run();
            (told.assert_ok()["shown"] == true).then_some(())
        });
    }
}

/// The new one comes on the display he works on then, and brings those that stand along; none moves without it.
#[test]
fn it_comes_where_he_works() {
    // The last to go: it looks for what is left running.
    let inst = Instance::builder().build();
    let screen = match Screen::start() {
        Ok(screen) => screen,
        Err(why) => return zookeepr_testkit::skip_without("xvfb", &why),
    };
    let run = Run::start(&inst, &screen);
    let pid = run.app.0.id();
    // With one display, as a runner of Windows has it, nothing moves.
    let last = screen.displays() - 1;
    let (mut old, mut high) = (None, 0);
    for (n, (tab, display)) in [(1, last), (2, 0), (3, last)].into_iter().enumerate() {
        screen.work_on(display, n);
        if let Some((window, at)) = old {
            assert_eq!(screen.rect(window), at, "nothing new came");
        }
        run.say(tab);
        let work = screen.work_of(display);
        let window = wait_for(&format!("one more on display {display}"), PATIENCE, || {
            let window = screen.notices(pid)?;
            let at = screen.rect(window);
            let more = f64::from(at[3] - at[1]) / f64::from(screen.scale(window)) > f64::from(high) + 1.0;
            (more && in_corner(at, work, screen.scale(window))).then_some(window)
        });
        if let Some((old, _)) = old.filter(|(old, _)| *old != window) {
            screen.assert_gone(old);
        }
        let at = screen.rect(window);
        high = ((at[3] - at[1]) as f32 / screen.scale(window)).round() as i32;
        old = Some((window, at));
    }
}

#[test]
fn the_window_stands_in_the_corner_and_never_has_the_focus() {
    // The last to go: it looks for what is left running.
    let inst = Instance::builder().build();
    let screen = match Screen::start() {
        Ok(screen) => screen,
        Err(why) => return zookeepr_testkit::skip_without("xvfb", &why),
    };
    let run = Run::start(&inst, &screen);
    let pid = run.app.0.id();
    let focus = screen.focus(pid);
    run.say(1);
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
    run.say(2);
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

/// AC-NOTIF-28: a pointer that only crosses a notification does not hold it.
#[cfg(windows)]
#[test]
fn a_pointer_that_crosses_it_does_not_hold_it() {
    // The last to go: it looks for what is left running.
    let inst = Instance::builder().build();
    let screen = Screen::start().expect("a desktop");
    let run = Run::start(&inst, &screen);
    let pid = run.app.0.id();
    run.say(1);
    let window = wait_for("the window", PATIENCE, || screen.notices(pid));
    screen.cross(window);
    let soon = Duration::from_millis(LIFE_MS) + Duration::from_secs(4);
    wait_for("the end of its time", soon, || {
        screen.notices(pid).is_none().then_some(())
    });
}
