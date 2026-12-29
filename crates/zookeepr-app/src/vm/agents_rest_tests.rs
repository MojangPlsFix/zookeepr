//! What a pin changes, and an agent's last words.

use super::*;

/// AC-PANEL-59: a pin changes nothing in Agents, where a pinned agent stands and folds as every other and a plain terminal is
/// none, nor in Attention; the change is drawn all the same, a plain terminal's too.
#[test]
fn a_pin_leaves_the_agents_list_as_it_is() {
    let listed = |pins: &[&str]| {
        let mut lists = Env {
            terminals: vec![
                tab(UB, "t_1", "/src/zookeepr", "a", Some("pi"), Some(("working", 3, ""))),
                tab(UB, "t_2", "/src/zookeepr", "b", Some("pi"), Some(("idle", 3, ""))),
                tab(UB, "t_3", "/src/zookeepr", "npm run dev", None, None),
                tab(UB, "t_5", "/src/zookeepr", "e", Some("pi"), Some(("blocked", 3, ""))),
            ],
            ..ubuntu()
        };
        for t in &mut lists.terminals {
            t.pinned = pins.contains(&t.id.as_str());
        }
        sessions(&[lists.lists()])
    };
    let tabs = |list: Vec<&Session>| list.iter().map(|s| s.tab.clone()).collect::<Vec<_>>();
    let (none, all) = (listed(&[]), listed(&["t_5", "t_3", "t_2"]));
    assert_eq!(tabs(agents(&all)), ["t_1", "t_2", "t_5"]);
    assert_eq!(folded_count(&agents(&all)), folded_count(&agents(&none)));
    assert_eq!(tabs(attention(&all)), tabs(attention(&none)));
    let plain = all.iter().find(|s| s.tab == "t_3").expect("the terminal");
    assert_eq!(plain.row_label(), ("npm run dev", Some("zookeepr")));
    assert_eq!(plain.agent_tooltip(), "npm run dev · zookeepr");
    for pin in ["t_1", "t_3"] {
        assert!(!drawn_alike((&none, NOW), (&listed(&[pin]), NOW)), "{pin}");
    }
}

/// AC-PANEL-62: an agent's last words stand under its name once it rests: not while it works, where they change all the time,
/// nor while it waits for the user, when Attention has them. A stopped environment is in no Attention.
#[test]
fn last_words_are_those_of_an_agent_at_rest() {
    let mut ub = ubuntu();
    let at = |id: &str, state, msg| tab(UB, id, "/src/zookeepr", id, Some("claude"), Some((state, 5, msg)));
    ub.terminals = vec![
        at("t_idle", "idle", "Tests are green."),
        at("t_quiet", "idle", ""),
        at("t_works", "working", "Reading files"),
        at("t_asks", "blocked", "Which colour?"),
        at("t_done", "done", "Login works."),
    ];
    let words = |all: &[Session]| -> Vec<Option<String>> {
        let of = |s: &Session| s.last_words().map(str::to_owned);
        all.iter().map(of).collect()
    };
    let some = |text: &str| Some(text.to_owned());
    assert_eq!(
        words(&sessions(&[ub.lists()])),
        [some("Tests are green."), None, None, None, None]
    );
    ub.stale = true;
    assert_eq!(
        words(&sessions(&[ub.lists()])),
        [
            some("Tests are green."),
            None,
            None,
            some("Which colour?"),
            some("Login works.")
        ]
    );
}
