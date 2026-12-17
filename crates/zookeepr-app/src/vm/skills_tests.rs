use super::*;

fn env(id: &str, label: &str, state: EnvState) -> EnvInfo {
    EnvInfo {
        id: id.into(),
        label: label.into(),
        state,
        home: "/home/u".into(),
    }
}

fn rail() -> Vec<EnvInfo> {
    vec![
        env("native", "Windows", EnvState::Connected),
        env("wsl:Ubuntu", "Ubuntu", EnvState::Connected),
        env("wsl:Arch", "Arch", EnvState::Stopped),
    ]
}

fn row(target: SkillTarget, state: SkillState) -> SkillRow {
    SkillRow {
        target,
        path: format!("~/.{}/skills/zookeepr/SKILL.md", target_key(target)),
        state,
    }
}

fn status(rows: &[(SkillTarget, SkillState)]) -> SkillStatus {
    SkillStatus {
        targets: rows.iter().map(|(t, s)| row(*t, *s)).collect(),
    }
}

/// FIXTURES §7.12 `s4-skills`.
fn fixture_page() -> Page {
    use SkillState::*;
    use SkillTarget::*;
    let mut page = Page::open(&rail());
    page.answered("native", &status(&[(Claude, Installed), (Agents, NotInstalled)]), None);
    page.answered(
        "wsl:Ubuntu",
        &status(&[(Claude, UpdateAvailable), (Agents, Modified)]),
        None,
    );
    page
}

fn ids(page: &Page) -> Vec<String> {
    page.stops().iter().map(Stop::id).collect()
}

fn rows<'a>(page: &'a Page, env: &str) -> &'a [Row] {
    match &page.sections().iter().find(|s| s.env == env).unwrap().body {
        Body::Rows(rows) => rows,
        other => panic!("{env}: {other:?}"),
    }
}

fn body<'a>(page: &'a Page, env: &str) -> &'a Body {
    &page.sections().iter().find(|s| s.env == env).unwrap().body
}

#[test]
fn states_actions_and_stopped_env_disabled() {
    use SkillState::*;
    assert_eq!(action_for(NotInstalled), Some(Action::Install));
    assert_eq!(action_for(UpdateAvailable), Some(Action::Update));
    assert_eq!(action_for(Installed), Some(Action::Remove));
    assert_eq!(action_for(Modified), None);
    assert_eq!(
        [Action::Install, Action::Update, Action::Remove].map(Action::label),
        ["Install", "Update", "Remove"]
    );
    assert_eq!(
        [NotInstalled, Installed, UpdateAvailable, Modified].map(status_label),
        ["Not installed", "Installed", "Update available", "Modified by you"]
    );
    assert_eq!(
        SkillTarget::ALL.map(|t| (target_label(t), target_key(t))),
        [("Claude Code", "claude"), ("Codex, Pi, omp", "agents")]
    );

    // A stopped environment: the one line, no rows, nothing to read from it.
    let page = Page::open(&rail());
    assert_eq!(page.connected(), ["native", "wsl:Ubuntu"]);
    assert_eq!(
        body(&page, "wsl:Arch"),
        &Body::Stopped("Start Arch to manage skills".into())
    );
    assert_eq!(body(&page, "native"), &Body::Loading);
    assert_eq!(ids(&page), ["skills.notice:wsl:Arch"]);
    let mut starting = rail();
    starting[2].state = EnvState::Starting;
    let page = Page::open(&starting);
    assert_eq!(body(&page, "wsl:Arch"), &Body::Starting("Starting Arch".into()));
    assert_eq!(page.connected(), ["native", "wsl:Ubuntu"]);
    assert!(page.stops().is_empty());
}

