//! What `ssh` asks the user, on its way to the app and back (DECISIONS "Linux servers over SSH").
//!
//! The app has no socket code (D14), so for each connection the user starts it runs one `zookeepr ssh-ask`, which listens on
//! a socket of this user alone and speaks lines of JSON on stdio: [`FromAsk`] to the app, [`ToAsk`] from it. `ssh` starts
//! `zookeepr` again as its `SSH_ASKPASS`, once per question; that one finds the socket and the connection's token in its
//! environment, sends an [`Asked`] line and prints the answer, which comes back as [`ANSWER`], the text and a line end.
//! No answer is the end of the stream.
//!
//! An answer is a [`Secret`]: it has no `Debug` text and is wiped when dropped. A JSON error can quote what it could not
//! read, so nobody shows or logs the error of a line that may hold one.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zeroize::Zeroizing;

/// `zookeepr ssh-ask`: the listener.
pub const VERB: &str = "ssh-ask";
/// The listener's socket, in the environment of `ssh`.
pub const SOCKET_VAR: &str = "ZOOKEEPR_ASK_SOCKET";
/// The token of the connection, in the environment of `ssh`.
pub const TOKEN_VAR: &str = "ZOOKEEPR_ASK_TOKEN";
/// What `ssh` tells its askpass program about a prompt: `none` when it only shows something (a security key waits for a touch).
pub const HINT_VAR: &str = "SSH_ASKPASS_PROMPT";
/// What an answer on the socket starts with, so that an empty one is not mistaken for none.
pub const ANSWER: u8 = b'+';
/// The longest question that is passed on, in bytes. `ssh`'s own are far shorter; a server writes the second factor's.
pub const PROMPT_MAX: usize = 8 << 10;

/// Text the user typed for `ssh`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    pub fn new(text: String) -> Secret {
        Secret(Zeroizing::new(text))
    }

    /// The text itself, for the one place that hands it on.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret")
    }
}

impl Serialize for Secret {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Secret, D::Error> {
        String::deserialize(deserializer).map(Secret::new)
    }
}

/// What the listener tells the app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FromAsk {
    /// It listens: the values of [`SOCKET_VAR`] and [`TOKEN_VAR`].
    Ready { socket: String, token: String },
    /// `ssh` asks. `id` names this one question.
    Ask {
        id: u64,
        prompt: String,
        #[serde(default)]
        hint: Option<String>,
    },
    /// Nobody waits for the answer to `id` any more.
    Gone { id: u64 },
}

/// What the app tells the listener.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToAsk {
    Answer {
        id: u64,
        text: Secret,
    },
    /// The user does not answer `id`.
    Refuse {
        id: u64,
    },
}

impl ToAsk {
    /// The line for the listener, wiped when dropped.
    pub fn line(&self) -> Zeroizing<Vec<u8>> {
        // Room for the text with every byte escaped (`\u0000`): a buffer that grows leaves a copy behind.
        let text = match self {
            ToAsk::Answer { text, .. } => text.reveal().len(),
            ToAsk::Refuse { .. } => 0,
        };
        let mut line = Zeroizing::new(Vec::with_capacity(6 * text + 64));
        // Writing these types into memory cannot fail.
        let _ = serde_json::to_writer(&mut *line, self);
        line.push(b'\n');
        line
    }
}

/// The askpass program's one line on the socket.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    pub token: String,
    pub prompt: String,
    #[serde(default)]
    pub hint: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC-SSH-32: no message that holds an answer prints it.
    #[test]
    fn an_answer_reaches_the_listener_but_no_debug_text() {
        let text = "h\"u\\nter\u{1}2é";
        let answer = ToAsk::Answer {
            id: 7,
            text: Secret::new(text.to_owned()),
        };
        assert_eq!(format!("{answer:?}"), "Answer { id: 7, text: Secret }");
        let line = answer.line();
        assert_eq!(line.iter().filter(|&&b| b == b'\n').count(), 1, "one line");
        assert_eq!(serde_json::from_slice::<ToAsk>(&line).unwrap(), answer);
        let worst = ToAsk::Answer {
            id: u64::MAX,
            text: Secret::new("\u{1}".repeat(100)),
        };
        let line = worst.line();
        assert!(line.len() > 600 && line.capacity() == 6 * 100 + 64, "it never grew");
    }

    #[test]
    fn the_lines_of_the_listener_are_these() {
        for (message, line) in [
            (
                FromAsk::Ready {
                    socket: "/run/s".into(),
                    token: "t".into(),
                },
                r#"{"ready":{"socket":"/run/s","token":"t"}}"#,
            ),
            (
                FromAsk::Ask {
                    id: 1,
                    prompt: "p".into(),
                    hint: None,
                },
                r#"{"ask":{"id":1,"prompt":"p","hint":null}}"#,
            ),
            (FromAsk::Gone { id: 1 }, r#"{"gone":{"id":1}}"#),
        ] {
            assert_eq!(serde_json::to_string(&message).unwrap(), line);
            assert_eq!(serde_json::from_str::<FromAsk>(line).unwrap(), message);
        }
        assert_eq!(&*ToAsk::Refuse { id: 2 }.line(), b"{\"refuse\":{\"id\":2}}\n");
    }
}
