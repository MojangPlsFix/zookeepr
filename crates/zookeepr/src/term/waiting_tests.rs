use super::*;

fn marks(commands: &mut Commands, marks: &[Mark]) {
    marks.iter().for_each(|&mark| commands.mark(mark));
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
    marks(&mut shell, &PROMPT);
    assert_eq!(idle(&shell), Some(Over::Idle(None)));
    // Entered, and the shell has not said `C` yet: the wait must not take the prompt for the end.
    shell.submitted();
    assert_eq!(idle(&shell), None);
    let base = shell.ended();
    assert_eq!(command_over(&shell, base, None), None);
    marks(&mut shell, &[Mark::OutputStart]);
    assert_eq!(command_over(&shell, base, None), None);
    marks(&mut shell, &[end(3)]);
    assert_eq!(command_over(&shell, base, None), Some(Over::Command(Some(3))));
    // The prompt after it ends nothing more; asking now says so, with the last code.
    marks(&mut shell, &PROMPT);
    assert_eq!(shell.ended(), base + 1);
    assert_eq!(idle(&shell), Some(Over::Idle(Some(3))));
}

#[test]
fn a_prompt_without_a_command_ends_an_entered_line_but_not_the_first_one() {
    let mut shell = Commands::default();
    // Typed ahead of the shell's first prompt.
    shell.submitted();
    let base = shell.ended();
    marks(&mut shell, &PROMPT);
    assert_eq!(command_over(&shell, base, None), None, "the first prompt");
    marks(&mut shell, &[Mark::OutputStart, end(0)]);
    assert_eq!(command_over(&shell, base, None), Some(Over::Command(Some(0))));
    // An empty line entered at a prompt: the next prompt ends the wait, with no code.
    marks(&mut shell, &PROMPT);
    shell.submitted();
    let base = shell.ended();
    marks(&mut shell, &PROMPT);
    assert_eq!(command_over(&shell, base, None), Some(Over::Command(None)));
}

/// zsh marks its first prompt twice before it takes input: a command typed ahead of it has not run by the second.
#[test]
fn a_first_prompt_marked_twice_ends_nothing() {
    let mut shell = Commands::default();
    assert!(shell.starting());
    shell.submitted();
    let base = shell.ended();
    marks(&mut shell, &[Mark::PromptStart]);
    // Entered between the two marks of the one prompt.
    shell.submitted();
    marks(&mut shell, &[Mark::PromptStart, Mark::InputStart]);
    assert_eq!(command_over(&shell, base, None), None);
    marks(&mut shell, &[Mark::OutputStart, end(0)]);
    assert_eq!(command_over(&shell, base, None), Some(Over::Command(Some(0))));
    // Nothing entered: the prompt is not ready before it takes input.
    let mut quiet = Commands::default();
    marks(&mut quiet, &[Mark::PromptStart]);
    assert_eq!(idle(&quiet), None);
    marks(&mut quiet, &[Mark::PromptStart, Mark::InputStart]);
    assert_eq!(idle(&quiet), Some(Over::Idle(None)));
}

#[test]
fn without_marks_only_the_programs_end_counts() {
    let mut program = Commands::default();
    assert_eq!(idle(&program), None);
    program.submitted();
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