#[test]
fn rows_in_target_order_with_their_paths() {
    use SkillState::*;
    use SkillTarget::*;
    let mut page = Page::open(&rail());
    page.answered("native", &status(&[(Agents, NotInstalled), (Claude, Installed)]), None);
    let native = rows(&page, "native");
    assert_eq!(native.iter().map(|r| r.target).collect::<Vec<_>>(), [Claude, Agents]);
    assert_eq!(native[0].path, "~/.claude/skills/zookeepr/SKILL.md");
    assert_eq!(native[1].state, NotInstalled);
    assert!(native.iter().all(|r| !r.busy));
    // An answer for a stopped environment's section changes nothing.
    page.answered("wsl:Arch", &status(&[(Claude, Installed)]), None);
    assert!(matches!(body(&page, "wsl:Arch"), Body::Stopped(_)));
    // Nor one for an environment the page does not list.
    let before = page.clone();
    page.answered("wsl:Nope", &status(&[(Claude, Installed)]), None);
    assert_eq!(page, before);
}

#[test]
fn stops_follow_the_fixture_walk() {
    let mut page = fixture_page();
    let walk = [
        "skills.row.action:native:claude",
        "skills.row.action:native:agents",
        "skills.row.action:wsl:Ubuntu:claude",
        "skills.row:wsl:Ubuntu:agents",
        "skills.notice:wsl:Arch",
    ];
    assert_eq!(ids(&page), walk);
    // Focus starts on the first stop and every step visits the next, then wraps.
    for (i, want) in walk.iter().enumerate() {
        assert_eq!(page.focused().map(|s| s.id()).as_deref(), Some(*want), "stop {i}");
        page.step(true);
    }
    assert_eq!(page.focused().map(|s| s.id()).as_deref(), Some(walk[0]));
    page.step(false);
    assert_eq!(page.focused().map(|s| s.id()).as_deref(), Some(walk[4]));
    page.step(false);
    assert_eq!(page.focused().map(|s| s.id()).as_deref(), Some(walk[3]));
}

#[test]
fn focus_starts_on_the_first_stop_whichever_answer_comes_first() {
    use SkillState::*;
    use SkillTarget::*;
    let mut page = Page::open(&rail());
    // Only the stopped line exists at first.
    assert_eq!(
        page.focused().map(|s| s.id()).as_deref(),
        Some("skills.notice:wsl:Arch")
    );
    page.answered("wsl:Ubuntu", &status(&[(Claude, Installed), (Agents, Installed)]), None);
    assert_eq!(
        page.focused().map(|s| s.id()).as_deref(),
        Some("skills.row.action:wsl:Ubuntu:claude")
    );
    page.answered("native", &status(&[(Claude, Installed), (Agents, Installed)]), None);
    assert_eq!(
        page.focused().map(|s| s.id()).as_deref(),
        Some("skills.row.action:native:claude")
    );
    // Once the user moved, answers keep the focus where it is.
    page.step(true);
    page.answered("native", &status(&[(Agents, Modified)]), None);
    assert_eq!(
        page.focused().map(|s| s.id()).as_deref(),
        Some("skills.row:native:agents")
    );
}

#[test]
fn stepping_an_empty_page_stays_put() {
    let mut page = Page::open(&[env("native", "Windows", EnvState::Connected)]);
    assert_eq!(page.focused(), None);
    page.step(true);
    page.step(false);
    assert_eq!(page.focused(), None);
    assert_eq!(page.activate_focused(), None);
}

#[test]
fn focus_on_a_stop() {
    let mut page = fixture_page();
    let stop = Stop::Row {
        env: "wsl:Ubuntu".into(),
        target: SkillTarget::Agents,
    };
    assert!(page.focus_on(&stop));
    assert_eq!(page.focused(), Some(stop));
    // The Modified row has no action: it is a plain row stop, and the stop of a row with one is its action.
    assert!(!page.focus_on(&Stop::Action {
        env: "wsl:Ubuntu".into(),
        target: SkillTarget::Agents
    }));
    assert!(!page.focus_on(&Stop::Notice { env: "native".into() }));
    assert_eq!(
        page.focused().map(|s| s.id()).as_deref(),
        Some("skills.row:wsl:Ubuntu:agents")
    );
}

