use super::*;
use crate::vm::tabs::Harness;

fn agent(tab: &str, status: TabStatus, since_ms: u64) -> Session {
    Session {
        env: "native".into(),
        env_label: "Linux".into(),
        stale: false,
        project: Some("p_zookeepr".into()),
        project_name: Some("zookeepr".into()),
        worktree: Some(format!("w_{tab}")),
        worktree_name: tab.into(),
        label: tab.into(),
        tab: format!("t_{tab}"),
        title: String::new(),
        harness: Harness::Claude,
        agent: true,
        status: Some(status),
        markable: false,
        msg: None,
        since_ms: Some(since_ms),
        known_ms: 0,
    }
}

fn of(facts: Facts<'_>) -> Menu {
    let mut menu = Menu::default();
    menu.follow(facts);
    menu
}

fn with(sessions: &[Session]) -> Menu {
    of(Facts {
        sessions,
        ..Facts::default()
    })
}

/// The rows' texts, a separator as `-`.
fn texts(menu: &Menu) -> Vec<&str> {
    let text = |row: &'_ Row| row.kind == Kind::Separator;
    menu.view()
        .rows
        .iter()
        .map(|row| if text(row) { "-" } else { &row.text })
        .collect()
}

fn id(menu: &Menu, text: &str) -> i32 {
    let row = menu.view().rows.iter().find(|row| row.text == text);
    row.unwrap_or_else(|| panic!("no {text:?} in {:?}", menu.view())).id
}

fn opens(tab: &str) -> Option<Action> {
    Some(Action::Tab {
        env: "native".into(),
        tab: format!("t_{tab}"),
    })
}

const PLAIN: [&str; 5] = [OPEN, SETTINGS, "-", QUIT, QUIT_STOP];

/// AC-TRAY-02: the whole menu, top to bottom, with what each row is and does; the words are ui-spec's.
#[test]
fn ac_tray_02_the_whole_menu() {
    use TabStatus::*;
    let sessions = [
        agent("late", Blocked, 40),
        agent("busy", Working, 1),
        agent("first", Error, 10),
        agent("second", Blocked, 20),
        agent("busy-too", Working, 2),
        agent("third", Blocked, 30),
        agent("finished", Done, 3),
        agent("back", Resuming, 4),
        agent("asked", Resuming, 4),
        agent("asked-too", Resuming, 4),
        agent("quiet", Idle, 5),
    ];
    let menu = of(Facts {
        sessions: &sessions,
        unanswered: 2,
        usage: Some("Claude 42 % · Codex 82 %"),
        update: Some("0.2.0"),
        terminals: 7,
    });
    let command = |c| Some(Action::Command(c));
    let want = [
        (Kind::Item, "2 agents wait for your answer", Some(Action::Question)),
        (Kind::Item, "Claude Code · zookeepr › first", opens("first")),
        (Kind::Item, "Claude Code · zookeepr › second", opens("second")),
        (Kind::Item, "Claude Code · zookeepr › third", opens("third")),
        (Kind::Item, "+1 more", command(TrayCommand::Open)),
        (Kind::Note, "2 working · 1 resuming · 1 done", None),
        (Kind::Note, "Claude 42 % · Codex 82 %", None),
        (Kind::Separator, "", None),
        (Kind::Default, "Open zookeepr", command(TrayCommand::Open)),
        (Kind::Item, "Settings", Some(Action::Settings)),
        (Kind::Item, "Update to 0.2.0…", Some(Action::Update)),
        (Kind::Separator, "", None),
        (Kind::Item, "Quit (terminals keep running)", command(TrayCommand::Quit)),
        (
            Kind::Item,
            "Quit and stop all terminals (7)",
            command(TrayCommand::QuitAndStop),
        ),
    ];
    let rows = &menu.view().rows;
    let got: Vec<_> = rows
        .iter()
        .map(|r| (r.kind, r.text.as_str(), menu.action(r.id)))
        .collect();
    assert_eq!(got, want);
    let mut ids: Vec<i32> = rows.iter().map(|r| r.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), rows.len(), "every row has its own id");
    assert!(ids[0] > 0, "0 is the menu itself");
    assert_eq!(menu.action(0), None);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table = toml::from_str(&std::fs::read_to_string(path).expect("ui-spec")).expect("toml");
    for (key, text) in [
        ("tray_answer", ANSWER),
        ("tray_answer_count", ANSWER_COUNT),
        ("tray_more", MORE),
        ("tray_open", OPEN),
        ("tray_settings", SETTINGS),
        ("tray_update", UPDATE),
        ("tray_quit", QUIT),
        ("tray_quit_stop", QUIT_STOP),
        ("tray_quit_stop_count", QUIT_STOP_COUNT),
        ("window_title", crate::vm::tray::TITLE),
    ] {
        assert_eq!(spec["copy"][key].as_str(), Some(text), "{key}");
    }
    let limit = |key: &str| spec["limits"][key].as_integer().and_then(|n| usize::try_from(n).ok());
    assert_eq!(limit("tray_agents"), Some(AGENTS));
    assert_eq!(limit("tray_name_max_chars"), Some(NAME_MAX_CHARS));
}

