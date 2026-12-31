//! What a program reported of its own resume (OSC 7577), and which options go with it.

use super::*;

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
    for codex in [
        &[r"C:\bin\codex.exe"][..],
        &[r"C:\npm\codex.CMD"],
        &["node", "/g/node_modules/@openai/codex/bin/codex.js"],
    ] {
        let found = in_cwd(reported(codex, None, None));
        assert_eq!(found, ("/w/sub".into(), Some(Harness::Codex)), "{codex:?}");
    }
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

/// AC-RESUME-47: what an agent tab's program reports is run with the options the tab was started with. A command of another
/// program cannot take them: with a restriction among them the tab comes back by its harness's own resume, which can.
#[test]
fn an_agent_tab_keeps_its_options_whatever_its_program_reported() {
    let started = |harness: &str, options: &[&str]| {
        let mut tab = agent(1, harness, U, 0);
        tab.argv = typed_argv(&[&[harness], options].concat());
        tab
    };
    let argv = |tab: &TerminalRec, command: &[&str]| {
        let world = with_record(Fake::new(&["/w", "/w/lib"]), 1, reported(command, None, None));
        match decide(tab, &world) {
            Decision::Respawn(Respawn::Reported { argv, .. }) => Some(argv),
            Decision::Respawn(Respawn::Agent { .. }) => None,
            other => panic!("{other:?}"),
        }
    };
    let options = ["--sandbox", "read-only", "--add-dir", "lib", "--add-dir", "gone"];
    let codex = started("codex", &options);
    let resumed = argv(&codex, &["/x/codex", "resume", U]).expect("its own command");
    assert_eq!(
        resumed,
        typed_argv(&["/x/codex", "resume", U, "--sandbox", "read-only", "--add-dir", "lib"])
    );
    // Started so, the next one keeps them too.
    let mut again = codex.clone();
    again.argv.clone_from(&resumed);
    assert_eq!(argv(&again, &["/x/codex", "resume", V]).unwrap()[3..], resumed[3..]);
    for (harness, option) in [("pi", "--no-tools"), ("omp", "--approval-mode=write")] {
        let command = [harness, "--session", "f"];
        let resumed = argv(&started(harness, &[option]), &command).expect("its own command");
        assert_eq!(resumed, typed_argv(&[&command[..], &[option]].concat()));
    }

    assert_eq!(argv(&codex, &["nvim"]), None);
    let free = started("codex", &["--model", "m"]);
    assert_eq!(argv(&free, &["nvim"]), Some(typed_argv(&["nvim"])));
}

/// AC-RESUME-49: an agent tab whose restrictions cannot be repeated, or whose command cannot be read, does not come back
/// without them, whatever its program reported; it stops and says why.
#[test]
fn an_agent_tab_does_not_come_back_without_a_restriction() {
    let many: Vec<String> = (0..40).map(|n| format!("--deny-tool=shell(x{n})")).collect();
    let many: Vec<&str> = std::iter::once("copilot")
        .chain(many.iter().map(String::as_str))
        .collect();
    for (harness, started) in [
        ("copilot", &many[..]),
        (
            "claude",
            &[
                "claude",
                "--disallowedTools",
                "WebFetch(abcdefghij0123456789xyz)",
                "--",
                "hello",
            ],
        ),
        ("codex", &["codex.vbs", "--sandbox", "read-only"]),
        ("omp", &["omp", crate::agent::options::RESTRICTION_LOST]),
    ] {
        let mut tab = agent(1, harness, U, 0);
        tab.argv = typed_argv(started);
        let own = reported(&[harness, "--resume", U], None, None);
        for world in [Fake::new(&["/w"]), with_record(Fake::new(&["/w"]), 1, own)] {
            assert_eq!(decide(&tab, &world), Decision::Stop(RESTRICTION_LOST), "{harness}");
        }
        let plan = plan(&[tab], Gate::Resume, false, &Fake::new(&["/w"]));
        assert_eq!(plan.stops, [(id(1), RESTRICTION_LOST)]);
    }
}

/// AC-RESUME-49: one typed by hand comes back by its own words with the options its process had, known with or without a hook;
/// where a restriction among them cannot be repeated its shell comes back alone and says so.
#[test]
fn a_reported_command_of_a_shell_keeps_what_its_program_was_started_with() {
    let command = ["codex", "resume", U];
    let back = |shell: &TerminalRec, options: Option<&[&str]>| {
        let mut record = reported(&command, None, None);
        record.options = options.map(typed_argv);
        let world = with_record(Fake::new(&["/w", "/w/sub"]), 1, record);
        let left = left_behind(shell, &world);
        match decide(shell, &world) {
            Decision::Respawn(Respawn::Reported { argv, .. }) => (Some(argv[3..].to_vec()), left),
            Decision::Respawn(Respawn::Shell { .. }) => (None, left),
            other => panic!("{other:?}"),
        }
    };
    let plain = rec(1, TermKind::Shell);
    let read_only = ["--sandbox", "read-only"];
    let lost = [crate::agent::options::RESTRICTION_LOST];
    assert_eq!(back(&plain, Some(&read_only)), (Some(typed_argv(&read_only)), None));
    assert_eq!(back(&plain, None), (Some(Vec::new()), None));
    assert_eq!(back(&plain, Some(&lost)), (None, Some(Harness::Codex)));
    // Its hook's word counts where its command line was not read.
    let mut hooked = typed_shell(1, "codex", U, 0);
    if let Some(typed) = hooked.typed_agent.as_mut() {
        typed.options = typed_argv(&read_only);
    }
    assert_eq!(back(&hooked, None), (Some(typed_argv(&read_only)), None));
    if let Some(typed) = hooked.typed_agent.as_mut() {
        typed.options = typed_argv(&lost);
    }
    assert_eq!(back(&hooked, None), (None, Some(Harness::Codex)));
    // Those of another harness are not its own.
    let other = typed_shell(1, "claude", U, 0);
    assert_eq!(back(&other, None), (Some(Vec::new()), None));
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