#[test]
fn activating_sends_one_request_per_action() {
    use SkillTarget::*;
    let mut page = fixture_page();
    let install = Stop::Action {
        env: "native".into(),
        target: Agents,
    };
    assert_eq!(
        page.activate(&install),
        Some(Command::Send {
            env: "native".into(),
            target: Agents,
            action: Action::Install
        })
    );
    // Busy until the answer: a second Enter sends nothing.
    assert!(rows(&page, "native")[1].busy);
    assert_eq!(page.activate(&install), None);
    // Update and Remove name their action; each goes to its own environment.
    assert_eq!(
        page.activate(&Stop::Action {
            env: "wsl:Ubuntu".into(),
            target: Claude
        }),
        Some(Command::Send {
            env: "wsl:Ubuntu".into(),
            target: Claude,
            action: Action::Update
        })
    );
    assert_eq!(
        page.activate(&Stop::Action {
            env: "native".into(),
            target: Claude
        }),
        Some(Command::Send {
            env: "native".into(),
            target: Claude,
            action: Action::Remove
        })
    );
    // The answer frees the row with its new state.
    page.answered("native", &status(&[(Agents, SkillState::Installed)]), Some(Agents));
    let native = rows(&page, "native");
    assert_eq!((native[1].state, native[1].busy), (SkillState::Installed, false));
    // The other target of the section kept its busy flag and state.
    assert_eq!((native[0].state, native[0].busy), (SkillState::Installed, true));
}

#[test]
fn a_modified_row_never_sends() {
    use SkillTarget::*;
    let mut page = fixture_page();
    let row_stop = Stop::Row {
        env: "wsl:Ubuntu".into(),
        target: Agents,
    };
    assert_eq!(page.activate(&row_stop), None);
    // Not even by naming its action: the row offers none.
    let action = Stop::Action {
        env: "wsl:Ubuntu".into(),
        target: Agents,
    };
    assert_eq!(page.activate(&action), None);
    assert!(!rows(&page, "wsl:Ubuntu")[1].busy);
    // Focused and activated by keyboard: still nothing.
    assert!(page.focus_on(&row_stop));
    assert_eq!(page.activate_focused(), None);
}

#[test]
fn the_stopped_line_asks_for_the_start_and_nothing_else() {
    let mut page = fixture_page();
    let notice = Stop::Notice { env: "wsl:Arch".into() };
    assert_eq!(page.activate(&notice), Some(Command::Start("wsl:Arch".into())));
    // It stays asking: confirming is the palette's.
    assert_eq!(page.activate(&notice), Some(Command::Start("wsl:Arch".into())));
    // A line that is not a stopped environment's asks nothing.
    assert_eq!(page.activate(&Stop::Notice { env: "native".into() }), None);
    assert_eq!(page.activate(&Stop::Notice { env: "wsl:Nope".into() }), None);
    assert_eq!(
        page.activate(&Stop::Action {
            env: "wsl:Arch".into(),
            target: SkillTarget::Claude
        }),
        None
    );
    assert_eq!(
        page.activate(&Stop::Action {
            env: "wsl:Nope".into(),
            target: SkillTarget::Claude
        }),
        None
    );
    // Enter on the focused notice.
    assert!(page.focus_on(&notice));
    assert_eq!(page.activate_focused(), Some(Command::Start("wsl:Arch".into())));
}

#[test]
fn installed_fixture_state() {
    use SkillState::*;
    use SkillTarget::*;
    let mut page = fixture_page();
    page.answered("native", &status(&[(Agents, Installed)]), None);
    page.answered("wsl:Ubuntu", &status(&[(Claude, Installed)]), None);
    let states = |env| rows(&page, env).iter().map(|r| r.state).collect::<Vec<_>>();
    assert_eq!(states("native"), [Installed, Installed]);
    assert_eq!(states("wsl:Ubuntu"), [Installed, Modified]);
    assert_eq!(
        page.stops().iter().map(|s| s.id()).collect::<Vec<_>>(),
        [
            "skills.row.action:native:claude",
            "skills.row.action:native:agents",
            "skills.row.action:wsl:Ubuntu:claude",
            "skills.row:wsl:Ubuntu:agents",
            "skills.notice:wsl:Arch"
        ]
    );
}

