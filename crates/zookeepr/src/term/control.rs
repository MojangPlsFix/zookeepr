//! `terminal.send` and `terminal.close` decisions (M3.C2, D44, D46): whether the program's displayed agent state
//! (D39) refuses them, the bytes one send writes, and the delay before its Enter. Pure; the registry and the
//! connection perform them.

use std::time::Duration;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::Shown;

/// How long after the text reached the PTY `terminal.send` presses Enter, so a TUI sees the paste end before the
/// key: the 50 ms minimum the program must see (D44, AC-CLI-22) plus 50 ms for the delivery jitter on the way to
/// the program. The jitter is the PTY's hand-over plus the program's own wake-up for the text: ~6 ms idle, but up
/// to a scheduler quantum or two (15.6 ms each on Windows) when the machine is loaded; the measured worst case on
/// a saturated Windows 11 host was 17 ms, so 60 ms left Enter 43 ms behind the text on about one send in six.
pub const ENTER_DELAY: Duration = Duration::from_millis(100);

/// The longest `terminal.send` waits for its text to reach the PTY before timing the Enter (a program that stops
/// reading must not hold the request past the CLI's 10 s deadline); the Enter then queues behind the text.
pub const WRITE_WAIT: Duration = Duration::from_secs(5);

/// The Enter key.
pub const ENTER: &[u8] = b"\r";

/// `terminal.send` to an agent displaying `blocked` is refused unless `force`: its prompt is the user's to answer.
pub fn send_refusal(shown: Option<Shown>, force: bool) -> Option<ErrorBody> {
    (shown == Some(Shown::Blocked) && !force).then(|| {
        ErrorBody::new(ErrorCode::TargetBlocked, "the agent is waiting for the user's answer")
            .with_hint("pass --force to type into it anyway")
    })
}

/// `terminal.close` of an agent displaying `working` or `blocked` is refused unless `force`.
pub fn close_refusal(shown: Option<Shown>, force: bool) -> Option<ErrorBody> {
    (matches!(shown, Some(Shown::Working | Shown::Blocked)) && !force).then(|| {
        ErrorBody::new(ErrorCode::Busy, "the agent is working or waiting for an answer")
            .with_hint("pass --force to close it anyway")
    })
}

/// The bytes typing `text` writes: a bracketed paste when the program enabled mode 2004 (`bracketed`), else the
/// text with `\n` as `\r`; control bytes become spaces, as the app's paste does.
pub fn paste(text: &str, bracketed: bool) -> Result<Vec<u8>, ErrorBody> {
    let mut data = text.as_bytes().to_vec();
    let mut out = Vec::with_capacity(data.len() + 12);
    zookeepr_vt::input::encode_paste(&mut data, bracketed, true, &mut out)
        .map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))?;
    Ok(out)
}

/// What one send writes in total: the paste plus Enter when asked.
pub fn sent(paste: usize, enter: bool) -> u64 {
    (paste + if enter { ENTER.len() } else { 0 }) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_refuses_only_a_blocked_agent_without_force() {
        let refused = send_refusal(Some(Shown::Blocked), false).expect("refused");
        assert_eq!(refused.code, ErrorCode::TargetBlocked);
        assert!(refused.hint.is_some_and(|h| h.contains("--force")));
        assert_eq!(send_refusal(Some(Shown::Blocked), true), None);
        for other in [Some(Shown::Working), Some(Shown::Done), Some(Shown::Idle), None] {
            assert_eq!(send_refusal(other, false), None, "{other:?}");
        }
    }

    #[test]
    fn close_refuses_a_working_or_blocked_agent_without_force() {
        for busy in [Shown::Working, Shown::Blocked] {
            assert_eq!(close_refusal(Some(busy), false).map(|e| e.code), Some(ErrorCode::Busy));
            assert_eq!(close_refusal(Some(busy), true), None);
        }
        for other in [Some(Shown::Done), Some(Shown::Idle), None] {
            assert_eq!(close_refusal(other, false), None, "{other:?}");
        }
    }

    #[test]
    fn paste_brackets_only_in_mode_2004() {
        assert_eq!(paste("hello", true).expect("paste"), b"\x1b[200~hello\x1b[201~");
        assert_eq!(paste("hello", false).expect("paste"), b"hello");
        assert_eq!(paste("a\nb", false).expect("paste"), b"a\rb");
    }

    #[test]
    fn sent_counts_the_enter() {
        assert_eq!(sent(5, true), 6);
        assert_eq!(sent(5, false), 5);
    }
}
