//! The conversation an agent tab showed last, and one conversation in several tabs (AC-RESUME-40).

use super::*;

/// An agent tab whose harness's hook reported session `id` with `file` since it was started with [`U`].
fn moved(n: u32, harness: &str, id: &str, file: Option<&str>, since_ms: u64) -> TerminalRec {
    let mut tab = agent(n, harness, U, since_ms);
    let mut told = typed_shell(n, harness, id, 0).typed_agent.expect("a report");
    told.path = file.map(str::to_owned);
    typed::show(&mut tab, &told);
    tab
}

#[test]
fn an_agent_tab_comes_back_with_the_session_it_showed_last() {
    // AC-RESUME-40
    let world = Fake::new(&["/w"]);
    let session = |rec: &TerminalRec| match decide(rec, &world) {
        Decision::Respawn(Respawn::Agent { session, cwd, .. }) => {
            assert_eq!(cwd, "/w");
            session.expect("a session")
        }
        other => panic!("{other:?}"),
    };
    let shown = |id: &str, file: Option<&str>| AgentSession::Shown {
        id: id.into(),
        file: file.map(str::to_owned),
    };
    let file = Some("/h/s.jsonl");
    // Its harness resumes it by what it takes: an id, or the file it named.
    for (harness, id, file, want) in [
        ("claude", V, file, Kind::Resume(V)),
        ("claude", V, None, Kind::Resume(V)),
        ("codex", V, file, Kind::Resume(V)),
        ("omp", "a1", file, Kind::Reported("/h/s.jsonl")),
        ("omp", "", file, Kind::Reported("/h/s.jsonl")),
        ("pi", "a1", None, Kind::Reported("a1")),
        ("opencode", "ses_1aB", None, Kind::Resume("ses_1aB")),
    ] {
        let session = session(&moved(1, harness, id, file, 0));
        assert_eq!(session, shown(id, file), "{harness} {id}");
        let harness = Harness::from_key(harness).unwrap();
        assert_eq!(agent_start(harness, Some(&session), Some(true)), want);
        assert_eq!(agent_start(harness, Some(&session), None), want, "it cannot be told");
        assert_eq!(
            agent_start(harness, Some(&session), Some(false)),
            Kind::New { prompt: None },
            "cleared, and nobody wrote since"
        );
    }
    // Lost again right after it came back: its own retries decide, not the mark of a relaunched shell.
    let mut again = moved(1, "claude", V, None, 0);
    again.typed_agent.as_mut().unwrap().resumed = true;
    assert_eq!(session(&again), shown(V, None));
    // A report that does not validate, or another program's, changes nothing; nor does a record of an older build.
    let mut foreign = agent(1, "claude", U, 0);
    foreign.typed_agent = moved(1, "codex", U, None, 0).typed_agent;
    let bad = moved(1, "claude", "x; touch pwned", None, 0);
    for rec in [foreign, bad, agent(1, "claude", U, 0)] {
        assert_eq!(session(&rec), AgentSession::Own(U.into()));
    }
    // A Codex whose hook named its session guesses none.
    let mut codex = agent(1, "codex", "", 9);
    typed::show(&mut codex, moved(1, "codex", V, None, 0).typed_agent.as_ref().unwrap());
    assert_eq!(session(&codex), shown(V, None));
    let both = plan(&[codex, agent(2, "codex", "", 0)], Gate::Resume, false, &world);
    assert_eq!((both.agents, both.stops), (vec![id(1), id(2)], vec![]));
}

/// AC-RESUME-40: a core of 0.1.0-alpha.4 keeps the report as it was and writes the session it starts on the kind.
#[test]
fn a_report_an_older_core_went_on_from_is_over() {
    let world = Fake::new(&["/w"]);
    let mut tab = moved(1, "claude", V, Some("/h/s.jsonl"), 0);
    // That core resumes what the tab showed.
    assert_eq!(tab.kind, agent(1, "claude", V, 0).kind);
    tab.kind = agent(1, "claude", U, 0).kind;
    assert!(typed::shown(&tab).is_none());
    assert_eq!(typed::session(&tab).map(|session| session.id), Some(U));
    let Decision::Respawn(Respawn::Agent { session, .. }) = decide(&tab, &world) else {
        panic!("it is lost");
    };
    assert_eq!(session, Some(AgentSession::Own(U.into())));
}

#[test]
fn a_file_that_cannot_be_looked_at_leaves_a_hand_typed_agent_out() {
    let world = Fake::new(&["/w", "/w/sub"]);
    let shell = with_path(typed_shell(1, "claude", U, 0), UNREADABLE);
    assert_eq!(
        decide(&shell, &world),
        Decision::Respawn(Respawn::Shell { cwd: "/w/sub".into() })
    );
}

