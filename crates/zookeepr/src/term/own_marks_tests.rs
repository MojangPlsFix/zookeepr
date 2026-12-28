use super::*;

const END: Mark = Mark::CommandEnd { exit_code: Some(0) };

/// The marks of `marks` that count as the shell's.
fn shells(own: &mut OwnMarks, marks: &str, zones: Option<Zones>) -> String {
    let mark = |letter| match letter {
        'A' => Mark::PromptStart,
        'B' => Mark::InputStart,
        'C' => Mark::OutputStart,
        _ => END,
    };
    marks
        .chars()
        .filter(|&letter| own.is_shells(mark(letter), zones))
        .collect()
}

/// An agent draws its messages anew as often as it likes; the shell's prompt behind it counts whole.
#[test]
fn an_agents_own_marks_are_not_the_shells() {
    for (zones, drawn) in [(Zones::Open, "ABC"), (Zones::Closed, "ABCD")] {
        let zones = Some(zones);
        let mut own = OwnMarks::default();
        assert_eq!(shells(&mut own, "ABC", None), "ABC", "the agent is started");
        assert_eq!(shells(&mut own, &drawn.repeat(3), zones), "", "{zones:?}");
        // Its output comes in pieces: nothing stands there of the shell's.
        assert_eq!(shells(&mut own, "AB", zones), "");
        assert!(!own.prompt_stands());
        assert_eq!(shells(&mut own, &drawn[2..], zones), "");
        assert_eq!(shells(&mut own, "DAB", zones), "DAB", "{zones:?}: it ended");
        assert!(!own.prompt_stands(), "that prompt counted already");
        assert_eq!(shells(&mut own, "ABC", None), "ABC");
        // The next one, before it drew anything.
        assert_eq!(shells(&mut own, "DAB", zones), "DAB", "{zones:?}");
    }
}

/// A shell that resumes its agent while it starts says nothing of a command: the prompt that stands behind the agent is the
/// first that counts. A core that took the terminal over waits for the end.
#[test]
fn a_resumed_agent_ends_with_a_prompt_that_stands() {
    let zones = Some(Zones::Closed);
    let mut own = OwnMarks::default();
    assert_eq!(shells(&mut own, "ABCDABCD", zones), "");
    assert!(!own.prompt_stands());
    assert_eq!(shells(&mut own, "A", zones), "");
    assert!(!own.prompt_stands(), "half of one");
    assert_eq!(shells(&mut own, "B", zones), "");
    assert!(own.prompt_stands());
    assert_eq!(shells(&mut own, "AB", zones), "AB", "said once more, it counts");
    assert!(!own.prompt_stands());

    let mut own = OwnMarks::adopted();
    assert_eq!(shells(&mut own, "AB", zones), "");
    assert!(!own.prompt_stands());
    assert_eq!(shells(&mut own, "DAB", zones), "DAB");
}
