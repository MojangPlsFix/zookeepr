//! The category `Notifications`: which there are, and the sounds, each heard as it is chosen (AC-CONFIG-23); and what
//! is shown and heard for the end of a long command (AC-NOTIF-23 to AC-NOTIF-25).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use serde_json::json;
use zookeepr_app::conn::Item;
use zookeepr_app::ui::root::{Sounds, Toasts};
use zookeepr_app::vm::attention::{Order, Route, Toast};
use zookeepr_app::vm::sounds::{From, Moment, Play, SOUNDS};
use zookeepr_proto::msg::{DaemonMsg, Event};

use super::*;

type Heard = Rc<RefCell<Vec<Play>>>;

/// What the app plays from now on, in place of the computer's loudspeakers.
fn listen(d: &mut Driver) -> Heard {
    let heard = Heard::default();
    let play = heard.clone();
    d.cx.update(|cx| Sounds::install(cx, Box::new(move |sound| play.borrow_mut().push(sound))));
    heard
}

/// The ids of what was heard since the last call, each with its volume and whether the user tried it.
fn heard(sounds: &Heard) -> Vec<(&'static str, u8, bool)> {
    let taken = std::mem::take(&mut *sounds.borrow_mut());
    let name = |play: Play| {
        let From::Ours(wav) = play.from else { panic!("{play:?}") };
        let sound = SOUNDS
            .iter()
            .find(|sound| std::ptr::eq(sound.wav, wav))
            .expect("one of ours");
        (sound.id, play.volume, play.tried)
    };
    taken.into_iter().map(name).collect()
}

fn toasts(d: &mut Driver) -> Rc<RefCell<Vec<Toast>>> {
    let shown: Rc<RefCell<Vec<Toast>>> = Rc::default();
    let record = shown.clone();
    let platform = move |order| {
        if let Order::Show(toast) = order {
            record.borrow_mut().push(*toast);
        }
    };
    d.cx.update(|cx| Toasts::install(cx, Route::FdoAppIcon, Box::new(platform)));
    shown
}

/// The core tells that `command` ended in the tab `tab` after 252 s.
fn ended(d: &mut Driver, tab: &str, command: &str, code: i32) {
    let event = json!({
        "seq": 90_000, "ev": "command_ended",
        "terminal": tab, "command": command, "ms": 252_000, "code": code,
    });
    let event: Event = serde_json::from_value(event).expect("an event");
    d.deliver(Item::Msg(DaemonMsg::Event(event)));
}

const ASKS: &str = "settings.control:notify.sound_asks";
const PLAY: &str = "settings.play:notify.sound_asks";
const LIST: &str = "settings.options";

/// Whether a list is open.
fn listed(d: &mut Driver) -> bool {
    let listed = d.capture().has_id(LIST);
    assert_eq!(
        listed,
        read(d, |root, cx| root
            .settings()
            .is_some_and(|page| page.read(cx).choosing()))
    );
    listed
}

/// AC-CONFIG-23: choosing one uses it and plays it once, moving through the list plays nothing, and the button beside it
/// plays the one in use.
#[test]
fn ac_config_23_a_sound_is_heard_as_it_is_chosen() {
    case(
        "ac_config_23_a_sound_is_heard_as_it_is_chosen",
        Some("AC-CONFIG-23"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = scene("s-rail-settings");
            let sounds = listen(&mut d);
            go_to(&mut d, "Notifications", ASKS);
            assert_eq!(label(&mut d, ASKS), "Owl");
            d.keys("enter");
            assert!(listed(&mut d) && pal::palette(&mut d).is_none());
            d.keys("up up down");
            assert_eq!((heard(&sounds), file(&mut d).text().as_str()), (vec![], ""));
            d.keys("enter");
            assert!(!listed(&mut d) && on(&mut d, ASKS));
            assert_eq!(heard(&sounds), [("gecko", 100, true)]);
            assert_eq!(file(&mut d).text(), "[notify]\nsound_asks = \"gecko\"\n");
            assert_eq!(label(&mut d, ASKS), "Gecko");

            d.click(PLAY);
            d.keys("enter");
            assert_eq!(heard(&sounds), [("gecko", 100, true); 2]);

            // Without a sound there is nothing to play.
            d.click(ASKS);
            d.keys("n enter");
            assert_eq!((label(&mut d, ASKS).as_str(), heard(&sounds)), ("None", vec![]));
            assert!(d.layout().ids_matching(PLAY)[0].disabled);
            d.click(PLAY);
            assert_eq!(heard(&sounds), []);

            const VOLUME: &str = "settings.control:notify.sound_volume";
            go_to(&mut d, "Notifications", VOLUME);
            d.keys("enter ctrl-a");
            d.type_text("40");
            d.keys("enter");
            assert_eq!(label(&mut d, VOLUME), "40%");
            assert_eq!(heard(&sounds), [("zookeepers-keys", 40, true)]);
        },
    );
}