#[test]
fn one_conversation_comes_back_in_one_tab() {
    // AC-RESUME-40
    let world = Fake::new(&["/w", "/w/sub"]);
    let outcome = |records: &[TerminalRec]| {
        let plan = plan(records, Gate::Resume, true, &world);
        (plan.agents, plan.stops, plan.shells, plan.forget)
    };
    let open = |n| vec![(id(n), SESSION_OPEN)];
    let own = |since_ms| agent(1, "claude", U, since_ms);
    let same = |since_ms| moved(2, "claude", U, None, since_ms);
    // The tab used last has it, whichever session it began with; the other one waits for the user.
    assert_eq!(outcome(&[own(5), same(9)]), (vec![id(2)], open(1), vec![], vec![]));
    assert_eq!(outcome(&[own(9), same(5)]), (vec![id(1)], open(2), vec![], vec![]));
    // The tab that left it does not hold it.
    let left = moved(1, "claude", "2b5e2c1a-3f4d-4e6b-8a7c-9d0e1f2a3b4c", None, 9);
    assert_eq!(outcome(&[left, same(5)]), (vec![id(1), id(2)], vec![], vec![], vec![]));
    // A shell with it comes back alone, in whichever folder it is.
    let shell = |since_ms| typed_shell(3, "claude", U, since_ms);
    assert_eq!(outcome(&[own(5), shell(9)]), (vec![id(3)], open(1), vec![], vec![]));
    assert_eq!(
        outcome(&[own(9), shell(5)]),
        (vec![id(1)], vec![], vec![id(3)], vec![id(3)])
    );
    // By its file when only that is known of one of them, never by nothing.
    let by_file = |n, id, file| {
        let mut tab = moved(n, "omp", id, Some(file), u64::from(n));
        tab.kind = agent(n, "omp", V, 0).kind;
        tab
    };
    for (first, second) in [("", ""), ("a1", ""), ("", "a1")] {
        assert_eq!(outcome(&[by_file(1, first, "/a"), by_file(2, second, "/a")]).1, open(1));
        assert!(
            outcome(&[by_file(1, first, "/a"), by_file(2, second, "/b")])
                .1
                .is_empty()
        );
    }
    // Another harness's id is another session.
    assert!(outcome(&[own(5), agent(2, "pi", U, 9)]).1.is_empty());
}

#[test]
fn a_conversation_another_tab_has_open_is_not_opened_again() {
    // AC-RESUME-40: a holder that died, a retry, or the user's Resume.
    let world = Fake::new(&["/w", "/w/sub"]);
    let mine = agent(1, "claude", U, 0);
    let mut other = moved(2, "claude", U, None, 0);
    let alone = Decision::Respawn(Respawn::Shell { cwd: "/w/sub".into() });
    let typed = typed_shell(3, "claude", U, 0);
    for (state, taken) in [
        (TermState::Running, true),
        (TermState::Pending, true),
        (TermState::Backoff, true),
        (TermState::Lost, false),
        (TermState::Exited { code: None }, false),
    ] {
        other.state = state.clone();
        let records = [mine.clone(), other.clone(), typed.clone()];
        let now = decide_among(&records, &mine, &world);
        assert_eq!(now == Decision::Stop(SESSION_OPEN), taken, "{state:?}");
        assert_eq!(decide_among(&records, &typed, &world) == alone, taken, "{state:?}");
        let open = decide(&mine, &world);
        let Decision::Respawn(respawn) = open else {
            panic!("it is lost");
        };
        let holder = open_elsewhere(&records, &mine, &respawn).map(|rec| rec.id.clone());
        assert_eq!(holder, taken.then(|| id(2)), "{state:?}");
    }
    // Its own record is no other tab, and two shells may run what their user typed.
    let mut running = mine.clone();
    running.state = TermState::Running;
    assert!(matches!(
        decide_among(&[running], &mine, &world),
        Decision::Respawn(Respawn::Agent { .. })
    ));
    let mut shell = typed_shell(4, "claude", U, 0);
    shell.state = TermState::Running;
    assert!(matches!(
        decide_among(&[shell.clone()], &typed, &world),
        Decision::Respawn(Respawn::Typed { .. })
    ));
    let lost = plan(&[shell, mine], Gate::Resume, false, &world);
    assert_eq!((lost.agents, lost.stops), (vec![], vec![(id(1), SESSION_OPEN)]));
}

#[test]
fn a_reported_codex_thread_counts_as_open() {
    // AC-RESUME-40: the second pane that switched to a thread has no id of its own (D40), but its command names it.
    let codex = |thread| reported(&["/x/codex", "resume", thread], None, None);
    let first = agent(1, "codex", U, 5);
    let second = agent(2, "codex", "", 9);
    let world = with_record(with_record(Fake::new(&["/w"]), 1, codex(U)), 2, codex(U));
    let both = plan(&[first.clone(), second.clone()], Gate::Resume, false, &world);
    assert_eq!((both.agents, both.stops), (vec![id(2)], vec![(id(1), SESSION_OPEN)]));
    let world = with_record(with_record(Fake::new(&["/w"]), 1, codex(U)), 2, codex(V));
    let both = plan(&[first.clone(), second], Gate::Resume, false, &world);
    assert_eq!(both.agents, [id(2), id(1)]);
    // Any other command is of the session on the record, when it starts the record's harness.
    let omp = |program| {
        let command = |program| reported(&[program, "--resume", "a1"], None, None);
        let world = with_record(Fake::new(&["/w"]), 1, command(program));
        let world = with_record(world, 2, command("/x/omp"));
        let shown = moved(2, "omp", U, None, 9);
        let tab = agent(1, "omp", U, 5);
        plan(&[tab, shown], Gate::Resume, false, &world).stops
    };
    assert_eq!(omp("/x/omp"), [(id(1), SESSION_OPEN)]);
    assert!(omp("/x/vim").is_empty());
    // A shell comes back with its command whatever else runs: the tab leaves it the thread.
    let shell = rec(3, TermKind::Shell);
    let world = with_record(Fake::new(&["/w"]), 3, codex(U));
    let both = plan(&[first, shell], Gate::Resume, false, &world);
    assert_eq!((both.agents, both.stops), (vec![id(3)], vec![(id(1), SESSION_OPEN)]));
}
