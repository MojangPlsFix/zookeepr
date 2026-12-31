use super::*;

/// A pending tab is keyed by its request, ends with its answer or its environment's link, and restores the
/// tab that was visible before it.
#[test]
fn pending_tabs_follow_their_requests() {
    let mut p = PendingTabs::default();
    let a = p.open((0, None), 7, Some("t_a".into()));
    let b = p.open((0, None), 8, None);
    let c = p.open((1, None), 7, Some("t_c".into()));
    assert_eq!(
        (a.as_str(), b.as_str(), c.as_str()),
        ("pending:0:7", "pending:0:8", "pending:1:7")
    );
    assert!(p.contains(&a) && p.contains(&c) && !p.contains("t_a"));
    let keys = |p: &PendingTabs, env| p.of_env(env).map(|t| t.key.clone()).collect::<Vec<_>>();
    assert_eq!(keys(&p, 0), [a.clone(), b.clone()]);
    assert_eq!(p.take(0, 9), None, "unknown request");
    assert_eq!(p.take(1, 8), None, "request of another environment");
    let taken = p.take(0, 7).expect("pending");
    assert_eq!(taken.title(), "Shell");
    assert_eq!((taken.key, taken.previous.as_deref()), (a.clone(), Some("t_a")));
    assert!(!p.contains(&a));
    assert_eq!(p.take(0, 7), None, "answered once");
    let agent = p.open_agent((0, None), 9, None, (Harness::Claude, Some("t_old".into())));
    let spawned = p.take(0, 9).expect("agent pending");
    assert_eq!(spawned.title(), "Claude Code");
    assert_eq!(
        (spawned.key, spawned.agent, spawned.replaces.as_deref()),
        (agent, true, Some("t_old"))
    );
    assert!(
        !taken.agent && taken.replaces.is_none(),
        "terminal.new opens plain tabs"
    );
    p.open((0, None), 11, None);
    p.dress(Style::default(), Some("Dev server".into()));
    assert_eq!(p.take(0, 11).expect("a program").title(), "Dev server");
    // The user closes one: whatever comes of it is not wanted, once, and only on that link.
    let closed = p.open((0, None), 12, None);
    p.open((0, None), 13, None);
    assert_eq!(p.close(&closed).map(|t| t.key), Some(closed.clone()));
    assert_eq!((p.close(&closed), p.take(0, 12)), (None, None));
    assert_eq!(
        [(1, 12), (0, 13), (0, 12), (0, 12)].map(|(env, r)| p.was_closed(env, r)),
        [false, false, true, false]
    );
    let [gone, kept] = [(0, 13), (1, 7)].map(|(env, r)| format!("{PENDING_PREFIX}{env}:{r}"));
    let mut lost = p.clone();
    assert!(lost.close(&gone).is_some() && lost.close(&kept).is_some());
    lost.take_env(0);
    assert_eq!([(0, 13), (1, 7)].map(|(env, r)| lost.was_closed(env, r)), [false, true]);
    p.take(0, 13);
    let again = p.open_reopen((0, None), 10, Some("t_a".into()));
    let reopened = p.take(0, 10).expect("the closed one");
    assert_eq!((reopened.key, reopened.beside), (again, None), "it stands last");
    let lost: Vec<String> = p.take_env(0).into_iter().map(|t| t.key).collect();
    assert_eq!(lost, [b]);
    assert_eq!(keys(&p, 1), std::slice::from_ref(&c));
    p.clear();
    assert!(!p.contains(&c));
}

/// AC-TABS-48: a tab that begins belongs to its worktree, and which one was in front there is known from elsewhere too.
#[test]
fn a_pending_tab_is_in_the_strip_of_its_worktree() {
    let mut p = PendingTabs::default();
    let [a, b] = ["a", "b"].map(|w| (0, Some(w.to_owned())));
    let first = p.open(a.clone(), 1, None);
    let second = p.open(a, 2, None);
    let other = p.open(b, 3, None);
    let of = |p: &PendingTabs, env, w| p.of_worktree(env, w).map(|t| t.key.clone()).collect::<Vec<_>>();
    assert_eq!(of(&p, 0, Some("a")), [first, second.clone()]);
    assert_eq!(of(&p, 0, Some("b")), std::slice::from_ref(&other));
    assert!(of(&p, 0, Some("c")).is_empty() && of(&p, 1, Some("a")).is_empty());
    assert_eq!(of(&p, 0, None).len(), 3, "before the worktrees are known");
    let front = |p: &PendingTabs| {
        p.of_env(0)
            .filter(|t| t.front)
            .map(|t| t.key.clone())
            .collect::<Vec<_>>()
    };
    p.shown(0, Some("a"), Some(&second));
    p.shown(0, Some("b"), Some(&other));
    p.shown(1, Some("a"), None);
    assert_eq!(front(&p), [second, other.clone()]);
    p.shown(0, Some("a"), Some("t_1"));
    assert_eq!(front(&p), [other]);
}

/// Tabs opened one behind the other become terminals in any order, and each stands behind the nearest one that has a terminal.
#[test]
fn a_tab_stands_behind_the_terminal_before_it() {
    let mut p = PendingTabs::default();
    let a = p.open((0, None), 1, Some("t_a".into()));
    let b = p.open((0, None), 2, Some(a.clone()));
    let c = p.open((0, None), 3, Some(b.clone()));
    // The last one is there first: the two before it have no terminal yet.
    let last = p.take(0, 3).expect("the last");
    assert_eq!(p.became(&c, "t_3", last.beside).as_deref(), Some("t_a"));
    let first = p.take(0, 1).expect("the first");
    assert_eq!(p.became(&a, "t_1", first.beside).as_deref(), Some("t_a"));
    let middle = p.take(0, 2).expect("the middle one");
    assert_eq!(middle.previous.as_deref(), Some("t_1"));
    assert_eq!(p.became(&b, "t_2", middle.beside).as_deref(), Some("t_1"));
    assert_eq!(p.became("gone", "t_4", None), None);
}
