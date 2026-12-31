use zookeepr_proto::model::{Creator, EnvPath, TypedAgent};

use super::*;

const U: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";
const LIMITS: ClosedLimits = ClosedLimits { tabs: 3, days: 7 };

fn rec(n: u32, kind: TermKind, argv: &[&str]) -> TerminalRec {
    TerminalRec {
        input_left: None,
        id: TermId::from_u32(n),
        worktree: EnvPath("/w".into()),
        kind,
        argv: argv.iter().map(|word| (*word).to_owned()).collect(),
        start_cwd: EnvPath("/w".into()),
        last_cwd: Some(EnvPath("/w/sub".into())),
        title_user: None,
        size: (80, 24),
        state: TermState::Running,
        status: AgentStatus {
            msg: Some("approve Bash: cargo test".into()),
            ..AgentStatus::default()
        },
        created_by: Creator::App,
        pid_start: Some((1, 2)),
        retry: None,
        session_ambiguous: false,
        typed_agent: None,
        quiet: true,
        unread_hold: true,
        pinned: false,
        pinned_here: false,
        program: None,
        folders: Default::default(),
        style: Default::default(),
    }
}

fn agent() -> TermKind {
    TermKind::Agent {
        harness: "claude".into(),
        session_id: U.into(),
    }
}

/// Nothing of the program is kept: no command line with a prompt, no status line, no process.
#[test]
fn a_note_holds_the_session_or_folder_and_no_program_or_prompt() {
    // AC-PERSIST-34
    let command = TermKind::Command {
        argv: vec!["curl".into(), "-H".into(), "token".into()],
    };
    let shell = note(&rec(1, command, &["curl", "-H", "token"]), 5).unwrap().terminal;
    assert_eq!((shell.kind, shell.argv.len()), (TermKind::Shell, 0));
    assert_eq!((shell.status, shell.pid_start), (AgentStatus::default(), None));
    let prompted = rec(2, agent(), &["claude", "--session-id", U, "--", "the secret plan"]);
    let kept = note(&prompted, 5).unwrap().terminal;
    // Its name alone says that there was nothing to repeat; the notes of alpha 7 had not even that.
    assert_eq!(
        (&kept.argv[..], &kept.kind),
        (&["claude".to_owned()][..], &prompted.kind)
    );
    assert!(kept.quiet && !kept.unread_hold);
    // The options it had come back with it, a restriction among them, without the prompt.
    let restricted = ["claude", "--session-id", U, "--tools", "Read", "--", "the secret plan"];
    let kept = note(&rec(2, agent(), &restricted), 5).unwrap().terminal;
    assert_eq!(kept.argv, ["claude", "--tools", "Read"]);
    // One that cannot be repeated is not forgotten: the tab says so instead of opening without it.
    let secret = ["claude", "--session-id", U, "--tools", "sk-1", "--", "the secret plan"];
    let kept = note(&rec(2, agent(), &secret), 5).unwrap().terminal;
    assert_eq!(kept.argv, ["claude", options::RESTRICTION_LOST]);
    // Options without a prompt are what a session with nothing to resume starts with again.
    let plain = rec(3, agent(), &["claude", "--session-id", U, "--model", "opus"]);
    assert_eq!(note(&plain, 5).unwrap().terminal.argv, plain.argv);
    let mut typed = rec(4, TermKind::Shell, &[]);
    typed.typed_agent = Some(TypedAgent {
        harness: "claude".into(),
        session_id: U.into(),
        path: None,
        seq: 1,
        resumed: true,
        options: Vec::new(),
    });
    assert!(!note(&typed, 5).unwrap().terminal.typed_agent.unwrap().resumed);
    assert_eq!(note(&rec(5, TermKind::Unknown, &[]), 5), None);
}

#[test]
fn only_the_last_and_the_recent_notes_are_kept() {
    // AC-PERSIST-34
    let now = 30 * DAY_MS;
    let mut closed: Vec<ClosedRec> = [(1, 8 * DAY_MS), (2, 7 * DAY_MS), (3, DAY_MS), (4, 2), (5, 1)]
        .map(|(n, ago)| note(&rec(n, TermKind::Shell, &[]), now - ago).unwrap())
        .to_vec();
    let ids = |closed: &[ClosedRec]| closed.iter().map(|note| note.terminal.id.clone()).collect::<Vec<_>>();
    let [_, two, three, four, five] = [1, 2, 3, 4, 5].map(TermId::from_u32);
    // At seven days to the millisecond a note is still there; then only the last three.
    prune(&mut closed, now, ClosedLimits { tabs: 9, ..LIMITS });
    assert_eq!(ids(&closed), [two, three.clone(), four.clone(), five.clone()]);
    prune(&mut closed, now, LIMITS);
    assert_eq!(ids(&closed), [three, four, five]);
    prune(&mut closed, now, ClosedLimits { tabs: 0, days: 7 });
    assert!(closed.is_empty());
}

#[test]
fn a_tab_comes_back_where_it_was_and_not_without_its_worktree() {
    // AC-PERSIST-35
    let note_of = |n, kind, worktree: &str| {
        let mut rec = rec(n, kind, &[]);
        rec.worktree = EnvPath(worktree.into());
        note(&rec, 100).unwrap()
    };
    let shell = note_of(1, TermKind::Shell, "/w");
    let all = |_: &str| true;
    assert_eq!(folder(&shell, &all), Some("/w/sub"));
    assert_eq!(folder(&shell, &|dir| dir != "/w/sub"), Some("/w"));
    assert_eq!(folder(&shell, &|dir| dir != "/w"), None, "the worktree is gone");
    // An agent's session belongs to the folder it started in.
    assert_eq!(folder(&note_of(2, agent(), "/w"), &all), Some("/w"));

    let closed = [note_of(1, TermKind::Shell, "/w"), note_of(2, agent(), "/gone")];
    let is_dir = |dir: &str| dir.starts_with("/w");
    let listed = HashSet::from([EnvPath("/w".into()), EnvPath("/gone".into())]);
    let shown = rows(&closed, &is_dir, &listed);
    assert_eq!((shown.len(), shown[0].off_list), (1, false));
    assert_eq!((shown[0].title.as_str(), shown[0].harness.as_deref()), ("sub", None));
    // The last closed one that can be opened, not the last closed.
    let last = choose(&closed, None, &is_dir, &listed).unwrap();
    assert_eq!(last.terminal.id, TermId::from_u32(1));
    let two = TermId::from_u32(2);
    assert_eq!(choose(&closed, Some(&two), &is_dir, &listed), None);
    // Off the list it is told, and opened by its name alone: there it hears why not.
    let off = HashSet::from([EnvPath("/gone".into())]);
    assert!(rows(&closed, &is_dir, &off)[0].off_list);
    assert_eq!(choose(&closed, None, &is_dir, &off), None);
    assert!(choose(&closed, Some(&TermId::from_u32(1)), &is_dir, &off).is_some());
}
