//! The way of `ssh`'s questions to the app (`zookeepr_proto::ssh_ask` has the messages): who may ask, and which open
//! question an answer belongs to. The socket, the threads and stdio are in `sys`.

use std::collections::HashMap;

use zookeepr_proto::ssh_ask::{Asked, PROMPT_MAX};

pub mod sys;

/// The socket's name: these letters and [`TAIL`] more, as long as `core.sock`, so it fits wherever that one does.
const PREFIX: &str = "ask-";
const TAIL: usize = 5;
/// The tail's letters: 32 of them, so that a random byte picks each as often as any other.
const LETTERS: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
/// The longest line a caller may send: a question with every byte escaped, and the rest.
const LINE_MAX: u64 = 51_200;

/// The name of a socket for `random`.
fn socket_name(random: [u8; TAIL]) -> String {
    let tail = random.map(|byte| char::from(LETTERS[usize::from(byte) % LETTERS.len()]));
    PREFIX.chars().chain(tail).collect()
}

/// Whether `name` is one of [`socket_name`]'s.
fn is_socket_name(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .is_some_and(|tail| tail.len() == TAIL && tail.bytes().all(|b| LETTERS.contains(&b)))
}

/// `prompt` cut to [`PROMPT_MAX`] bytes.
fn cut(prompt: &str) -> &str {
    &prompt[..prompt.floor_char_boundary(PROMPT_MAX)]
}

/// The question in `line`, from a caller that knows `token`.
fn question(line: &[u8], token: &str) -> Option<Asked> {
    let asked: Asked = serde_json::from_slice(line).ok()?;
    (asked.token == token).then_some(asked)
}

/// The questions without an answer, each with the caller `C` that waits for it.
struct Waiting<C> {
    last: u64,
    open: HashMap<u64, C>,
}

impl<C> Default for Waiting<C> {
    fn default() -> Self {
        Waiting {
            last: 0,
            open: HashMap::new(),
        }
    }
}

impl<C> Waiting<C> {
    /// `caller` asks; its question's id, which no other ever has.
    fn ask(&mut self, caller: C) -> u64 {
        self.last += 1;
        self.open.insert(self.last, caller);
        self.last
    }

    /// The caller of `id`, once: after its answer, or once it hung up, there is none.
    fn take(&mut self, id: u64) -> Option<C> {
        self.open.remove(&id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sockets_name_is_no_longer_than_the_cores_and_known_again() {
        let name = socket_name([0, 31, 32, 255, 7]);
        assert_eq!(name, "ask-a7a7h");
        assert!(name.len() <= "core.sock".len() && is_socket_name(&name));
        for other in ["core.sock", "ask-", "ask-abcd", "ask-abcdef", "ask-ABCDE", "xask-abcde"] {
            assert!(!is_socket_name(other), "{other}");
        }
    }

    /// AC-SSH-31: only a line with the connection's token is a question.
    #[test]
    fn a_question_needs_the_token() {
        let line = br#"{"token":"abc","prompt":"p"}"#;
        let asked = question(line, "abc").expect("its token");
        assert_eq!((asked.prompt.as_str(), asked.hint), ("p", None));
        assert_eq!(question(line, "abd"), None);
        assert_eq!(question(br#"{"prompt":"p"}"#, ""), None);
        assert_eq!(question(b"hello", "abc"), None);
    }

    #[test]
    fn an_answer_belongs_to_one_question() {
        let mut waiting = Waiting::default();
        let (a, b) = (waiting.ask('a'), waiting.ask('b'));
        assert_eq!(waiting.take(b), Some('b'));
        assert_eq!(waiting.take(b), None, "answered");
        let c = waiting.ask('c');
        assert!(c != a && c != b);
        assert_eq!((waiting.take(a), waiting.take(c)), (Some('a'), Some('c')));
    }

    #[test]
    fn the_longest_question_fits_into_a_line() {
        let asked = Asked {
            token: "0".repeat(32),
            prompt: "\u{1}".repeat(PROMPT_MAX),
            hint: Some("confirm".into()),
        };
        let line = serde_json::to_vec(&asked).unwrap().len() as u64;
        assert!(line < LINE_MAX, "{line}");
    }

    #[test]
    fn a_long_question_is_cut_between_characters() {
        assert_eq!(cut("short"), "short");
        let long = format!("{}é", "x".repeat(PROMPT_MAX - 1));
        assert_eq!(cut(&long).len(), PROMPT_MAX - 1);
    }
}