#[test]
fn an_answer_keeps_the_focus_on_its_stop() {
    use SkillState::*;
    use SkillTarget::*;
    let mut page = fixture_page();
    // Focus the Modified row, then Ubuntu's claude row becomes Installed: its stop id is unchanged.
    assert!(page.focus_on(&Stop::Row {
        env: "wsl:Ubuntu".into(),
        target: Agents
    }));
    page.answered("wsl:Ubuntu", &status(&[(Claude, Installed)]), None);
    assert_eq!(
        page.focused().map(|s| s.id()).as_deref(),
        Some("skills.row:wsl:Ubuntu:agents")
    );
    // A row whose stop changes kind (its action goes away): the focus stays on the same position.
    assert!(page.focus_on(&Stop::Action {
        env: "native".into(),
        target: Agents,
    }));
    page.answered("native", &status(&[(Agents, Modified)]), None);
    assert_eq!(
        page.focused().map(|s| s.id()).as_deref(),
        Some("skills.row:native:agents")
    );
    // The focused stop vanishes at the end of the list: the last stop is focused.
    assert!(page.focus_on(&Stop::Notice { env: "wsl:Arch".into() }));
    let mut shorter = rail();
    shorter.pop();
    page.sync(&shorter);
    assert_eq!(
        page.focused().map(|s| s.id()).as_deref(),
        Some("skills.row:wsl:Ubuntu:agents")
    );
}

#[test]
fn failures_keep_rows_and_free_busy_actions() {
    use SkillTarget::*;
    let mut page = Page::open(&rail());
    // The first read failed: the message stands in for the rows.
    page.failed("native", None, "skill root unreadable");
    assert_eq!(body(&page, "native"), &Body::Failed("skill root unreadable".into()));
    assert_eq!(body(&page, "wsl:Ubuntu"), &Body::Loading);
    // A later answer replaces it.
    page.answered(
        "native",
        &status(&[(Claude, SkillState::Installed), (Agents, SkillState::NotInstalled)]),
        None,
    );
    assert_eq!(rows(&page, "native").len(), 2);
    // An action that failed: the rows stay, the busy one is free again.
    let stop = Stop::Action {
        env: "native".into(),
        target: Agents,
    };
    assert!(page.activate(&stop).is_some());
    assert!(
        page.activate(&Stop::Action {
            env: "native".into(),
            target: Claude
        })
        .is_some()
    );
    page.failed("native", Some(Agents), "conflict");
    let native = rows(&page, "native");
    assert_eq!(
        native.iter().map(|r| (r.busy, r.error.as_deref())).collect::<Vec<_>>(),
        [(true, None), (false, Some("conflict"))],
        "only the refused row is free and shows why; the other action is still in flight"
    );
    // A status re-read keeps both while nothing changed.
    page.answered(
        "native",
        &status(&[(Claude, SkillState::Installed), (Agents, SkillState::NotInstalled)]),
        None,
    );
    let native = rows(&page, "native");
    assert_eq!(
        native.iter().map(|r| (r.busy, r.error.as_deref())).collect::<Vec<_>>(),
        [(true, None), (false, Some("conflict"))]
    );
    // Trying again clears the error; a row that changed loses it with its answer.
    assert!(page.activate(&stop).is_some());
    assert_eq!(rows(&page, "native")[1].error, None);
    page.failed("native", Some(Agents), "again");
    page.answered("native", &status(&[(Agents, SkillState::Installed)]), None);
    assert_eq!(rows(&page, "native")[1].error, None, "its state changed");
    page.failed("native", Some(Agents), "again");
    page.answered("native", &status(&[(Agents, SkillState::Installed)]), Some(Agents));
    assert_eq!(rows(&page, "native")[1].error, None, "its write was answered");
    assert!(rows(&page, "native")[0].busy, "the other action is still in flight");
    // A stopped environment shows no failure; an unknown one is ignored.
    page.failed("wsl:Arch", None, "nope");
    assert!(matches!(body(&page, "wsl:Arch"), Body::Stopped(_)));
    let before = page.clone();
    page.failed("wsl:Nope", None, "nope");
    assert_eq!(page, before);
    // A failed read does not wipe rows already shown.
    page.failed("native", None, "late");
    assert!(matches!(body(&page, "native"), Body::Rows(_)));
}

