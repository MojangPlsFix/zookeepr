use super::*;

fn marks(commands: &mut Commands, now: u64, marks: &[Mark]) {
    marks.iter().for_each(|&mark| commands.mark(mark, now));
}

const PROMPT: [Mark; 2] = [Mark::PromptStart, Mark::InputStart];

fn end(exit_code: i32) -> Mark {
    Mark::CommandEnd {
        exit_code: Some(exit_code),
    }
}

#[test]
fn an_entered_command_ends_with_its_exit_code() {
    let mut shell = Commands::default();
    marks(&mut shell, 0, &PROMPT);
    shell.settle(SETTLE_MS);
    assert_eq!(idle(&shell), Some(Over::Idle(None)));
    // Entered, and the shell has not said `C` yet: the wait must not take the prompt for the end.
    shell.submitted(1_000);
    assert_eq!(idle(&shell), None);
    let base = shell.ended();
    assert_eq!(command_over(&shell, base, None), None);
    marks(&mut shell, 1_000, &[Mark::OutputStart]);
    assert_eq!(command_over(&shell, base, None), None);
    marks(&mut shell, 9_000, &[end(3)]);
    assert_eq!(command_over(&shell, base, None), Some(Over::Command(Some(3))));
    // The prompt after it ends nothing more; asking now says so, with the last code.
    marks(&mut shell, 9_000, &PROMPT);
    assert_eq!(shell.ended(), base + 1);
    assert_eq!(idle(&shell), Some(Over::Idle(Some(3))));
}

/// A prompt drawn anew (a resize, a wrapped or transient line on Enter, one that arrives late) has its command's
/// start right behind it: it ends nothing.
#[test]
fn a_prompt_with_a_command_behind_it_ends_nothing() {
    let mut shell = Commands::default();
    marks(&mut shell, 0, &PROMPT);
    shell.submitted(100);
    let base = shell.ended();
    for at in [100, 200, 300] {
        marks(&mut shell, at, &PROMPT);
        assert_eq!(shell.due(), Some(at + SETTLE_MS));
        shell.settle(at + SETTLE_MS - 1);
        assert_eq!(command_over(&shell, base, None), None);
    }
    marks(&mut shell, 300 + SETTLE_MS - 1, &[Mark::OutputStart]);
    assert_eq!(shell.due(), None);
    shell.settle(60_000);
    assert_eq!(command_over(&shell, base, None), None);
}

/// An empty line, or one that does not parse: a prompt stands and nothing starts behind it.
#[test]
fn a_prompt_that_stands_ends_an_entered_line() {
    let mut shell = Commands::default();
    marks(&mut shell, 0, &PROMPT);
    shell.submitted(1_000);
    let base = shell.ended();
    marks(&mut shell, 1_100, &PROMPT);
    shell.settle(1_100 + SETTLE_MS);
    assert_eq!(command_over(&shell, base, None), Some(Over::Command(None)));
    assert!(shell.at_prompt());
}

/// A prompt that replaced ours (powerlevel10k) marks no `B`: it takes input once it has stood.
#[test]
fn a_prompt_without_b_takes_input_once_it_stands() {
    let mut shell = Commands::default();
    assert!(shell.starting());
    marks(&mut shell, 0, &[Mark::PromptStart]);
    assert!(!shell.at_prompt());
    shell.settle(SETTLE_MS);
    assert_eq!(idle(&shell), Some(Over::Idle(None)));
    assert!(!shell.starting());
}

/// A command entered before the shell's first prompt has not run when that prompt is drawn, however often.
#[test]
fn a_command_typed_ahead_of_the_first_prompt_is_not_over_with_it() {
    let mut shell = Commands::default();
    shell.submitted(0);
    let base = shell.ended();
    marks(
        &mut shell,
        500,
        &[Mark::PromptStart, Mark::PromptStart, Mark::InputStart],
    );
    assert_eq!(command_over(&shell, base, None), None);
    marks(&mut shell, 501, &[Mark::OutputStart, end(0)]);
    assert_eq!(command_over(&shell, base, None), Some(Over::Command(Some(0))));
}

#[test]
fn without_marks_only_the_programs_end_counts() {
    let mut program = Commands::default();
    assert_eq!(idle(&program), None);
    program.submitted(0);
    let exit = Exit {
        code: Some(7),
        signal: None,
    };
    assert_eq!(command_over(&program, 0, None), None);
    assert_eq!(command_over(&program, 0, Some(exit)), Some(Over::Exit(exit)));
}

fn finds(needle: &str, chunks: &[&str]) -> bool {
    let mut finder = Finder::new(needle);
    chunks.iter().for_each(|chunk| finder.output(chunk.as_bytes()));
    finder.found()
}

#[test]
fn what_stands_above_the_line_just_entered_is_from_before() {
    let finder = |sent: &str, needle: &str| {
        let mut finder = Finder::new(needle);
        finder.typed(sent);
        finder
    };
    let make = finder("make", "Done");
    assert!(!make.in_text("$ make\nDone\n$ make"));
    assert!(
        !make.in_text("$ make\nDone\n$ make │\n"),
        "a box's border behind the line"
    );
    assert!(make.in_text("$ make\nDone\n$ make\nDone\n$ "));
    // Scrolled away, all of the screen is newer; a word of the output is not the line.
    assert!(make.in_text("cc a.c\nDone\n"));
    assert!(finder("y", "Done").in_text("[y/n] y\nDone, finally\n"));
}

#[test]
fn a_text_is_found_across_chunks_and_through_escapes() {
    assert!(finds("ready", &["server re", "a", "dy\r\n"]));
    assert!(finds("ready on", &["\x1b[32mready\x1b[0m\x1b[1Con"]));
    assert!(finds("ready", &["\x1b]0;title\x07rea\x1b]8;;x\x1b\\dy"]));
    assert!(finds("one\ntwo", &["one\r\ntwo"]));
    assert!(finds("aab", &["aaab"]), "a partial match starts over inside itself");
    // A title is no output, and a sequence cut between chunks stays one.
    assert!(!finds("ready", &["\x1b]0;ready\x07"]));
    assert!(finds("ready", &["rea\x1b[", "0mdy"]));
    assert!(!finds("ready", &["read", "\ny"]));
}
