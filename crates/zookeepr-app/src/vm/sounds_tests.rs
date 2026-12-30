use super::*;

/// AC-NOTIF-25: a notice plays the sound of what it says.
#[test]
fn every_notice_has_its_moment() {
    for (kind, moment) in [
        (Kind::Blocked, Moment::Asks),
        (Kind::Error, Moment::Failed),
        (Kind::Done, Moment::Done),
        (Kind::Notify, Moment::Done),
        (Kind::Command { failed: false }, Moment::Done),
        (Kind::Command { failed: true }, Moment::Failed),
    ] {
        assert_eq!(Moment::of(kind), moment, "{kind:?}");
    }
    for moment in Moment::ALL {
        assert_eq!(Moment::of_path(moment.path()), Some(moment));
    }
    assert_eq!(Moment::of_path(VOLUME), None);
}

#[test]
fn a_value_is_a_sound_of_ours_none_or_a_whole_path() {
    let ids: std::collections::BTreeSet<_> = SOUNDS.iter().map(|sound| sound.id).collect();
    assert_eq!(ids.len(), 16);
    assert_eq!(label("owl"), "Owl");
    assert_eq!(label("none"), "None");
    for (path, name) in [
        ("/home/zk/my sound.wav", "my sound.wav"),
        (r"C:\Users\zk\ding.wav", "ding.wav"),
        (r"\\nas\ding.wav", "ding.wav"),
    ] {
        assert!(matches!(choice(path), Some(Choice::Own(own)) if own == path));
        assert_eq!(label(path), name);
        let file = From::File(PathBuf::from(path));
        assert_eq!(
            play(path, 40, false),
            Some(Play {
                from: file,
                volume: 40,
                tried: false
            })
        );
    }
    for wrong in ["", "Owl", "ding.wav", "~/ding.wav"] {
        assert!(choice(wrong).is_none(), "{wrong}");
        assert_eq!(play(wrong, 100, true), None);
    }
    assert_eq!(play("none", 100, true), None);
    assert_eq!(play("owl", 0, true), None);
    let owl = play("owl", 100, true).expect("a sound");
    assert!(matches!(owl.from, From::Ours(wav) if wav.starts_with(b"RIFF")));
}

/// AC-NOTIF-25: agents that end together are heard once.
#[test]
fn sounds_keep_apart() {
    let mut pace = Pace::default();
    let heard: Vec<u64> = [1_000, 1_001, 2_999, 3_000, 4_999, 9_000]
        .into_iter()
        .filter(|&at| pace.may(at))
        .collect();
    assert_eq!(heard, [1_000, 3_000, 9_000]);
    // The clock was set back.
    assert!(pace.may(5));
}

/// AC-NOTIF-25: `QUERY_USER_NOTIFICATION_STATE` 1 to 7.
#[test]
fn nothing_is_heard_in_a_game_a_presentation_or_do_not_disturb() {
    let hears = |state, ours, quiet| Presence::of(state).free(ours, quiet);
    let heard: Vec<i32> = (0..=8).filter(|&state| hears(state, false, false)).collect();
    // Not there (locked), accepting, and an app of the Store or the Start menu; what a later Windows says is no reason.
    assert_eq!(heard, [0, 1, 5, 7, 8]);
    assert!(hears(2, true, false), "zookeepr itself fills the screen");
    assert!(!hears(3, true, false) && !hears(4, true, false));
    assert!((0..=8).all(|state| !hears(state, true, true)));
}

/// AC-CONFIG-23: all sixteen for each, those made for it first, then none, and a file of his own while it is in use.
#[test]
fn every_sound_is_offered_for_each() {
    for moment in Moment::ALL {
        let offered: Vec<&str> = values(moment, "sloth").collect();
        assert_eq!((offered.len(), offered.last()), (SOUNDS.len() + 1, Some(&NONE)));
        let made = |id: &str| SOUNDS.iter().find(|sound| sound.id == id).map(|sound| sound.made_for);
        let first = offered.iter().take_while(|id| made(id) == Some(moment)).count();
        assert_eq!(first, SOUNDS.iter().filter(|sound| sound.made_for == moment).count());
        assert!(SOUNDS.iter().all(|sound| offered.contains(&sound.id)));
        assert_eq!(values(moment, "/x/ding.wav").last(), Some("/x/ding.wav"));
    }
}