#[test]
fn sync_reads_a_newly_connected_environment() {
    use SkillState::*;
    use SkillTarget::*;
    let mut page = fixture_page();
    let before = page.clone();
    // Nothing changed: no read, the page is as it was.
    assert!(page.sync(&rail()).is_empty());
    assert_eq!(page, before);
    // Arch starts: its line becomes `Starting Arch`.
    let mut envs = rail();
    envs[2].state = EnvState::Starting;
    assert!(page.sync(&envs).is_empty());
    assert_eq!(body(&page, "wsl:Arch"), &Body::Starting("Starting Arch".into()));
    assert_eq!(ids(&page).len(), 4);
    // Its core welcomed: the section waits for its status, which is the one read.
    envs[2].state = EnvState::Connected;
    assert_eq!(page.sync(&envs), ["wsl:Arch"]);
    assert_eq!(body(&page, "wsl:Arch"), &Body::Loading);
    assert_eq!(rows(&page, "native").len(), 2);
    page.answered(
        "wsl:Arch",
        &status(&[(Claude, NotInstalled), (Agents, NotInstalled)]),
        None,
    );
    assert_eq!(rows(&page, "wsl:Arch").len(), 2);
    // A connection that dropped shows its starting line; when it is back its rows are read again.
    envs[1].state = EnvState::Starting;
    assert!(page.sync(&envs).is_empty());
    assert!(matches!(body(&page, "wsl:Ubuntu"), Body::Starting(_)));
    envs[1].state = EnvState::Connected;
    assert_eq!(page.sync(&envs), ["wsl:Ubuntu"]);
    // A stopped one shows the start line again.
    envs[2].state = EnvState::Stopped;
    assert!(page.sync(&envs).is_empty());
    assert_eq!(
        body(&page, "wsl:Arch"),
        &Body::Stopped("Start Arch to manage skills".into())
    );
    // Environments that left the rail lose their sections; new ones get theirs, in rail order.
    let more = vec![
        env("wsl:Debian", "Debian", EnvState::Connected),
        env("native", "Windows", EnvState::Connected),
    ];
    assert_eq!(page.sync(&more), ["wsl:Debian"]);
    assert_eq!(
        page.sections().iter().map(|s| s.env.as_str()).collect::<Vec<_>>(),
        ["wsl:Debian", "native"]
    );
    assert_eq!(page.sections()[1].label, "Windows");
    assert!(matches!(body(&page, "native"), Body::Rows(_)));
}

#[test]
fn paths_show_the_stub_directory_under_home() {
    assert_eq!(
        display_path("/home/u/.claude/skills/zookeepr/SKILL.md", "/home/u"),
        "~/.claude/skills/zookeepr/"
    );
    assert_eq!(
        display_path("C:\\Users\\u\\.agents\\skills\\zookeepr\\SKILL.md", "C:\\Users\\u"),
        "~\\.agents\\skills\\zookeepr\\"
    );
    // A trailing separator on home, a root outside home, a file that is not SKILL.md, an unknown home.
    assert_eq!(display_path("/home/u/x/SKILL.md", "/home/u/"), "~/x/");
    assert_eq!(
        display_path("/tmp/h/skills/claude/zookeepr/SKILL.md", "/home/u"),
        "/tmp/h/skills/claude/zookeepr/"
    );
    assert_eq!(display_path("/home/u/x/NOTES.md", "/home/u"), "~/x/NOTES.md");
    assert_eq!(display_path("/home/u/x/skill.md", "/home/u"), "~/x/");
    assert_eq!(display_path("/home/u/x/SKILL.md", ""), "/home/u/x/");
    assert_eq!(display_path("/home/user2/x/SKILL.md", "/home/u"), "/home/user2/x/");
    assert_eq!(display_path("SKILL.md", ""), "SKILL.md");
    assert_eq!(display_path("/home/u", "/home/u"), "/home/u");
}