/// AC-TRAY-02: what has nothing to say has no row, and no line stands above nothing.
#[test]
fn ac_tray_02_rows_only_for_what_there_is() {
    let menu = Menu::default();
    assert_eq!(texts(&menu), PLAIN);
    assert_eq!((menu.view().counts.as_str(), menu.view().attention), ("", false));
    assert_eq!(
        texts(&with(&[agent("quiet", TabStatus::Idle, 1)])),
        PLAIN,
        "idle is the normal state"
    );
    let shell = Session {
        status: None,
        agent: false,
        ..agent("shell", TabStatus::Idle, 1)
    };
    assert_eq!(texts(&with(&[shell])), PLAIN);

    let tops = |menu: &Menu| -> Vec<String> {
        let rows = texts(menu);
        let at = rows.len() - PLAIN.len();
        assert_eq!(rows[at..], PLAIN);
        rows[..at].iter().map(|row| (*row).to_owned()).collect()
    };
    let blocked = [agent("a", TabStatus::Blocked, 1)];
    assert_eq!(tops(&with(&blocked)), ["Claude Code · zookeepr › a", "-"]);
    assert_eq!(tops(&with(&[agent("a", TabStatus::Working, 1)])), ["1 working", "-"]);
    let usage = Facts {
        usage: Some("Codex 9 %"),
        ..Facts::default()
    };
    assert_eq!(tops(&of(usage)), ["Codex 9 %", "-"]);
    let three = ["a", "b", "c"].map(|tab| agent(tab, TabStatus::Blocked, 1));
    assert_eq!(tops(&with(&three)).len(), 4, "three fit without `+N more`");
}

/// AC-TRAY-28: an environment that is not connected tells old news: none of it counts, as in the rail's badges.
#[test]
fn ac_tray_28_cached_agents_do_not_count() {
    let cached = [
        TabStatus::Blocked,
        TabStatus::Working,
        TabStatus::Done,
        TabStatus::Resuming,
    ]
    .map(|status| Session {
        stale: true,
        ..agent("old", status, 1)
    });
    let menu = with(&cached);
    assert_eq!(menu.view(), Menu::default().view());
}

/// AC-TRAY-29: the tooltip names every count, the blocked ones first (an unseen error is one).
#[test]
fn ac_tray_29_tooltip_and_dot() {
    let menu = with(&[
        agent("a", TabStatus::Blocked, 1),
        agent("b", TabStatus::Error, 1),
        agent("c", TabStatus::Working, 1),
        agent("d", TabStatus::Done, 1),
    ]);
    assert_eq!(
        menu.view().tooltip("zookeepr DEV"),
        "zookeepr DEV · 2 blocked · 1 working · 1 done"
    );
    assert!(menu.view().attention);
    let menu = with(&[agent("d", TabStatus::Done, 1)]);
    assert_eq!(menu.view().tooltip("zookeepr"), "zookeepr · 1 done");
    assert!(!menu.view().attention, "a finished agent does not wait");
    assert_eq!(Menu::default().view().tooltip("zookeepr"), "zookeepr");
}

/// AC-TRAY-32: sessions that wait for the user's answer are no resuming ones: a row of their own says it, the icon has its
/// dot and the tooltip tells them first.
#[test]
fn ac_tray_32_sessions_that_wait_for_an_answer() {
    let sessions = ["a", "b", "c"].map(|tab| agent(tab, TabStatus::Resuming, 1));
    let blocked = [agent("d", TabStatus::Blocked, 1)];
    let menu = |sessions: &[Session], unanswered| {
        of(Facts {
            sessions,
            unanswered,
            ..Facts::default()
        })
    };
    let top = |menu: &Menu| menu.view().rows[0].text.clone();
    let two = menu(&sessions, 2);
    assert_eq!(texts(&two)[..3], ["2 agents wait for your answer", "1 resuming", "-"]);
    assert!(two.view().attention);
    assert_eq!(
        two.view().tooltip("zookeepr"),
        "zookeepr · 2 agents wait for your answer · 1 resuming"
    );
    assert_eq!(two.action(two.view().rows[0].id), Some(Action::Question));

    let one = menu(&sessions[..1], 1);
    assert_eq!(texts(&one)[..3], ["1 agent waits for your answer", "-", OPEN]);
    // The core told of the round before the lists did.
    assert_eq!(texts(&menu(&[], 1)), texts(&one));
    let both = menu(&[&blocked[..], &sessions[..1]].concat(), 1);
    assert_eq!(both.view().counts, "1 agent waits for your answer · 1 blocked");

    // Answered: they resume, and nobody has to do anything.
    let answered = menu(&sessions, 0);
    assert_eq!(
        (top(&answered).as_str(), answered.view().attention),
        ("3 resuming", false)
    );
    assert_eq!(
        answered.action(ANSWER_ID),
        Some(Action::Question),
        "in a menu still open"
    );
}

