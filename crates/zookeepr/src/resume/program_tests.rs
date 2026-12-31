//! Derived from herdr-core crates/herdr-core/src/resume.rs (tests), Apache-2.0; modified.

use std::collections::HashMap;

use super::*;

/// Records of a terminal whose first process is known.
fn state() -> Programs {
    let mut s = Programs::new("private-token".into(), "1000".into(), false);
    assert!(s.start(Some(Identity { pid: 999, start: 0 })).is_empty());
    s
}

fn id(pid: u32, start: u64) -> Identity {
    Identity { pid, start }
}

fn report(pid: u32, time: u64, action: Option<Action>) -> Report {
    Report { pid, time, action }
}

fn command(name: &str) -> Option<Action> {
    Some(Action::Set {
        argv: vec![name.into()],
        cwd: None,
    })
}

/// Applies a set report of `owner` (with `ancestors`) at `time`, every owner valid.
fn set(s: &mut Programs, time: u64, owner: Identity, ancestors: &[Identity]) -> bool {
    s.apply(report(owner.pid, time, command("private-command")), 60, |_| {
        Some((owner, ancestors.to_vec(), None))
    })
}

#[test]
fn an_ancestor_wins_over_its_descendant_and_the_newest_unrelated_record_wins() {
    let mut s = state();
    let (parent, child, other) = (id(1, 1), id(2, 2), id(3, 3));
    assert!(set(&mut s, 60, parent, &[]));
    assert!(set(&mut s, 60, child, &[parent]));
    assert_eq!(s.choice().unwrap().owner, parent);
    assert!(set(&mut s, 60, other, &[]));
    assert_eq!(s.choice().unwrap().owner, other);
    // A rejected report removes its owner's record.
    assert!(s.apply(report(3, 60, None), 60, |_| None));
    assert_eq!(s.choice().unwrap().owner, parent);
    assert!(s.apply(report(1, 60, Some(Action::Clear)), 60, |_| None));
    assert_eq!(s.choice().unwrap().owner, child);
    assert!(
        !set(&mut s, 59, parent, &[]),
        "an older time is ignored even when it comes later"
    );
    assert_eq!(s.choice().unwrap().owner, child);
    let reused = id(1, 70);
    assert!(
        set(&mut s, 60, reused, &[]),
        "a report in the same second still applies"
    );
    assert!(set(&mut s, 60, child, &[parent]));
    assert_eq!(s.choice().unwrap().owner, child, "a reused pid is not its ancestor");
}

#[test]
fn the_newest_unrelated_record_wins_whatever_its_pid() {
    let mut s = state();
    set(&mut s, 60, id(3, 3), &[]);
    set(&mut s, 60, id(1, 1), &[]);
    assert_eq!(s.choice().unwrap().owner, id(1, 1));
    set(&mut s, 60, id(3, 3), &[]);
    assert_eq!(s.choice().unwrap().owner, id(3, 3));
}

/// What a program runs with is kept with its own record; one that reported none has nothing to keep it with.
#[test]
fn the_options_of_a_program_are_on_its_record() {
    let mut s = state();
    set(&mut s, 60, id(1, 1), &[]);
    set(&mut s, 60, id(2, 2), &[]);
    s.runs_with(1, |record| Some(vec![record.argv[0].clone(), "-x".into()]));
    s.runs_with(3, |_| panic!("no record"));
    assert_eq!(s.choice().unwrap().options, None, "another program's");
    assert!(s.invalidate(id(2, 2)));
    let options = s.choice().unwrap().options.as_deref();
    assert_eq!(options, Some(&["private-command".to_owned(), "-x".to_owned()][..]));
}

#[test]
fn a_set_whose_owner_does_not_validate_removes_the_record_but_keeps_the_time() {
    let mut s = state();
    let owner = id(7, 7);
    assert!(set(&mut s, 50, owner, &[]));
    assert!(s.apply(report(7, 55, command("other")), 60, |_| None));
    assert!(s.choice().is_none());
    assert!(set(&mut s, 52, owner, &[]), "the rejection did not move the time on");
    assert_eq!(s.choice().unwrap().argv, ["private-command"]);
    assert!(!set(&mut s, 51, owner, &[]));
}

#[test]
fn removals_age_out_and_owners_are_bounded() {
    let mut s = state();
    assert!(s.apply(report(9, 1, Some(Action::Clear)), 1, |_| None));
    assert!(set(&mut s, 60, id(1, 1), &[]));
    // At 100 the removal of pid 9 (time 1) is older than the window and goes; the record stays.
    assert!(s.apply(report(2, 100, None), 100, |_| None));
    assert_eq!(s.words.len(), 2);
    assert!(!s.words.contains_key(&9));
    let mut full = state();
    for pid in 1..=MAX_OWNERS as u32 {
        assert!(set(&mut full, 60, id(pid, 1), &[]));
    }
    assert!(!set(&mut full, 60, id(9999, 1), &[]), "a new owner over the bound");
    assert!(set(&mut full, 60, id(1, 1), &[]), "a known owner still reports");
}

