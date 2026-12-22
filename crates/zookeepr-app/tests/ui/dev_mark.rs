//! The dev build's mark (user decision 2026-12-22): the window title and the panel head of a marked app, and neither
//! on an app nothing marked, although every test here runs with its own `ZOOKEEPR_HOME`.

use zookeepr_app::ui::window::window_options;
use zookeepr_app::vm::{dev_mark::DevMark, ui_state::UiState};

use crate::conn::{App, Home};

/// The initial window title, the title the window follows, and whether the panel head shows the label.
fn shown(app: &mut App) -> (String, Option<String>, bool) {
    let initial = app.driver.cx.update(|cx| {
        let bar = window_options(&UiState::default(), cx).titlebar.expect("titlebar");
        bar.title.expect("title").to_string()
    });
    let title = app.read(|r, cx| r.title(cx));
    let label = !app.driver.capture().ids_matching("panel.head.dev").is_empty();
    (initial, title, label)
}

/// AC-TRAY-27.
#[test]
fn ac_tray_27_only_a_marked_app_says_dev() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    assert_eq!(shown(&mut app), ("zookeepr".into(), Some("zookeepr".into()), false));
    app.driver.cx.update(|cx| cx.set_global(DevMark(true)));
    let (window, root) = (app.driver.window, app.root.clone());
    app.driver
        .cx
        .update_window(window, |_, _, cx| root.update(cx, |_, cx| cx.notify()))
        .expect("redraw");
    assert_eq!(
        shown(&mut app),
        ("DEV · zookeepr".into(), Some("DEV · zookeepr".into()), true)
    );
}