/// AC-TRAY-28: names lose their hidden characters and long ones are cut.
#[test]
fn ac_tray_28_names_are_cleaned_and_cut() {
    let named = |project: Option<&str>, worktree: &str| {
        let session = Session {
            project_name: project.map(str::to_owned),
            worktree_name: worktree.into(),
            ..agent("a", TabStatus::Blocked, 1)
        };
        with(&[session]).view().rows[0].text.clone()
    };
    assert_eq!(
        named(Some("zoo\u{202E}keepr\n"), "fix\tthe \u{200B}tray"),
        "Claude Code · zookeepr › fix the tray"
    );
    let fits = "x".repeat(32);
    assert_eq!(named(Some(&fits), "main"), format!("Claude Code · {fits} › main"));
    assert_eq!(
        named(Some("zookeepr"), &"y".repeat(33)),
        format!("Claude Code · zookeepr › {}…", "y".repeat(31))
    );
    assert_eq!(named(None, "scratch"), "Claude Code · scratch", "outside every project");
    assert_eq!(named(None, "\u{202E}"), "Claude Code", "nothing of the name is left");
}

/// AC-TRAY-30: a click opens the tab its row named, however many agents came and went under the open menu; once the tab is
/// gone it shows the window.
#[test]
fn ac_tray_30_an_agent_row_keeps_its_id() {
    let blocked = |tab: &str| agent(tab, TabStatus::Blocked, 1);
    let mut menu = with(&[blocked("a"), blocked("b")]);
    let ids = ["a", "b"].map(|tab| id(&menu, &format!("Claude Code · zookeepr › {tab}")));
    assert_ne!(ids[0], ids[1]);
    assert!(
        ids.iter().all(|id| *id >= FIRST_AGENT_ID),
        "none of a fixed row: {ids:?}"
    );
    let mut show = |sessions: &[Session]| {
        menu.follow(Facts {
            sessions,
            ..Facts::default()
        });
        (menu.view().rows[0].id, ids.map(|id| menu.action(id)))
    };
    let both = [opens("a"), opens("b")];
    // `a` was answered while the menu was open.
    let answered = |tab: &str| agent(tab, TabStatus::Idle, 1);
    assert_eq!(show(&[answered("a"), blocked("b")]), (ids[1], both.clone()));
    // The same tab id of another environment is another agent.
    let elsewhere = Session {
        env: "wsl:Ubuntu".into(),
        ..blocked("a")
    };
    assert!(!ids.contains(&show(&[elsewhere, answered("a"), answered("b")]).0));
    // A long day under one open menu.
    for n in 0..200 {
        let shown = show(&[answered("a"), answered("b"), blocked(&format!("n{n}"))]);
        assert_eq!(shown.1, both, "{n}");
        assert!(!ids.contains(&shown.0), "{n}");
    }
    assert_eq!(show(&[blocked("a"), blocked("b")]), (ids[0], both));

    let window = Some(Action::Command(TrayCommand::Open));
    assert_eq!(show(&[blocked("b")]).1, [window.clone(), opens("b")], "`a` was closed");
    assert_eq!(show(&[]).1, [window.clone(), window]);
    let (last, _) = show(&[blocked("c")]);
    assert_eq!(menu.action(last), opens("c"));
    assert_eq!(menu.action(last + 1), None, "never a row");
}

/// AC-TRAY-31: what no row, count or name shows of a change is no change.
#[test]
fn ac_tray_31_only_what_shows_is_a_change() {
    let sessions = [agent("a", TabStatus::Blocked, 5), agent("b", TabStatus::Idle, 6)];
    let facts = |sessions| Facts {
        sessions,
        unanswered: 0,
        usage: Some("Claude 42 %"),
        update: None,
        terminals: 2,
    };
    let mut menu = Menu::default();
    assert!(!menu.follow(Facts::default()));
    assert!(menu.follow(facts(&sessions)));
    assert!(!menu.follow(facts(&sessions)), "the same again");
    let mut quiet = sessions.clone();
    quiet[0].title = "another title".into();
    quiet[0].msg = Some("another message".into());
    quiet[0].since_ms = Some(9);
    quiet[1].since_ms = Some(10);
    quiet[1].status = None;
    assert!(!menu.follow(facts(&quiet)));

    assert!(menu.follow(Facts {
        terminals: 3,
        ..facts(&quiet)
    }));
    assert!(menu.follow(facts(&quiet)));
    assert!(menu.follow(Facts {
        update: Some("0.2.0"),
        ..facts(&quiet)
    }));
    assert!(menu.follow(Facts {
        usage: Some("Claude 43 %"),
        ..facts(&quiet)
    }));
}

#[test]
fn a_marker_in_a_name_stands_for_itself() {
    assert_eq!(literal("snake_case_name", '_'), "snake__case__name");
    assert_eq!(literal("R&D", '&'), "R&&D");
    assert!(matches!(literal("R&D", '_'), Cow::Borrowed("R&D")));
}