/// AC-CONFIG-25: the mouse chooses, and what closes the list without choosing; nothing below it reacts.
#[test]
fn ac_config_25_the_mouse_and_what_closes_the_list() {
    case(
        "ac_config_25_the_mouse_and_what_closes_the_list",
        Some("AC-CONFIG-25"),
        "s-rail-settings",
        "interact",
        || {
            const SWITCH: &str = "settings.control:notify.commands";
            let mut d = scene("s-rail-settings");
            show(&mut d, "Notifications");
            d.click(ASKS);
            assert!(listed(&mut d) && on(&mut d, ASKS));
            d.click("settings.option:1");
            assert!(!listed(&mut d) && on(&mut d, ASKS));
            assert_eq!(label(&mut d, ASKS), "Giraffe");
            let saved = file(&mut d).text();

            // A press elsewhere closes it and does nothing else; one on the field too.
            for id in [SWITCH, "settings.category:Log", "settings.close", ASKS] {
                d.click(ASKS);
                assert!(listed(&mut d), "{id}");
                let before = d.capture().bounds_of("settings.body");
                d.wheel(SWITCH, -100.0);
                assert_eq!(d.capture().bounds_of("settings.body"), before);
                d.click(id);
                assert!(open(&mut d) && !listed(&mut d) && on(&mut d, ASKS), "{id}");
            }
            // Escape closes the list alone, Tab goes on from its field.
            d.keys("enter down escape");
            assert!(open(&mut d) && !listed(&mut d) && on(&mut d, ASKS));
            d.keys("enter down tab");
            assert!(!listed(&mut d) && on(&mut d, PLAY));
            d.keys("shift-tab enter shift-tab");
            assert!(!listed(&mut d) && !on(&mut d, ASKS) && open(&mut d));
            // A side pane that moves its field away.
            for pane in ["ctrl-shift-b", "ctrl-shift-b", "ctrl-shift-g"] {
                d.click(ASKS);
                assert!(listed(&mut d));
                d.keys(pane);
                d.layout();
                assert!(open(&mut d) && !listed(&mut d), "{pane}");
            }
            d.keys("ctrl-shift-g");
            // What opens over the page takes it away.
            d.click(ASKS);
            d.keys("ctrl-shift-p");
            assert!(pal::palette(&mut d).is_some() && !listed(&mut d));
            d.keys("escape");
            assert!(on(&mut d, ASKS));
            assert_eq!(file(&mut d).text(), saved, "nothing was chosen");
        },
    );
}

/// AC-CONFIG-25: in a low window and at twice the scale too the list is in the window, the marked entry in view, and a
/// long one scrolls with the wheel.
fn list_fits(name: &str, windows: &[((f32, f32), f32)]) {
    case(
        name,
        Some("AC-CONFIG-25"),
        "s-rail-settings",
        "layout, interact",
        || {
            let text = include_str!("../../../../../docs/ui/ui-spec.toml");
            let sizes: toml::Table = text.parse().expect("the spec");
            let spec = |key: &str| {
                ["select", "menu"]
                    .into_iter()
                    .find_map(|of| sizes["metrics"][of].get(key))
                    .and_then(toml::Value::as_integer)
                    .expect("a length") as f32
            };
            for &((w, h), scale) in windows {
                let mut d = Scenario::new("s-rail-settings")
                    .size(w, h)
                    .scale(scale)
                    .backend(Backend::NoGpu)
                    .open();
                for moment in Moment::ALL {
                    let what = format!("{moment:?} {w}x{h} at {scale}");
                    let id = format!("settings.control:{}", moment.path());
                    go_to(&mut d, "Notifications", &id);
                    d.capture();
                    d.keys("enter");
                    let shot = d.capture();
                    let (list, field) = (shot.bounds_of(LIST), shot.bounds_of(&id));
                    assert!(list.x >= 0.0 && list.y >= 0.0, "{what}: {list:?}");
                    assert!(list.right() <= w && list.bottom() <= h, "{what}: {list:?}");
                    assert!(list.h >= 3.0 * spec("row_height"), "{what}: {list:?}");
                    assert!((field.w - spec("width")).abs() < 0.1, "{what}: {field:?}");
                    assert!((list.w - spec("list_width")).abs() < 0.1, "{what}: {list:?}");
                    assert!(list.h <= spec("list_max_height") + 0.1, "{what}: {list:?}");
                    let apart = (list.y - field.bottom()).abs() < 0.6 || (list.bottom() - field.y).abs() < 0.6;
                    assert!(apart, "{what}: {list:?} at {field:?}");
                    d.keys("end");
                    let last = format!("settings.option:{}", SOUNDS.len() + 1);
                    let shot = d.capture();
                    let row = shot.bounds_of(&last);
                    assert!(
                        row.y >= list.y - 1.0 && row.bottom() <= list.bottom() + 1.0,
                        "{what}: {row:?}"
                    );
                    d.wheel(LIST, 2_000.0);
                    let first = d.capture().bounds_of("settings.option:0");
                    assert!(first.y >= list.y - 1.0, "{what}: {first:?}");
                    d.keys("escape");
                }
            }
        },
    );
}

