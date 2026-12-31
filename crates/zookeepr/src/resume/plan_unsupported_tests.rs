//! Agents whose harness this build does not support ([`unsupported`]).

use super::*;

/// A harness that is no longer supported, or that only a newer release knows: nothing starts, whatever the record or its
/// program says, and the record stays as it was for the release that supports it.
#[test]
fn an_unsupported_agent_is_left_as_it_is() {
    let gone = Harness::Test.key();
    let mut world = Fake::new(&["/w"]);
    let mut records = vec![agent(1, gone, U, 0), agent(2, "later", U, 0), rec(3, TermKind::Shell)];
    let command = Reported {
        root: ROOT,
        owner: ROOT,
        argv: vec!["codex".into(), "resume".into(), V.into()],
        cwd: None,
        owner_cwd: None,
        options: None,
    };
    world.reported = vec![(id(1), command)];
    for tab in &records[..2] {
        assert!(unsupported(tab));
        assert_eq!(decide(tab, &world), Decision::Stop(HARNESS_UNSUPPORTED));
    }
    // One typed into a shell: the shell comes back, and keeps the agent on record until it has said why it is alone.
    records[2].typed_agent = Some(TypedAgent {
        harness: gone.to_owned(),
        session_id: U.to_owned(),
        path: None,
        seq: 1,
        resumed: false,
        options: Vec::new(),
    });
    for gate in [Gate::Resume, Gate::SafeMode, Gate::Disabled] {
        let plan = plan(&records, gate, true, &world);
        assert!(plan.agents.is_empty() && plan.forget.is_empty(), "{gate:?}");
        assert!(plan.stops.iter().all(|(stopped, _)| *stopped == id(3)), "{gate:?}");
        assert_eq!(plan.shells.contains(&id(3)), gate == Gate::Resume, "{gate:?}");
        assert!(!plan.commit(&records, &mut records[0].clone(), |_| false), "{gate:?}");
    }
}
