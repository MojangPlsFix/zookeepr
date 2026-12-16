//! Unit tests of prompt delivery limits (M3.A6, AC-AGENT-38 decision part).

use super::*;

const SHIM: &str = r"C:\b\claude.cmd";
const EXE: &str = r"C:\b\c.exe";

fn argv(program: &str, prompt: &str) -> Vec<String> {
    vec![program.to_owned(), prompt.to_owned()]
}

fn shim() -> Resolved {
    Resolved::Shim(SHIM.to_owned())
}

#[test]
fn delivery_is_argv_only_with_a_prompt() {
    assert_eq!(delivery(Some("")), PromptDelivery::Argv);
    assert_eq!(delivery(None), PromptDelivery::None);
}

#[test]
fn unix_prompts_refuse_nul_and_oversized_arguments() {
    assert_eq!(check_unix("a b; $(x) 'q' \"z\" 日本\n2nd"), Ok(()));
    assert_eq!(check_unix("a\0b"), Err(PromptError::Unencodable));
    assert_eq!(check_unix(&"x".repeat(UNIX_ARG_LIMIT - 1)), Ok(()));
    assert_eq!(check_unix(&"x".repeat(UNIX_ARG_LIMIT)), Err(PromptError::TooLong));
}

#[test]
fn a_shim_prompt_over_cmds_line_limit_is_too_long() {
    // `/c` text: `""C:\b\claude.cmd" xxx…"` = 20 + n units.
    let fits = CMD_LIMIT - 20;
    assert_eq!(check_windows(&shim(), &argv(SHIM, &"x".repeat(fits))), Ok(()));
    assert_eq!(
        check_windows(&shim(), &argv(SHIM, &"x".repeat(fits + 1))),
        Err(PromptError::TooLong)
    );
}

#[test]
fn a_shim_prompt_with_a_line_break_is_unencodable() {
    assert_eq!(
        check_windows(&shim(), &argv(SHIM, "a\nb")),
        Err(PromptError::Unencodable)
    );
    assert_eq!(
        check_windows(&shim(), &argv(SHIM, "a\rb")),
        Err(PromptError::Unencodable)
    );
    assert_eq!(check_windows(&shim(), &argv(SHIM, "a & b | \"c\" %PATH%")), Ok(()));
}

#[test]
fn an_exe_or_node_prompt_is_bounded_by_the_process_command_line() {
    // `"C:\b\c.exe" xxx…` = 13 + n units.
    let fits = COMMAND_LINE_LIMIT - 13;
    let exe = Resolved::Exe(EXE.to_owned());
    assert_eq!(check_windows(&exe, &argv(EXE, &"x".repeat(fits))), Ok(()));
    assert_eq!(
        check_windows(&exe, &argv(EXE, &"x".repeat(fits + 1))),
        Err(PromptError::TooLong)
    );
    assert_eq!(check_windows(&exe, &argv(EXE, &"日".repeat(20_000))), Ok(()));
    assert_eq!(check_windows(&exe, &argv(EXE, "line\nbreak")), Ok(()));
    assert_eq!(check_windows(&exe, &argv(EXE, "a\0b")), Err(PromptError::Unencodable));
    let node = Resolved::Node {
        node: EXE.to_owned(),
        entry: "e.js".to_owned(),
    };
    assert_eq!(
        check_windows(&node, &argv(EXE, &"x".repeat(fits + 1))),
        Err(PromptError::TooLong)
    );
    assert_eq!(check_windows(&node, &argv(EXE, &"x".repeat(9000))), Ok(()));
}

#[test]
fn errors_carry_their_codes_and_the_file_hint() {
    let long = ErrorBody::from(PromptError::TooLong);
    assert_eq!(long.code, ErrorCode::PromptTooLong);
    assert!(long.hint.as_deref().is_some_and(|hint| hint.contains("file")));
    let bad = ErrorBody::from(PromptError::Unencodable);
    assert_eq!(bad.code, ErrorCode::PromptUnencodable);
}