#[test]
fn a_gone_owner_keeps_its_record_for_the_grace_then_loses_it() {
    let mut s = state();
    let owner = id(1, 1);
    set(&mut s, 60, owner, &[]);
    assert_eq!(s.recheck_at(), None);
    assert!(!s.check_exit(owner, false, 60_000), "running: nothing to do");
    assert!(s.check_exit(owner, true, 60_000));
    assert_eq!(s.recheck_at(), Some(62_000));
    assert!(!s.check_exit(owner, true, 61_999));
    assert!(s.choice().is_some(), "a loss during the grace resumes it");
    assert!(s.check_exit(owner, false, 61_000), "running again");
    assert_eq!(s.recheck_at(), None);
    assert!(s.check_exit(owner, true, 70_000));
    assert!(s.check_exit(owner, true, 72_000));
    assert!(s.choice().is_none());
    assert!(!s.check_exit(owner, true, 80_000));
    set(&mut s, 60, owner, &[]);
    assert!(!s.check_exit(id(1, 2), true, 80_000), "another process with that pid");
    assert!(!s.check_exit(id(5, 1), true, 80_000));
    assert_eq!(s.owners(), [owner]);
}

#[test]
fn a_report_before_the_root_is_known_is_taken_once_it_is() {
    let mut s = Programs::new("t".into(), "u".into(), false);
    let owner = id(5, 5);
    for n in 0..20 {
        assert!(!s.apply(report(5, 60 + n, command("early")), 60, |_| panic!(
            "no owner check before the root"
        )));
    }
    assert!(s.choice().is_none());
    let held = s.start(Some(id(1, 1)));
    assert_eq!(held.len(), MAX_EARLY, "the first reports are held, boundedly");
    assert_eq!(held[0].time, 60);
    for report in held {
        assert!(s.apply(report, 60, |_| Some((owner, vec![id(1, 1)], None))));
    }
    assert_eq!(s.choice().unwrap().argv, ["early"]);
    // A root that is not this user's takes nothing.
    let mut other = Programs::new("t".into(), "u".into(), false);
    other.apply(report(5, 60, command("early")), 60, |_| None);
    assert!(other.start(None).is_empty());
    assert!(!other.apply(report(5, 61, command("late")), 61, |_| None));
    assert!(other.choice().is_none());
}

#[test]
fn a_rearmed_terminal_resumes_nothing() {
    let mut s = Programs::new("t".into(), "u".into(), true);
    s.start(Some(id(999, 0)));
    set(&mut s, 60, id(1, 1), &[]);
    assert!(s.choice().is_some());
    assert!(s.resumable().is_none());
    s.rearmed = false;
    assert!(s.resumable().is_some());
}

/// A process table: pid → (start, parent, user).
fn table(rows: &[(u32, u64, u32, &str)]) -> impl Fn(u32) -> Proc {
    let rows: HashMap<u32, (u64, u32, String)> = rows
        .iter()
        .map(|&(pid, start, parent, user)| (pid, (start, parent, user.to_owned())))
        .collect();
    move |pid| match rows.get(&pid) {
        Some((start, parent, user)) => Proc::Alive {
            identity: id(pid, *start),
            parent: *parent,
            user: user.clone(),
        },
        None if pid == 404 => Proc::Unknown,
        None => Proc::Gone,
    }
}

#[test]
fn an_owner_descends_from_the_root_as_this_user() {
    let root = id(10, 100);
    let procs = table(&[
        (10, 100, 1, "me"),
        (11, 110, 10, "me"),
        (12, 120, 11, "me"),
        (13, 130, 1, "me"),
        (14, 140, 10, "root"),
        (15, 90, 10, "me"),
        (16, 160, 404, "me"),
        (17, 170, 0, "me"),
        (18, 110, 11, "me"),
    ]);
    assert_eq!(owner(10, root, "me", &procs), Some((root, vec![])));
    assert_eq!(owner(11, root, "me", &procs), Some((id(11, 110), vec![root])));
    assert_eq!(
        owner(12, root, "me", &procs),
        Some((id(12, 120), vec![id(11, 110), root]))
    );
    assert_eq!(owner(13, root, "me", &procs), None, "not below the root");
    assert_eq!(owner(14, root, "me", &procs), None, "another user");
    assert_eq!(
        owner(15, root, "me", &procs),
        None,
        "started before its parent: a reused pid"
    );
    assert_eq!(owner(16, root, "me", &procs), None, "a parent not known");
    assert_eq!(owner(17, root, "me", &procs), None, "no parent");
    assert_eq!(
        owner(18, root, "me", &procs),
        Some((id(18, 110), vec![id(11, 110), root])),
        "started in the same tick as its parent"
    );
    assert_eq!(owner(99, root, "me", &procs), None, "gone");
    assert_eq!(owner(10, id(10, 50), "me", &procs), None, "the root's pid reused");
    let looped = table(&[(20, 1, 21, "me"), (21, 1, 20, "me")]);
    assert_eq!(owner(20, root, "me", &looped), None);
    let selfish = table(&[(30, 1, 30, "me")]);
    assert_eq!(owner(30, root, "me", &selfish), None);
}

