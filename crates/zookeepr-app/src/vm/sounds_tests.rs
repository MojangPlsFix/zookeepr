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
    let hears = |state, ours, quiet| Presence::of(state).hears(ours, quiet);
    let heard: Vec<i32> = (0..=8).filter(|&state| hears(state, false, false)).collect();
    // Not there (locked), and accepting; what a later Windows says is no reason.
    assert_eq!(heard, [0, 1, 5, 8]);
    assert!(hears(2, true, false), "zookeepr itself fills the screen");
    assert!(!hears(3, true, false) && !hears(4, true, false));
    assert!((0..=8).all(|state| !hears(state, true, true)));
}

/// AC-CONFIG-23: all sixteen for each, those made for it first.
#[test]
fn the_step_offers_every_sound_none_and_a_file() {
    for moment in Moment::ALL {
        let rows = items(moment, "sloth");
        assert_eq!(rows.len(), SOUNDS.len() + 2);
        let made: Vec<Moment> = rows
            .iter()
            .filter_map(|row| match of_row(&row.id)? {
                Row::Value(id) => SOUNDS.iter().find(|sound| sound.id == id).map(|sound| sound.made_for),
                Row::Own => None,
            })
            .collect();
        let first = made.iter().take_while(|made| **made == moment).count();
        assert_eq!(first, SOUNDS.iter().filter(|sound| sound.made_for == moment).count());
        assert_eq!(made.len(), SOUNDS.len());
        let chosen: Vec<&str> = rows
            .iter()
            .filter(|row| row.end.is_some())
            .map(|row| row.id.as_ref())
            .collect();
        assert_eq!(chosen, ["sound:sloth"]);
        let shown = |now: &str| palette(moment, now).selected().map(|row| row.id.to_string());
        assert_eq!(shown("sloth").as_deref(), Some("sound:sloth"));
        assert_eq!(shown("none").as_deref(), Some("sound:none"));
        assert_eq!(shown("/x/ding.wav").as_deref(), Some("sound:own"));
    }
    let rows = items(Moment::Done, "/x/ding.wav");
    let own = rows.last().expect("the last row");
    assert_eq!((own.id.as_ref(), own.end.as_deref()), ("sound:own", Some(CHOSEN)));
    assert!(own.second.as_ref().is_some_and(|second| second.text == "/x/ding.wav"));
    assert_eq!(rows.iter().filter(|row| row.end.is_some()).count(), 1);
    assert_eq!(of_row("sound:own"), Some(Row::Own));
    assert_eq!(of_row("sound:none"), Some(Row::Value("none")));
    assert_eq!(of_row("tab.close"), None);
}
