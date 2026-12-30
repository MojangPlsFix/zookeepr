//! Where the app's own window opens on X11, over two monitors of one screen: where it was, on whichever that was, and in sight
//! when that one is gone. The rules are `placement` in `vm/ui_state.rs`; this is what GPUI's display lets them see.

use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt as _, EventMask, Window};
use zookeepr_app::ui::window::StdUiFs;
use zookeepr_app::vm::ui_state::{UiState, UiStore, WindowGeometry};
use zookeepr_testkit::{Instance, PATIENCE, wait_for};

use crate::screen::{MONITORS, Screen};
use crate::{App, Stdio};

/// What the app does with a window saved at (1400, 80), 800 x 600: its left edge, and whether it asked for a maximized one.
fn opens(monitors: usize, maximized: bool) -> Result<(i32, bool), String> {
    let inst = Instance::builder().build();
    let screen = Screen::with(&MONITORS[..monitors])?;
    let saved = UiState {
        window: Some(WindowGeometry {
            x: 1_400,
            y: 80,
            w: 800,
            h: 600,
            maximized,
        }),
        ..UiState::default()
    };
    UiStore::new(Box::new(StdUiFs), &inst.path("state"), std::process::id())
        .save(&saved, 0)
        .expect("ui.json");
    let watch = ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY);
    let watched = screen.x.change_window_attributes(screen.root, &watch);
    watched.expect("the root window").check().expect("the root window");
    let mut app = inst.command(zookeepr_testkit::bin("zookeepr-app"));
    app.envs(screen.env()).stdout(Stdio::null()).stderr(Stdio::null());
    let _app = App(app.spawn().expect("zookeepr-app"));

    // GPUI has small windows of its own, for the clipboard.
    let (mut shown, mut asked) = (None::<Window>, false);
    let wanted = screen.atom("_NET_WM_STATE_MAXIMIZED_VERT");
    let window = wait_for("the window", PATIENCE, || {
        while let Some(event) = screen.x.poll_for_event().expect("X11 events") {
            match event {
                Event::MapNotify(ev) if screen.rect(ev.window)[2] - screen.rect(ev.window)[0] > 400 => {
                    shown = Some(ev.window);
                }
                Event::ClientMessage(ev) => asked |= ev.data.as_data32().contains(&wanted),
                _ => {}
            }
        }
        // It asks for that before it shows.
        shown.filter(|_| asked || !maximized || monitors == 1)
    });
    // The core it starts is there to be stopped.
    inst.project();
    Ok((screen.rect(window)[0], asked))
}

#[test]
fn the_window_opens_on_the_monitor_it_was_on() {
    for (monitors, maximized, left, asks) in [
        (2, false, 1_400, false),
        (2, true, 1_400, true),
        // Its monitor is gone: in the middle of the one that is there, and not maximized over what nobody chose.
        (1, false, 240, false),
        (1, true, 240, false),
    ] {
        let (at, asked) = match opens(monitors, maximized) {
            Ok(opened) => opened,
            Err(why) => return zookeepr_testkit::skip_without("xvfb", &why),
        };
        // GPUI's X11 windows are 2 px or 4 px further right than told.
        assert!(
            (left..=left + 4).contains(&at),
            "{monitors} monitors, maximized {maximized}: at {at}"
        );
        assert_eq!(asked, asks, "{monitors} monitors, maximized {maximized}");
    }
}
