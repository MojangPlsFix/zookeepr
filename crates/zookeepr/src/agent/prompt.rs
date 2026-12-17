//! Initial prompt delivery (M3.A6, D40): the prompt is one argv element, never typed into a terminal. What
//! cannot travel as argv fails closed before any terminal exists: over `cmd.exe`'s line limit (a batch shim) or
//! `CreateProcessW`'s, `prompt_too_long`; text a command line cannot carry (NUL, or a line break for a batch
//! shim), or that the harness would read as something other than a prompt even after `--`, `prompt_unencodable`.
//! There is no paste fallback.

use zookeepr_proto::agent::PromptDelivery;
use zookeepr_proto::error::{ErrorBody, ErrorCode};

use super::harness::Harness;
use super::launch::Resolved;
use crate::pty::win_plan;

/// The longest line `cmd.exe` runs (`/c` text, UTF-16 units).
pub const CMD_LIMIT: usize = 8191;
/// The longest `CreateProcessW` command line, without its NUL.
pub const COMMAND_LINE_LIMIT: usize = 32766;
/// Linux's `MAX_ARG_STRLEN` (32 pages of 4 KiB): the longest single argv element `execve` takes, its NUL
/// included.
pub const UNIX_ARG_LIMIT: usize = 131_072;
/// What [`win_plan::batch_line`] puts before the `/c` text when `cmd` is empty: `"" /e:ON /v:OFF /d /s /c `.
const BATCH_PREFIX: usize = 25;

/// `result.prompt` of `agent.spawn` for `prompt`.
pub fn delivery(prompt: Option<&str>) -> PromptDelivery {
    if prompt.is_some() {
        PromptDelivery::Argv
    } else {
        PromptDelivery::None
    }
}

/// Why a prompt cannot be passed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptError {
    TooLong,
    Unencodable,
    /// The harness would read it as a subcommand or a file reference, not as the prompt.
    NotText,
}

impl From<PromptError> for ErrorBody {
    fn from(err: PromptError) -> ErrorBody {
        match err {
            PromptError::TooLong => ErrorBody::new(
                ErrorCode::PromptTooLong,
                "the prompt is too long for this harness's command line",
            )
            .with_hint("put the text in a file and reference the file in a short prompt"),
            PromptError::Unencodable => ErrorBody::new(
                ErrorCode::PromptUnencodable,
                "the prompt cannot be passed on this harness's command line",
            ),
            PromptError::NotText => ErrorBody::new(
                ErrorCode::PromptUnencodable,
                "the harness would read this prompt as a subcommand or a file reference, not as a prompt",
            )
            .with_hint("add words to a one-word prompt; do not start a Pi prompt with @"),
        }
    }
}

/// Whether `harness` reads `prompt`, passed after `--`, as the prompt. Claude's parser (commander) still runs a
/// subcommand named by the whole first operand after `--`, so a one-word prompt that could name one is refused;
/// Pi reads an `@…` operand as a file to attach even after `--`. Codex (clap) and omp take everything after `--`
/// as text.
pub fn check_text(harness: Harness, prompt: &str) -> Result<(), PromptError> {
    // A command name: an alphanumeric, then alphanumerics, `-` and `_` (an operand starting with `-` names none).
    let command_like = || {
        prompt.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
            && prompt
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    let refused = match harness {
        Harness::Claude => command_like(),
        Harness::Pi => prompt.starts_with('@'),
        Harness::Codex | Harness::Omp => false,
    };
    if refused { Err(PromptError::NotText) } else { Ok(()) }
}

/// The prompt in `bytes`, read from a prompt file of at most [`UNIX_ARG_LIMIT`] bytes: no longer prompt fits any
/// command line.
pub fn file_text(bytes: Vec<u8>) -> Result<String, PromptError> {
    if bytes.len() >= UNIX_ARG_LIMIT {
        return Err(PromptError::TooLong);
    }
    String::from_utf8(bytes).map_err(|_| PromptError::Unencodable)
}

/// A Unix argv element holds no NUL and fits `execve`'s per-argument limit.
pub fn check_unix(prompt: &str) -> Result<(), PromptError> {
    if prompt.contains('\0') {
        Err(PromptError::Unencodable)
    } else if prompt.len() >= UNIX_ARG_LIMIT {
        Err(PromptError::TooLong)
    } else {
        Ok(())
    }
}

/// Whether `argv` (what `resolved` runs, program first) fits the Windows command line it becomes.
pub fn check_windows(resolved: &Resolved, argv: &[String]) -> Result<(), PromptError> {
    let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let args: Vec<Vec<u16>> = argv.iter().skip(1).map(|a| wide(a)).collect();
    let program = argv.first().map_or_else(Vec::new, |p| wide(p));
    let (line, limit) = match resolved {
        Resolved::Shim(_) => (
            win_plan::batch_line(&[], &program, &args).map(|line| line.len() - BATCH_PREFIX),
            CMD_LIMIT,
        ),
        Resolved::Exe(_) | Resolved::Node { .. } => (
            win_plan::command_line(&program, &args).map(|line| line.len()),
            COMMAND_LINE_LIMIT,
        ),
    };
    match line {
        Err(_) => Err(PromptError::Unencodable),
        Ok(len) if len > limit => Err(PromptError::TooLong),
        Ok(_) => Ok(()),
    }
}

#[cfg(test)]
#[path = "prompt_tests.rs"]
mod tests;