#[test]
fn ac_config_25_the_list_fits_a_large_and_a_low_window() {
    list_fits(
        "ac_config_25_the_list_fits_a_large_and_a_low_window",
        &[((1280.0, 800.0), 1.0), ((640.0, 360.0), 1.0)],
    );
}

#[test]
fn ac_config_25_the_list_fits_a_narrow_window_and_twice_the_scale() {
    list_fits(
        "ac_config_25_the_list_fits_a_narrow_window_and_twice_the_scale",
        &[((640.0, 360.0), 2.0), ((420.0, 360.0), 1.0)],
    );
}

#[test]
fn a_long_command_is_told_and_heard() {
    case("a_long_command_is_told_and_heard", None, "c3-main", "interact", || {
        let mut d = scene("c3-main");
        let (sounds, shown) = (listen(&mut d), toasts(&mut d));
        crate::stat::focus(&mut d);
        let tab = read(&mut d, |root, _| root.active_tab().map(str::to_owned)).expect("a tab");
        let other = "t_elsewhere";
        let taken = |shown: &Rc<RefCell<Vec<Toast>>>| {
            let toasts = std::mem::take(&mut *shown.borrow_mut());
            let read = toasts.into_iter().map(|toast| (toast.title, toast.body, toast.silent));
            read.collect::<Vec<_>>()
        };

        // The tab in view tells nothing; another one does. The desktop makes its own sound where it was chosen.
        edit(&mut d, "[notify]\nshow = \"system\"\n");
        ended(&mut d, &tab, "make", 0);
        assert_eq!(taken(&shown), []);
        ended(&mut d, other, "make", 0);
        let worked = |silent| [("✓ make".to_owned(), "Worked, took 4 min 12 s".to_owned(), silent)];
        assert_eq!((taken(&shown).as_slice(), heard(&sounds)), (&worked(false)[..], vec![]));

        // Without a place for zookeepr's own the desktop shows them, silent. Those that end together are heard once.
        edit(&mut d, "[notify]\nsound_volume = 60\n");
        d.advance(Duration::from_secs(5));
        ended(&mut d, other, "make", 0);
        ended(&mut d, "t_third", "cargo test", 101);
        let told = taken(&shown);
        assert_eq!(told[..1], worked(true));
        assert_eq!(told[1].0, "✗ cargo test");
        assert_eq!(heard(&sounds), [("zookeepers-keys", 60, false)]);
        d.advance(Duration::from_secs(5));
        ended(&mut d, other, "make", 2);
        assert_eq!(heard(&sounds), [("turtle", 60, false)]);

        // Switched off, it is neither shown nor heard.
        edit(&mut d, "[notify]\ncommands = false\n");
        d.advance(Duration::from_secs(5));
        taken(&shown);
        ended(&mut d, other, "make", 0);
        assert_eq!((taken(&shown), heard(&sounds)), (vec![], vec![]));
    });
}

/// AC-CONFIG-23: a file of the user's own is read before it is taken; what cannot be played says so at its row.
#[test]
fn ac_config_23_a_file_of_his_own() {
    case(
        "ac_config_23_a_file_of_his_own",
        Some("AC-CONFIG-23"),
        "s-rail-settings",
        "interact",
        || {
            const DONE: &str = "settings.control:notify.sound_done";
            let dir = std::env::temp_dir().join(format!("zk-sounds-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("a folder");
            let (song, ding) = (dir.join("song.wav"), dir.join("ding.wav"));
            std::fs::write(&song, b"ID3 no wav").expect("a file");
            std::fs::write(&ding, SOUNDS[0].wav).expect("a file");
            let mut d = scene("s-rail-settings");
            let sounds = listen(&mut d);
            show(&mut d, "Notifications");
            for (path, told) in [(&song, true), (&ding, false)] {
                d.click(DONE);
                d.keys("end enter");
                assert!(!listed(&mut d), "the system asks for the file");
                // Its answer.
                let (root, path) = (crate::tree::root_of(&mut d), path.clone());
                d.cx.update(|cx| root.update(cx, |_, cx| RootView::take_sound_file(Moment::Done, path, cx)));
                d.cx.run_until_parked();
                assert_eq!(
                    d.text_dump()
                        .has("Not taken: this is not a WAV file that can be played."),
                    told
                );
            }
            assert_eq!(label(&mut d, DONE), "ding.wav");
            let heard = std::mem::take(&mut *sounds.borrow_mut());
            assert_eq!(heard.len(), 1);
            assert_eq!(heard[0].from, From::File(ding));
            // It stands in the list, above the entry that asks for another.
            d.click(DONE);
            let entry = format!("settings.option:{}", SOUNDS.len() + 1);
            assert!(d.text_dump().has("Choose a file…") && d.capture().has_id(&entry));
            std::fs::remove_dir_all(dir).expect("the folder goes");
        },
    );
}
