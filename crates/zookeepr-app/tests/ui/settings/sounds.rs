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
            record.borrow_mut().push(toast);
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

#[test]
fn ac_config_23_a_sound_is_heard_as_it_is_chosen() {
    case(
        "ac_config_23_a_sound_is_heard_as_it_is_chosen",
        Some("AC-CONFIG-23"),
        "s-rail-settings",
        "interact",
        || {
            const ASKS: &str = "settings.control:notify.sound_asks";
            let mut d = scene("s-rail-settings");
            let sounds = listen(&mut d);
            go_to(&mut d, "Notifications", ASKS);
            assert_eq!(label(&mut d, ASKS), "Owl");
            d.keys("enter");
            let step = pal::palette(&mut d).expect("the step");
            assert_eq!(step.selected().map(|row| row.title.to_string()).as_deref(), Some("Owl"));
            assert_eq!(heard(&sounds), []);

            // One after the other: each is used and heard, though the sounds are off, and the step stays.
            d.keys("up enter");
            assert_eq!(heard(&sounds), [("gecko", 100, true)]);
            assert_eq!(file(&mut d).text(), "[notify]\nsound_asks = \"gecko\"\n");
            d.type_text("peng");
            d.keys("enter enter");
            assert_eq!(heard(&sounds), [("penguin", 100, true); 2]);
            let step = pal::palette(&mut d).expect("the step is still open");
            let row = step.selected().expect("a row");
            assert_eq!((row.title.as_ref(), row.end.as_deref()), ("Penguin", Some("Chosen")));
            d.keys("escape");
            if pal::palette(&mut d).is_some() {
                d.keys("escape");
            }
            assert!(open(&mut d) && on(&mut d, ASKS), "back at its row");
            assert_eq!(label(&mut d, ASKS), "Penguin");

            // No sound, and a volume, which is heard too.
            d.keys("enter");
            d.type_text("none");
            d.keys("enter escape");
            if pal::palette(&mut d).is_some() {
                d.keys("escape");
            }
            assert_eq!((label(&mut d, ASKS).as_str(), heard(&sounds)), ("None", vec![]));
            const VOLUME: &str = "settings.control:notify.sound_volume";
            go_to(&mut d, "Notifications", VOLUME);
            d.keys("enter ctrl-a");
            d.type_text("40");
            d.keys("enter");
            assert_eq!(label(&mut d, VOLUME), "40 %");
            assert_eq!(heard(&sounds), [("zookeepers-keys", 40, true)]);
        },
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

        // The tab in view tells nothing; another one does, without a sound at first.
        ended(&mut d, &tab, "make", 0);
        assert_eq!(taken(&shown), []);
        ended(&mut d, other, "make", 0);
        let worked = |silent| [("✓ make".to_owned(), "Worked, took 4 min 12 s".to_owned(), silent)];
        assert_eq!((taken(&shown).as_slice(), heard(&sounds)), (&worked(false)[..], vec![]));

        // With sounds the desktop is told to make none. Those that end together are heard once.
        edit(&mut d, "[notify]\nsound = true\nsound_volume = 60\n");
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
        edit(&mut d, "[notify]\nsound = true\ncommands = false\n");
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
                d.type_text("own wav");
                d.keys("enter");
                assert!(pal::palette(&mut d).is_none(), "the system asks for the file");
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
            std::fs::remove_dir_all(dir).expect("the folder goes");
        },
    );
}