#[test]
fn targets_name_their_harnesses() {
    assert_eq!(target_harnesses(SkillTarget::Claude), [Harness::Claude]);
    assert_eq!(
        target_harnesses(SkillTarget::Agents),
        [Harness::Codex, Harness::Pi, Harness::Omp]
    );
}

#[test]
fn start_line_names_the_distro() {
    assert_eq!(start_line("wsl:Arch"), "Start Arch to manage skills");
    assert_eq!(start_line("wsl:Ubuntu-22.04"), "Start Ubuntu-22.04 to manage skills");
}

fn chord(key: Key, ctrl: bool, shift: bool, alt: bool) -> Chord {
    Chord { ctrl, shift, alt, key }
}

#[test]
fn page_keys() {
    let bare = |key| PageKey::from_chord(Chord::bare(key));
    assert_eq!(bare(Key::Tab), Some(PageKey::Next));
    assert_eq!(bare(Key::Down), Some(PageKey::Next));
    assert_eq!(bare(Key::Up), Some(PageKey::Prev));
    assert_eq!(bare(Key::Enter), Some(PageKey::Activate));
    assert_eq!(bare(Key::Space), Some(PageKey::Activate));
    assert_eq!(bare(Key::Escape), Some(PageKey::Close));
    assert_eq!(bare(Key::Left), None);
    assert_eq!(bare(Key::Char('a')), None);
    assert_eq!(
        PageKey::from_chord(chord(Key::Tab, false, true, false)),
        Some(PageKey::Prev)
    );
    // Other modifiers turn a page key into a chord the page does not own.
    assert_eq!(PageKey::from_chord(chord(Key::Tab, true, true, false)), None);
    assert_eq!(PageKey::from_chord(chord(Key::Tab, false, true, true)), None);
    assert_eq!(PageKey::from_chord(chord(Key::Tab, true, false, false)), None);
    for key in [Key::Down, Key::Up, Key::Enter, Key::Space, Key::Escape] {
        assert_eq!(PageKey::from_chord(chord(key, true, false, false)), None, "{key:?}");
        assert_eq!(PageKey::from_chord(chord(key, false, true, false)), None, "{key:?}");
        assert_eq!(PageKey::from_chord(chord(key, false, false, true)), None, "{key:?}");
    }
}

#[test]
fn copy_matches_the_ui_spec() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table =
        toml::from_str(&std::fs::read_to_string(&path).expect("read ui-spec.toml")).expect("parse ui-spec.toml");
    let copy = &spec["copy"];
    let list = |key: &str| -> Vec<String> {
        copy[key]
            .as_array()
            .unwrap_or_else(|| panic!("copy.{key}"))
            .iter()
            .map(|v| v.as_str().unwrap_or_default().to_owned())
            .collect()
    };
    use SkillState::*;
    assert_eq!(
        list("skills_statuses"),
        [NotInstalled, Installed, UpdateAvailable, Modified].map(status_label)
    );
    assert_eq!(
        list("skills_actions"),
        [Action::Install, Action::Update, Action::Remove].map(Action::label)
    );
    let text = |key: &str| copy[key].as_str().unwrap_or_else(|| panic!("copy.{key}")).to_owned();
    assert_eq!(text("skills_start_env"), "Start {distro} to manage skills");
    assert_eq!(text("skills_target_claude"), target_label(SkillTarget::Claude));
    assert_eq!(text("skills_target_agents"), target_label(SkillTarget::Agents));
    assert_eq!(text("skills_title"), TITLE);
    assert_eq!(text("skills_about"), ABOUT);
}
