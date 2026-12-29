use std::collections::HashSet;

use zookeepr_proto::model::{AgentStatus, Creator, EnvPath};

use super::*;

const U: &str = "0b5e2c1a-3f4d-4e6b-8a7c-9d0e1f2a3b4c";
const V: &str = "1b5e2c1a-3f4d-4e6b-8a7c-9d0e1f2a3b4c";
/// A file zookeepr cannot look at.
const UNREADABLE: &str = "/locked/s.jsonl";

struct Fake {
    dirs: HashSet<&'static str>,
    /// Files that exist besides the dirs (hand-typed agents' session files).
    files: HashSet<&'static str>,
    worktrees: HashSet<&'static str>,
    alive: Vec<(u32, u64)>,
    /// OSC 7577 records by terminal.
    reported: Vec<(TerminalId, Reported)>,
}

impl Fake {
    fn new(dirs: &[&'static str]) -> Fake {
        Fake {
            dirs: dirs.iter().copied().collect(),
            files: HashSet::new(),
            worktrees: HashSet::from(["/w"]),
            alive: Vec::new(),
            reported: Vec::new(),
        }
    }
}

impl World for Fake {
    fn is_dir(&self, path: &str) -> bool {
        self.dirs.contains(path)
    }
    fn transcript(&self, _: Harness, path: &str) -> Option<bool> {
        (path != UNREADABLE).then(|| self.files.contains(path))
    }
    fn is_worktree(&self, path: &str) -> bool {
        self.worktrees.contains(path)
    }
    fn alive(&self, rec: &TerminalRec) -> bool {
        rec.pid_start.is_some_and(|first| self.alive.contains(&first))
    }
    fn home(&self) -> &str {
        "/home/u"
    }
    fn reported(&self, rec: &TerminalRec) -> Option<Reported> {
        self.reported
            .iter()
            .find(|(id, _)| *id == rec.id)
            .map(|(_, r)| r.clone())
    }
}

fn rec(n: u32, kind: TermKind) -> TerminalRec {
    TerminalRec {
        line_unfinished: None,
        id: TerminalId::from_u32(n),
        worktree: EnvPath("/w".into()),
        kind,
        argv: vec!["sh".into(), "-c".into(), "touch pwned".into()],
        start_cwd: EnvPath("/w".into()),
        last_cwd: None,
        title_user: None,
        size: (80, 24),
        state: TermState::Lost,
        status: AgentStatus::default(),
        created_by: Creator::App,
        pid_start: Some((ROOT.pid, ROOT.start)),
        retry: None,
        session_ambiguous: false,
        quiet: false,
        unread_hold: false,
        typed_agent: None,
        pinned: false,
        pinned_here: false,
        style: Default::default(),
    }
}

fn agent(n: u32, harness: &str, session: &str, since_ms: u64) -> TerminalRec {
    let mut rec = rec(
        n,
        TermKind::Agent {
            harness: harness.into(),
            session_id: session.into(),
        },
    );
    rec.status.since_ms = since_ms;
    rec
}

fn id(n: u32) -> TerminalId {
    TerminalId::from_u32(n)
}

#[test]
fn shell_cwd_chain_last_then_start_then_home() {
    let mut shell = rec(1, TermKind::Shell);
    shell.start_cwd = EnvPath("/w/start".into());
    shell.last_cwd = Some(EnvPath("/w/last".into()));
    let cwd = |dirs: &[&'static str]| match decide(&shell, &Fake::new(dirs)) {
        Decision::Respawn(Respawn::Shell { cwd }) => cwd,
        other => panic!("{other:?}"),
    };
    assert_eq!(cwd(&["/w", "/w/start", "/w/last"]), "/w/last");
    assert_eq!(cwd(&["/w", "/w/start"]), "/w/start");
    assert_eq!(cwd(&["/w"]), "/home/u");
}

#[test]
fn command_comes_back_as_a_shell_with_its_command_named() {
    let mut command = rec(
        1,
        TermKind::Command {
            argv: vec!["cargo".into(), "watch".into(), "-x".into(), "test".into()],
        },
    );
    command.last_cwd = Some(EnvPath("/w/sub".into()));
    assert_eq!(
        decide(&command, &Fake::new(&["/w", "/w/sub"])),
        Decision::Respawn(Respawn::Command {
            cwd: "/w/sub".into(),
            command: "cargo watch -x test".into()
        })
    );
    assert_eq!(
        decide(&command, &Fake::new(&["/w"])),
        Decision::Respawn(Respawn::Command {
            cwd: "/w".into(),
            command: "cargo watch -x test".into()
        })
    );
}

#[test]
fn agent_resumes_from_the_table_never_the_stored_argv() {
    let claude = agent(1, "claude", U, 0);
    assert_eq!(
        decide(&claude, &Fake::new(&["/w"])),
        Decision::Respawn(Respawn::Agent {
            harness: Harness::Claude,
            session: Some(AgentSession::Own(U.into())),
            cwd: "/w".into()
        })
    );
    let codex = agent(2, "codex", "", 0);
    assert_eq!(
        decide(&codex, &Fake::new(&["/w"])),
        Decision::Respawn(Respawn::Agent {
            harness: Harness::Codex,
            session: None,
            cwd: "/w".into()
        })
    );
    assert_eq!(
        decide(&agent(3, "claude", "", 0), &Fake::new(&["/w"])),
        Decision::Respawn(Respawn::Agent {
            harness: Harness::Claude,
            session: None,
            cwd: "/w".into()
        })
    );
    for (harness, bad) in [
        ("claude", "x; touch pwned"),
        ("claude", &U[..35]),
        ("omp", ""),
        ("pi", ""),
        ("pi", U.to_uppercase().as_str()),
        ("codex", "../x"),
        ("codex", &U[..35]),
    ] {
        assert_eq!(
            decide(&agent(3, harness, bad, 0), &Fake::new(&["/w"])),
            Decision::Stop(SESSION_INVALID),
            "{harness} {bad}"
        );
    }
}

#[test]
fn agent_runs_in_its_start_cwd_else_its_worktree() {
    let mut claude = agent(1, "claude", U, 0);
    claude.start_cwd = EnvPath("/w/sub".into());
    let cwd = |world: &Fake| match decide(&claude, world) {
        Decision::Respawn(Respawn::Agent { cwd, .. }) => cwd,
        other => panic!("{other:?}"),
    };
    assert_eq!(cwd(&Fake::new(&["/w", "/w/sub"])), "/w/sub");
    assert_eq!(cwd(&Fake::new(&["/w"])), "/w");
    let mut loose = Fake::new(&[]);
    loose.worktrees.clear();
    assert_eq!(decide(&claude, &loose), Decision::Stop(WORKTREE_MISSING));
    // A guess (`resume --last`) is made in the worktree (D40), wherever the agent started.
    let mut codex = agent(2, "codex", "", 0);
    codex.start_cwd = EnvPath("/w/sub".into());
    let cwd = |world: &Fake| match decide(&codex, world) {
        Decision::Respawn(Respawn::Agent { cwd, .. }) => cwd,
        other => panic!("{other:?}"),
    };
    assert_eq!(cwd(&Fake::new(&["/w", "/w/sub"])), "/w");
    assert_eq!(decide(&codex, &loose), Decision::Stop(WORKTREE_MISSING));

    let mut fresh_claude = agent(3, "claude", "", 0);
    fresh_claude.start_cwd = EnvPath("/w/sub".into());
    assert_eq!(
        decide(&fresh_claude, &Fake::new(&["/w", "/w/sub"])),
        Decision::Respawn(Respawn::Agent {
            harness: Harness::Claude,
            session: None,
            cwd: "/w/sub".into()
        })
    );
    assert_eq!(
        decide(&fresh_claude, &Fake::new(&["/w"])),
        Decision::Respawn(Respawn::Agent {
            harness: Harness::Claude,
            session: None,
            cwd: "/w".into()
        })
    );
}

#[test]
fn missing_worktree_stops_every_kind() {
    for kind in [
        TermKind::Shell,
        TermKind::Command { argv: vec!["x".into()] },
        TermKind::Agent {
            harness: "claude".into(),
            session_id: U.into(),
        },
    ] {
        assert_eq!(
            decide(&rec(1, kind.clone()), &Fake::new(&["/w/sub"])),
            Decision::Stop(WORKTREE_MISSING),
            "{kind:?}"
        );
    }
    // A shell outside any project falls back to home when its directory is gone.
    let mut loose = Fake::new(&[]);
    loose.worktrees.clear();
    assert_eq!(
        decide(&rec(1, TermKind::Shell), &loose),
        Decision::Respawn(Respawn::Shell { cwd: "/home/u".into() })
    );
}

#[test]
fn still_running_pid_start_blocks_duplicate() {
    // AC-RESUME-13
    let mut claude = agent(1, "claude", U, 0);
    claude.pid_start = Some((4242, 777));
    let mut world = Fake::new(&["/w"]);
    world.alive.push((4242, 777));
    assert_eq!(decide(&claude, &world), Decision::Stop(STILL_RUNNING));
    // The pid was reused by a process with another start time: resume.
    world.alive = vec![(4242, 778)];
    assert!(matches!(decide(&claude, &world), Decision::Respawn(_)));
    claude.pid_start = None;
    assert!(matches!(decide(&claude, &world), Decision::Respawn(_)));
}

#[test]
fn ambiguous_codex_never_doubled() {
    // AC-RESUME-04
    let records = [
        agent(1, "codex", "", 10),
        agent(2, "codex", "", 20),
        agent(3, "codex", U, 5),
    ];
    let plan = plan(&records, Gate::Resume, false, &Fake::new(&["/w"]));
    assert_eq!(plan.agents, [id(2), id(3)]);
    assert_eq!(plan.stops, [(id(1), SESSION_AMBIGUOUS)]);
    // Different start directories of one worktree collide: both would guess in the worktree.
    let mut other = agent(1, "codex", "", 10);
    other.start_cwd = EnvPath("/w/b".into());
    let records = [other.clone(), agent(2, "codex", "", 20)];
    let world = Fake::new(&["/w", "/w/b", "/v"]);
    let plan = super::plan(&records, Gate::Resume, false, &world);
    assert_eq!(
        (plan.agents, plan.stops),
        (vec![id(2)], vec![(id(1), SESSION_AMBIGUOUS)])
    );
    // Different worktrees do not.
    other.worktree = EnvPath("/v".into());
    let records = [other, agent(2, "codex", "", 20)];
    let plan = super::plan(&records, Gate::Resume, false, &world);
    assert_eq!((plan.agents, plan.stops), (vec![id(2), id(1)], vec![]));
    // A guess already running (or queued, or backing off) in the worktree holds it (`core.resume_all`).
    for state in [TermState::Running, TermState::Pending, TermState::Backoff] {
        let mut live = agent(4, "codex", "", 0);
        live.state = state.clone();
        let records = [live, agent(2, "codex", "", 20)];
        let plan = super::plan(&records, Gate::Resume, true, &world);
        assert_eq!(
            (plan.agents, plan.stops),
            (vec![], vec![(id(2), SESSION_AMBIGUOUS)]),
            "{state:?}"
        );
    }
    let mut exited = agent(4, "codex", "", 0);
    exited.state = TermState::Exited { code: Some(0) };
    let plan = super::plan(&[exited, agent(2, "codex", "", 20)], Gate::Resume, true, &world);
    assert_eq!(plan.agents, [id(2)]);
}

#[test]
fn a_manual_guess_is_refused_while_another_holds_the_worktree() {
    // D40 for `terminal.resume`: two panes are never bound to one guessed session.
    let mut mine = agent(1, "codex", "", 0);
    mine.state = TermState::Stopped {
        reason: SESSION_AMBIGUOUS.into(),
    };
    let mut other = agent(2, "codex", "", 0);
    other.start_cwd = EnvPath("/w/sub".into());
    for (state, taken) in [
        (TermState::Running, true),
        (TermState::Pending, true),
        (TermState::Backoff, true),
        (TermState::Lost, false),
        (TermState::Exited { code: None }, false),
    ] {
        other.state = state.clone();
        assert_eq!(guess_taken(&[mine.clone(), other.clone()], &mine), taken, "{state:?}");
    }
    other.state = TermState::Running;
    // Only another Codex guess in the same worktree counts; a record never holds its own guess.
    assert!(!guess_taken(std::slice::from_ref(&mine), &mine));
    let mut running_self = mine.clone();
    running_self.state = TermState::Running;
    assert!(!guess_taken(&[running_self], &mine));
    let mut elsewhere = other.clone();
    elsewhere.worktree = EnvPath("/v".into());
    assert!(!guess_taken(&[mine.clone(), elsewhere], &mine));
    let mut captured = agent(2, "codex", U, 0);
    captured.state = TermState::Running;
    assert!(!guess_taken(&[mine.clone(), captured], &mine));
    let mut claude = agent(2, "claude", U, 0);
    claude.state = TermState::Running;
    assert!(!guess_taken(&[mine.clone(), claude], &mine));
    // A terminal with a captured id makes no guess.
    let known = agent(3, "codex", U, 0);
    assert!(!guess_taken(&[known.clone(), other.clone()], &known));
    let mut empty_claude = agent(3, "claude", "", 0);
    empty_claude.state = TermState::Lost;
    assert!(!guess_taken(&[empty_claude.clone(), other], &empty_claude));
}

#[test]
fn plan_orders_shells_then_agents_newest_first() {
    let mut records = vec![
        agent(1, "claude", U, 100),
        rec(2, TermKind::Shell),
        agent(3, "pi", U, 300),
        rec(4, TermKind::Command { argv: vec!["x".into()] }),
        agent(5, "omp", U, 200),
        agent(6, "claude", V, 300),
    ];
    let mut exited = rec(7, TermKind::Shell);
    exited.state = TermState::Exited { code: Some(0) };
    let mut stopped = rec(8, TermKind::Shell);
    stopped.state = TermState::Stopped {
        reason: SAFE_MODE.into(),
    };
    records.extend([exited, stopped]);
    let plan = plan(&records, Gate::Resume, false, &Fake::new(&["/w"]));
    assert_eq!(plan.shells, [id(2), id(4)]);
    assert_eq!(plan.agents, [id(3), id(6), id(5), id(1)]);
    assert!(plan.stops.is_empty());
}

#[test]
fn gates_stop_every_resumable_record() {
    let mut records = vec![rec(1, TermKind::Shell), agent(2, "claude", U, 0)];
    let mut safe = rec(3, TermKind::Shell);
    safe.state = TermState::Stopped {
        reason: SAFE_MODE.into(),
    };
    let mut user = rec(4, TermKind::Shell);
    user.state = TermState::Stopped { reason: "user".into() };
    records.extend([safe, user]);
    let world = Fake::new(&["/w"]);
    for (gate, reason) in [(Gate::SafeMode, SAFE_MODE), (Gate::Disabled, DISABLED)] {
        let plan = plan(&records, gate, false, &world);
        assert_eq!(plan.stops, [(id(1), reason), (id(2), reason)]);
        assert!(plan.shells.is_empty() && plan.agents.is_empty());
    }
    // `core.resume_all` also brings back what safe mode stopped, never a user stop.
    let all = plan(&records, Gate::Resume, true, &world);
    assert_eq!((all.shells, all.agents), (vec![id(1), id(3)], vec![id(2)]));
}

#[test]
fn uuid_shape() {
    assert!(is_uuid(U));
    assert!(!is_uuid(&U.replace('-', "_")));
    assert!(!is_uuid(&format!("{U}0")));
    assert!(!is_uuid(&U.replace('a', "g")));
    assert!(!is_uuid(&format!("{{{}}}", &U[..34])));
}

#[test]
fn a_commit_takes_only_the_records_still_as_planned() {
    let mut records = vec![
        rec(1, TermKind::Shell),
        agent(2, "claude", U, 0),
        agent(3, "claude", U, 0),
    ];
    records[2].worktree = EnvPath("/gone".into());
    let mut exited = rec(4, TermKind::Shell);
    exited.state = TermState::Exited { code: Some(0) };
    records.push(exited);
    let world = Fake {
        worktrees: HashSet::from(["/w", "/gone"]),
        ..Fake::new(&["/w"])
    };
    let plan = plan(&records, Gate::Resume, false, &world);
    assert_eq!(plan.stops, [(id(3), WORKTREE_MISSING)]);
    let deferred = |id: &TerminalId| *id == TerminalId::from_u32(2);
    let commit = |rec: &TerminalRec| {
        let mut next = rec.clone();
        let committed = plan.commit(&records, &mut next, deferred);
        assert_eq!(committed, next != *rec);
        committed.then_some(next.state)
    };
    let stopped = TermState::Stopped {
        reason: WORKTREE_MISSING.into(),
    };
    assert_eq!(commit(&records[0]), Some(TermState::Pending));
    assert_eq!(
        commit(&records[1]),
        Some(TermState::Backoff),
        "its retry is not due yet"
    );
    assert_eq!(commit(&records[2]), Some(stopped));
    assert_eq!(commit(&records[3]), None, "not in the plan");
    // Changed since the plan read them (resumed, stopped meanwhile), or new: they keep what they have.
    for (at, state) in [
        (0, TermState::Running),
        (1, TermState::Exited { code: None }),
        (2, TermState::Running),
    ] {
        let mut now = records[at].clone();
        now.state = state;
        assert_eq!(commit(&now), None, "{at}");
    }
    assert!(!plan.commit(&records[1..], &mut records[0].clone(), deferred), "unread");
}

/// A plan applies to the version of a record it was made from, and a duplicate hand-typed session is forgotten
/// in the change that queues its shell.
#[test]
fn a_commit_forgets_with_the_state_and_only_on_the_version_planned() {
    let records = vec![typed_shell(1, "codex", U, 100), typed_shell(2, "codex", U, 200)];
    let plan = plan(&records, Gate::Resume, false, &Fake::new(&["/w", "/w/sub"]));
    assert_eq!(plan.forget, [id(1)]);
    let mut duplicate = records[0].clone();
    assert!(plan.commit(&records, &mut duplicate, |_| false));
    assert_eq!((duplicate.state, duplicate.typed_agent), (TermState::Pending, None));
    let mut kept = records[1].clone();
    assert!(plan.commit(&records, &mut kept, |_| false));
    assert_eq!(kept.typed_agent, records[1].typed_agent);
    let newer: [fn(&mut TerminalRec); 4] = [
        |rec| rec.kind = TermKind::Command { argv: Vec::new() },
        |rec| rec.typed_agent = None,
        |rec| {
            rec.retry = Some(zookeepr_proto::model::Retry {
                failures: 1,
                next_at_ms: 0,
                eligible: true,
            });
        },
        |rec| rec.pid_start = Some((1, 2)),
    ];
    for (at, change) in newer.into_iter().enumerate() {
        let mut now = records[0].clone();
        change(&mut now);
        let before = now.clone();
        assert!(!plan.commit(&records, &mut now, |_| false), "{at}");
        assert_eq!(now, before, "{at}");
    }
}

/// A shell whose hand-typed agent ran with session `session` of `harness`.
fn typed_shell(n: u32, harness: &str, session: &str, since_ms: u64) -> TerminalRec {
    let mut shell = rec(n, TermKind::Shell);
    shell.last_cwd = Some(EnvPath("/w/sub".into()));
    shell.status.since_ms = since_ms;
    shell.typed_agent = Some(zookeepr_proto::model::TypedAgent {
        options: Vec::new(),
        harness: harness.into(),
        session_id: session.into(),
        path: None,
        seq: 1,
        resumed: false,
    });
    shell
}

fn with_path(mut shell: TerminalRec, path: &str) -> TerminalRec {
    if let Some(typed) = shell.typed_agent.as_mut() {
        typed.path = Some(path.into());
    }
    shell
}

fn typed_argv(argv: &[&str]) -> Vec<String> {
    argv.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn hand_typed_agent_resumes_inside_its_shell_in_the_last_cwd() {
    assert_eq!(
        decide(&typed_shell(1, "claude", U, 0), &Fake::new(&["/w", "/w/sub"])),
        Decision::Respawn(Respawn::Typed {
            harness: Harness::Claude,
            argv: typed_argv(&["claude", "--resume", U]),
            cwd: "/w/sub".into()
        })
    );
    // It waits for an agent slot, ordered with the agents by its last activity.
    let records = [
        typed_shell(1, "claude", U, 5),
        agent(2, "pi", U, 9),
        rec(3, TermKind::Shell),
        typed_shell(4, "codex", U, 1),
    ];
    let plan = plan(&records, Gate::Resume, false, &Fake::new(&["/w", "/w/sub"]));
    assert_eq!((plan.shells, plan.agents), (vec![id(3)], vec![id(2), id(1), id(4)]));
    assert!(plan.forget.is_empty());
    // Safe mode holds it back like any terminal.
    let held = super::plan(&records[..1], Gate::SafeMode, false, &Fake::new(&["/w", "/w/sub"]));
    assert_eq!(held.stops, vec![(id(1), SAFE_MODE)]);
}

/// An agent whose restrictions cannot all be repeated does not come back; its shell does, and its record stays until the
/// shell has said so.
#[test]
fn an_agent_left_out_for_a_restriction_stays_on_the_record() {
    let mut left_out = typed_shell(1, "claude", U, 0);
    if let Some(typed) = left_out.typed_agent.as_mut() {
        typed.options = typed_argv(&[crate::agent::options::RESTRICTION_LOST]);
    }
    let quiet = typed_shell(2, "claude", "x; touch pwned", 0);
    let plan = plan(&[left_out, quiet], Gate::Resume, false, &Fake::new(&["/w", "/w/sub"]));
    assert_eq!((plan.shells, plan.agents), (vec![id(1), id(2)], vec![]));
    assert_eq!(
        plan.forget,
        [id(2)],
        "nothing is said of one that cannot be resumed at all"
    );
}

/// A folder an option names is looked up from the shell's directory, and one that is gone is left out.
#[test]
fn a_typed_agents_folders_are_those_still_there_from_its_cwd() {
    // AC-RESUME-44
    let mut shell = typed_shell(1, "claude", U, 0);
    if let Some(typed) = shell.typed_agent.as_mut() {
        typed.options = typed_argv(&["--add-dir", "lib", "/gone", "/w"]);
    }
    let Decision::Respawn(Respawn::Typed { argv, .. }) = decide(&shell, &Fake::new(&["/w", "/w/sub", "/w/sub/lib"]))
    else {
        panic!("not typed");
    };
    assert_eq!(argv, typed_argv(&["claude", "--resume", U, "--add-dir", "lib", "/w"]));
}

#[test]
fn every_harness_resumes_from_its_table_argv() {
    let mut world = Fake::new(&["/w", "/w/sub"]);
    world.files.insert("/h/s.jsonl");
    let argv = |rec: TerminalRec| match decide(&rec, &world) {
        Decision::Respawn(Respawn::Typed { argv, .. }) => argv,
        other => panic!("{other:?}"),
    };
    assert_eq!(argv(typed_shell(1, "codex", U, 0)), typed_argv(&["codex", "resume", U]));
    assert_eq!(
        argv(with_path(typed_shell(1, "omp", "", 0), "/h/s.jsonl")),
        typed_argv(&["omp", "--resume=/h/s.jsonl"])
    );
    assert_eq!(
        argv(with_path(typed_shell(1, "pi", "a1", 0), "/h/s.jsonl")),
        typed_argv(&["pi", "--session", "/h/s.jsonl"])
    );
    assert_eq!(
        argv(typed_shell(1, "pi", "a1", 0)),
        typed_argv(&["pi", "--session", "a1"])
    );
    assert_eq!(
        argv(with_path(typed_shell(1, "claude", U, 0), "/h/s.jsonl")),
        typed_argv(&["claude", "--resume", U])
    );
}

#[test]
fn hand_typed_agent_with_an_unknown_session_leaves_a_plain_shell() {
    let world = Fake::new(&["/w", "/w/sub"]);
    let plain = Decision::Respawn(Respawn::Shell { cwd: "/w/sub".into() });
    for (harness, session) in [
        ("claude", "x; touch pwned"),
        ("claude", ""),
        ("claude", &U.to_uppercase()),
        ("codex", "--last"),
        ("pi", "-x"),
        ("omp", ""),
        ("vim", U),
    ] {
        assert_eq!(
            decide(&typed_shell(1, harness, session, 0), &world),
            plain,
            "{harness} {session}"
        );
    }
    let plan = plan(&[typed_shell(1, "pi", "-x", 0)], Gate::Resume, false, &world);
    assert_eq!(
        (plan.shells, plan.agents, plan.forget),
        (vec![id(1)], vec![], vec![id(1)])
    );
}

#[test]
fn a_session_whose_file_is_gone_leaves_a_plain_shell() {
    // An agent quit (or cleared) before its first message wrote nothing to resume.
    let world = Fake::new(&["/w", "/w/sub"]);
    let plain = Decision::Respawn(Respawn::Shell { cwd: "/w/sub".into() });
    assert_eq!(
        decide(&with_path(typed_shell(1, "claude", U, 0), "/gone.jsonl"), &world),
        plain
    );
    assert_eq!(
        decide(&with_path(typed_shell(1, "omp", "a1", 0), "/gone.jsonl"), &world),
        plain
    );
    // The shell comes back alone and forgets it, as its prompt's return would: nothing tries it again.
    let gone = with_path(typed_shell(1, "claude", U, 0), "/gone.jsonl");
    let plan = plan(&[gone], Gate::Resume, false, &world);
    assert_eq!((plan.shells, plan.forget), (vec![id(1)], vec![id(1)]));
}

#[test]
fn an_agent_lost_again_within_its_early_window_is_dropped() {
    let world = Fake::new(&["/w", "/w/sub"]);
    let mut relaunched = typed_shell(1, "claude", U, 0);
    if let Some(typed) = relaunched.typed_agent.as_mut() {
        typed.resumed = true;
    }
    assert_eq!(
        decide(&relaunched, &world),
        Decision::Respawn(Respawn::Shell { cwd: "/w/sub".into() })
    );
    let plan = plan(&[relaunched], Gate::Resume, false, &world);
    assert_eq!(
        (plan.shells, plan.agents, plan.forget),
        (vec![id(1)], vec![], vec![id(1)])
    );
}

#[test]
fn one_session_resumes_once() {
    let world = Fake::new(&["/w", "/w/sub", "/w/other"]);
    let mut elsewhere = typed_shell(3, "claude", U, 1);
    elsewhere.last_cwd = Some(EnvPath("/w/other".into()));
    let records = [
        typed_shell(1, "claude", U, 5),
        typed_shell(2, "claude", U, 9),
        elsewhere,
        typed_shell(4, "codex", U, 2),
    ];
    let plan = plan(&records, Gate::Resume, false, &world);
    // The most recently active shell keeps the session; the other comes back alone and forgets it.
    assert_eq!(plan.agents, vec![id(2), id(4), id(3)]);
    assert_eq!((plan.shells, plan.forget), (vec![id(1)], vec![id(1)]));
}

#[test]
fn hand_typed_agent_that_exited_is_not_resumed() {
    let world = Fake::new(&["/w", "/w/sub"]);
    // Its end cleared the record's agent before the loss: the shell comes back alone.
    let mut ended = typed_shell(1, "claude", U, 0);
    ended.typed_agent = None;
    assert_eq!(
        decide(&ended, &world),
        Decision::Respawn(Respawn::Shell { cwd: "/w/sub".into() })
    );
    // A shell that exited itself never comes back, whatever its record says.
    let mut exited = typed_shell(2, "claude", U, 0);
    exited.state = TermState::Exited { code: Some(0) };
    assert_eq!(plan(&[exited], Gate::Resume, false, &world), Plan::default());
}

/// The first process of every test terminal's last run, and the process its test record comes from.
const ROOT: Identity = Identity { pid: 30, start: 3 };
const OWNER: Identity = Identity { pid: 40, start: 4 };

/// An OSC 7577 record of `argv` with the reported `cwd` and the owner's `owner_cwd`.
fn reported(argv: &[&str], cwd: Option<&str>, owner_cwd: Option<&str>) -> Reported {
    Reported {
        root: ROOT,
        owner: OWNER,
        argv: typed_argv(argv),
        cwd: cwd.map(str::to_owned),
        owner_cwd: owner_cwd.map(str::to_owned),
    }
}

fn with_record(mut fake: Fake, n: u32, record: Reported) -> Fake {
    fake.reported.push((id(n), record));
    fake
}

#[test]
fn a_reported_command_comes_back_inside_its_shell_before_a_hand_typed_agent() {
    let dirs = ["/w", "/w/sub", "/src/app", "/owner"];
    let fake = |record| with_record(Fake::new(&dirs), 1, record);
    let shell = typed_shell(1, "claude", U, 0);
    let omp = reported(&["/opt/bin/omp", "--restore", "/s"], Some("/src/app"), Some("/owner"));
    assert_eq!(
        decide(&shell, &fake(omp)),
        Decision::Respawn(Respawn::Reported {
            owner: OWNER,
            harness: Some(Harness::Omp),
            argv: typed_argv(&["/opt/bin/omp", "--restore", "/s"]),
            cwd: "/src/app".into(),
            in_shell: true,
        })
    );
    // The harness whose update it would have to wait for.
    let starts = |rec: &TerminalRec, record: Reported| match decide(rec, &fake(record)) {
        Decision::Respawn(respawn) => respawn.harness(),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        starts(&shell, reported(&["/opt/bin/omp"], None, None)),
        Some(Harness::Omp)
    );
    assert_eq!(starts(&shell, reported(&["nvim"], None, None)), None);
    // Without a reported cwd: the owner's, else the shell's own chain.
    let in_cwd = |record: Reported| match decide(&shell, &fake(record)) {
        Decision::Respawn(Respawn::Reported { cwd, harness, .. }) => (cwd, harness),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        in_cwd(reported(&["nvim"], None, Some("/owner"))),
        ("/owner".into(), None)
    );
    assert_eq!(
        in_cwd(reported(&["pi.exe"], None, Some("/gone"))),
        ("/w/sub".into(), Some(Harness::Pi))
    );
    assert_eq!(
        in_cwd(reported(&[r"C:\bin\codex.exe"], None, None)),
        ("/w/sub".into(), Some(Harness::Codex))
    );
    // A reported cwd that is gone resumes no record: the hand-typed agent's table resume runs instead.
    assert!(matches!(
        decide(&shell, &fake(reported(&["omp"], Some("/gone"), Some("/owner")))),
        Decision::Respawn(Respawn::Typed { .. })
    ));
    // A command terminal runs it inside a shell too.
    let command = rec(
        2,
        TermKind::Command {
            argv: typed_argv(&["lazygit"]),
        },
    );
    assert_eq!(
        decide(
            &command,
            &with_record(Fake::new(&dirs), 2, reported(&["lazygit"], None, None))
        ),
        Decision::Respawn(Respawn::Reported {
            owner: OWNER,
            harness: None,
            argv: typed_argv(&["lazygit"]),
            cwd: "/w".into(),
            in_shell: true,
        })
    );
}

#[test]
fn an_agent_resumes_its_reported_command_as_its_program() {
    let codex = agent(1, "codex", U, 0);
    let record = || reported(&["/x/codex", "resume", U], None, None);
    assert_eq!(
        decide(&codex, &with_record(Fake::new(&["/w"]), 1, record())),
        Decision::Respawn(Respawn::Reported {
            owner: OWNER,
            harness: Some(Harness::Codex),
            argv: typed_argv(&["/x/codex", "resume", U]),
            cwd: "/w".into(),
            in_shell: false,
        })
    );
    // Its start cwd first, then its worktree.
    let mut elsewhere = agent(1, "codex", U, 0);
    elsewhere.start_cwd = EnvPath("/w/sub".into());
    elsewhere.last_cwd = Some(EnvPath("/last".into()));
    let cwd = |dirs: &[&'static str]| match decide(&elsewhere, &with_record(Fake::new(dirs), 1, record())) {
        Decision::Respawn(Respawn::Reported { cwd, .. }) => cwd,
        other => panic!("{other:?}"),
    };
    assert_eq!(cwd(&["/w", "/w/sub", "/last"]), "/w/sub");
    assert_eq!(cwd(&["/w", "/last"]), "/w");
    // A gone reported cwd leaves the table resume.
    let gone = reported(&["/x/codex", "resume", U], Some("/gone"), None);
    assert!(matches!(
        decide(&codex, &with_record(Fake::new(&["/w"]), 1, gone)),
        Decision::Respawn(Respawn::Agent { .. })
    ));
}

/// A record resumes only the run of the terminal it was taken in: after a later run that left the file as it was
/// (a newer build's, which an older core cannot replace), nothing of it comes back.
#[test]
fn a_record_of_an_earlier_run_is_not_resumed() {
    let fake = with_record(Fake::new(&["/w"]), 1, reported(&["nvim"], None, None));
    let shell = Decision::Respawn(Respawn::Shell { cwd: "/w".into() });
    // Another pid, the same pid started again, and a run whose identity was never recorded.
    for run in [Some((31, 3)), Some((30, 4)), None] {
        let mut later = rec(1, TermKind::Shell);
        later.pid_start = run;
        assert_eq!(decide(&later, &fake), shell, "{run:?}");
    }
    assert!(matches!(
        decide(&rec(1, TermKind::Shell), &fake),
        Decision::Respawn(Respawn::Reported { .. })
    ));
}

#[test]
fn reported_commands_queue_as_agents_after_the_duplicate_and_worktree_guards() {
    let records = [rec(1, TermKind::Shell), rec(2, TermKind::Shell)];
    let fake = with_record(Fake::new(&["/w"]), 1, reported(&["nvim"], None, None));
    let plan = plan(&records, Gate::Resume, false, &fake);
    assert_eq!((plan.shells, plan.agents), (vec![id(2)], vec![id(1)]));
    assert!(
        Respawn::Reported {
            owner: OWNER,
            harness: None,
            argv: Vec::new(),
            cwd: String::new(),
            in_shell: true
        }
        .is_agent()
    );
    let mut running = rec(1, TermKind::Shell);
    running.pid_start = Some((5, 6));
    let mut fake = with_record(Fake::new(&["/w"]), 1, reported(&["nvim"], None, None));
    fake.alive.push((5, 6));
    assert_eq!(decide(&running, &fake), Decision::Stop(STILL_RUNNING));
    let fake = with_record(Fake::new(&[]), 1, reported(&["nvim"], None, None));
    assert_eq!(
        decide(&rec(1, TermKind::Shell), &fake),
        Decision::Stop(WORKTREE_MISSING)
    );
}

#[test]
fn a_spawned_agent_whose_session_file_is_gone_starts_fresh() {
    // Agent decisions 2026-12-21, retest 5: a Claude Code id quit before its first message has no transcript to resume.
    let own = AgentSession::Own(U.into());
    let start = |there| agent_start(Harness::Claude, Some(&own), there);
    assert_eq!(start(Some(true)), Kind::Resume(U));
    assert_eq!(
        start(None),
        Kind::Resume(U),
        "a store zookeepr cannot read still resumes"
    );
    assert_eq!(start(Some(false)), Kind::New { prompt: None });
    assert_eq!(agent_start(Harness::Codex, None, Some(false)), Kind::Continue);
    assert_eq!(agent_start(Harness::Codex, None, None), Kind::Continue);
}

#[path = "plan_unsupported_tests.rs"]
mod unsupported;

#[path = "plan_shown_tests.rs"]
mod shown;