#[test]
fn an_owner_too_deep_is_refused() {
    let depth = MAX_DEPTH as u32;
    let rows: Vec<(u32, u64, u32, &str)> = (0..=depth + 1)
        .map(|n| (1000 + n, u64::from(n), if n == 0 { 1 } else { 999 + n }, "me"))
        .collect();
    let procs = table(&rows);
    let root = id(1000, 0);
    assert!(owner(1000 + depth, root, "me", &procs).is_some());
    assert!(owner(1000 + depth + 1, root, "me", &procs).is_none());
}

#[test]
fn the_saved_state_round_trips_and_its_debug_form_says_nothing() {
    let mut s = state();
    s.root = Some(id(10, 100));
    set(&mut s, 60, id(11, 110), &[id(10, 100)]);
    s.check_exit(id(11, 110), true, 5);
    let saved = serde_json::to_string(&s).unwrap();
    assert!(saved.contains("private-token") && saved.contains("private-command"));
    let again: Programs = serde_json::from_str(&saved).unwrap();
    assert_eq!(again, s);
    let shown = format!("{s:?} {:?}", s.choice().unwrap());
    assert_eq!(shown, "Programs([private]) Record([private])");
    assert!(
        !shown.contains("private-token") && !shown.contains("private-command"),
        "{shown}"
    );
    assert!(!saved.contains("rearmed"));
    s.rearmed = true;
    assert!(serde_json::to_string(&s).unwrap().contains("\"rearmed\":true"));
}

#[test]
fn codex_threads_come_from_its_resume_command() {
    let argv = |args: &[&str]| args.iter().map(|a| (*a).to_owned()).collect::<Vec<String>>();
    let u = "0b4c5c1e-1111-4222-8333-444455556666";
    assert_eq!(codex_thread(&argv(&["/x/codex", "resume", u])), Some(u));
    assert_eq!(codex_thread(&argv(&["codex", "resume", u, "--yolo"])), Some(u));
    assert_eq!(codex_thread(&argv(&["codex", "resume", "not-a-uuid"])), None);
    assert_eq!(codex_thread(&argv(&["codex", "fork", u])), None);
    assert_eq!(codex_thread(&argv(&["codex", "resume"])), None);
}

/// Records of an older unrelated owner `A`, its descendant `B` (the newest report) and the newest unrelated `O`, the
/// choice.
fn three() -> (Programs, [Identity; 3]) {
    let mut s = state();
    let (a, b, o) = (id(1, 1), id(2, 2), id(3, 3));
    set(&mut s, 60, a, &[]);
    set(&mut s, 60, o, &[]);
    set(&mut s, 60, b, &[a]);
    assert_eq!(s.choice().unwrap().owner, o);
    (s, [a, b, o])
}

#[test]
fn a_state_over_its_budget_drops_descendants_then_the_oldest_and_keeps_the_choice() {
    let (mut s, [a, b, o]) = three();
    let full = serde_json::to_vec(&s).unwrap();
    assert_eq!(s.fit(full.len()).unwrap(), full, "a state at its budget is kept whole");
    assert_eq!(s.owners().len(), 3);
    // One byte over: the newest record goes first, being below `a` (dropping `a` would make it the choice).
    let text = s.fit(full.len() - 1).unwrap();
    assert!(text.len() < full.len(), "{}", text.len());
    assert_eq!(s.owners(), [a, o]);
    assert_eq!(s.choice().unwrap().owner, o);
    let text = s.fit(text.len() - 1).unwrap();
    assert_eq!(s.owners(), [o], "then the oldest");
    assert_eq!(serde_json::to_vec(&s).unwrap(), text);
    let text = s.fit(0).unwrap();
    assert!(s.owners().is_empty() && !text.is_empty(), "the choice last");
    // Each owner's word stays: its older reports are still refused.
    assert!(!set(&mut s, 59, b, &[a]));
    assert!(set(&mut s, 60, b, &[a]));
}

#[test]
fn an_invalidated_record_no_longer_resumes_and_its_older_reports_stay_refused() {
    let (mut s, [a, b, o]) = three();
    assert!(!s.invalidate(id(3, 9)), "another process on its pid");
    assert!(s.invalidate(o));
    assert!(!s.invalidate(o), "once");
    assert_eq!(s.choice().unwrap().owner, a);
    assert_eq!(s.owners(), [a, b]);
    assert!(!set(&mut s, 59, o, &[]));
}
