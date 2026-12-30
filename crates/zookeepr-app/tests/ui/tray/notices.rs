//! zookeepr's own notification from the tray, where the app has no window (AC-NOTIF-08, AC-NOTIF-09, AC-NOTIF-28).

use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};

use super::*;

/// It opens a window of its own, not the app's; the click on it opens the app's at the tab it is about, and nothing of it
/// is left.
#[test]
fn a_notification_from_the_tray_opens_its_tab_and_leaves_nothing() {
    let mut home = Home::new();
    let mut t = Tray::start(&home, true, TrayHost::Present);
    t.connected(&mut home);
    let work = crate::conn::add_work_project(&home.env());
    let tabs = [(); 2].map(|()| {
        let made = home.cli(&["terminal", "new", "--cwd", &work], &[]);
        made["id"].as_str().expect("terminal id").to_owned()
    });
    let own = t.cx.update(|cx| notices::get(cx)).expect("installed");
    assert!(!t.cx.update(|cx| own.read(cx).runs()));

    // The last one made is where the app would open by itself: the other first, then that.
    for tab in &tabs {
        home.cli(&["notify", "tests passed"], &[("ZOOKEEPR_TERMINAL_ID", tab)]);
        t.wait("its window", |t| t.cx.update(|cx| own.read(cx).window()).is_some());
        assert!(t.window().is_none(), "the app stays in the tray");
        assert_eq!(t.windows(), 1);
        let window = t.cx.update(|cx| own.read(cx).window()).expect("a window");
        let (button, position, modifiers) = (MouseButton::Left, point(px(200.0), px(20.0)), Modifiers::default());
        let down = MouseDownEvent {
            button,
            position,
            modifiers,
            click_count: 1,
            first_mouse: false,
        };
        let up = MouseUpEvent {
            button,
            position,
            modifiers,
            click_count: 1,
        };
        for input in [PlatformInput::MouseDown(down), PlatformInput::MouseUp(up)] {
            t.cx.update_window(window, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.dispatch_event(input, cx);
            })
            .expect("it is open");
        }
        t.wait("its tab in the app's window", |t| {
            t.window().is_some() && t.read(|r, _| r.active_tab() == Some(tab))
        });
        assert_eq!(t.windows(), 1, "the notification is gone");
        t.close_window();
        assert_eq!(t.windows(), 0);
        assert!(!t.cx.update(|cx| own.read(cx).runs()));
    }
}
