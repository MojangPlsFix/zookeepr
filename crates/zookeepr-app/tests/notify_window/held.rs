//! AC-CONFIG-27: a key held on a real X11 screen repeats as one press (`PATCHES.md`, "a held key says so on X11"). Here for the
//! screen and the app of this file; the hands on the page are in `tests/ui/settings/hands.rs`.

use std::process::Stdio;
use std::time::Duration;

use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    ChangeWindowAttributesAux, ConnectionExt as _, EventMask, InputFocus, KEY_PRESS_EVENT, KEY_RELEASE_EVENT,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use zookeepr_testkit::{Instance, PATIENCE, wait_for};

use crate::App;
use crate::screen::Screen;

/// Key codes of the server's own keyboard.
const ESCAPE: u8 = 9;
const TAB: u8 = 23;
const ENTER: u8 = 36;
const CTRL: u8 = 37;
const SHIFT: u8 = 50;
const DELETE: u8 = 119;
const P: u8 = 33;
const NINE: u8 = 18;
/// `variables`
const WORD: [u8; 9] = [55, 38, 27, 31, 38, 56, 46, 26, 39];

fn key(screen: &Screen, down: bool, code: u8) {
    let event = if down { KEY_PRESS_EVENT } else { KEY_RELEASE_EVENT };
    let sent = screen.x.xtest_fake_input(event, code, 0, screen.root, 0, 0, 0);
    sent.expect("a key").check().expect("a key");
}

fn press(screen: &Screen, codes: &[u8]) {
    codes.iter().for_each(|code| key(screen, true, *code));
    codes.iter().rev().for_each(|code| key(screen, false, *code));
}

#[test]
fn a_held_key_is_one_press_on_x11() {
    // The last to go: it looks for what is left running.
    let inst = Instance::builder().build();
    let screen = match Screen::start() {
        Ok(screen) => screen,
        Err(why) => return zookeepr_testkit::skip_without("xvfb", &why),
    };
    let names = (0..40).map(|n| format!("V{n:02} = \"{n}\"\n"));
    let text = format!("[variables]\n{}", names.collect::<String>());
    let file = inst.path("config/config.toml");
    std::fs::create_dir_all(inst.path("config")).expect("config dir");
    std::fs::write(&file, &text).expect("config.toml");
    let mut app = inst.command(zookeepr_testkit::bin("zookeepr-app"));
    app.envs(screen.env()).stdout(Stdio::null()).stderr(Stdio::null());
    let _app = App(app.spawn().expect("zookeepr-app"));
    let window = wait_for("the app's window", PATIENCE, || screen.shown());

    // This client hears the window's keys too, and with that how often the server repeats one.
    let hears = ChangeWindowAttributesAux::new().event_mask(EventMask::KEY_PRESS);
    let set = screen.x.change_window_attributes(window, &hears);
    set.expect("the keys").check().expect("the keys");
    let repeats = |code: u8| {
        let mut heard = 0;
        wait_for("the repeats", PATIENCE, || {
            while let Some(event) = screen.x.poll_for_event().expect("the server") {
                heard += usize::from(matches!(event, Event::KeyPress(press) if press.detail == code));
            }
            (heard > 15).then_some(())
        });
    };

    let read = || std::fs::read_to_string(&file).expect("config.toml");
    // The value of one that was typed on after the key came up: by then all of its presses were handled.
    let typed = || (0..40).any(|n| read().contains(&format!("V{n:02} = \"{n}9\"")));
    // Until the app takes keys and has the page: before that these lead nowhere.
    wait_for("a variable to go", PATIENCE, || {
        let focus = screen
            .x
            .set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME);
        focus.expect("the focus").check().expect("the focus");
        press(&screen, &[ESCAPE]);
        press(&screen, &[CTRL, SHIFT, P]);
        WORD.iter().for_each(|code| press(&screen, &[*code]));
        press(&screen, &[ENTER]);
        while screen.x.poll_for_event().expect("the server").is_some() {}
        key(&screen, true, DELETE);
        repeats(DELETE);
        key(&screen, false, DELETE);
        // The window of the next variable, and in it from the name to the value.
        let edits = [ENTER, TAB, NINE, ENTER];
        edits.iter().for_each(|code| press(&screen, &[*code]));
        (0..40)
            .any(|_| {
                std::thread::sleep(Duration::from_millis(50));
                typed()
            })
            .then_some(())
    });
    assert_eq!(read().matches("\nV").count(), 39, "{}", read());
}
