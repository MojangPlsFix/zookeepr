//! `terminal.send` and the CLI's terminal params (M3.C2, PLAN §Command table): the `terminal.list` scope,
//! `terminal.close --force` and `terminal.send`.

use serde::{Deserialize, Serialize};

use crate::ids::TerminalId;
use crate::msg::TerminalNew;

/// `terminal.send` [`TerminalSend`] → [`TerminalSent`]: one logical input, admitted whole or refused
/// (`input_overflow`); a bracketed paste when the program enabled mode 2004, then Enter after 50 ms.
pub const TERMINAL_SEND: &str = "terminal.send";
/// `terminal.detached` ([`Detached`]), by a daemon that names [`crate::msg::TERMINAL_JOBS`].
pub const TERMINAL_DETACHED: &str = "terminal.detached";

/// `terminal.put_file` [`TerminalPutFile`] → [`TerminalFilePut`]: the app's image paste puts the clipboard image on
/// the terminal's own machine (a WSL daemon writes a Linux path), in `<state>/files/<terminal>/`, which goes with
/// the terminal. Types nothing: the app pastes the returned path itself. Also the `welcome.features` entry of a
/// daemon that takes it.
pub const TERMINAL_PUT_FILE: &str = "terminal.put_file";

/// The largest file `terminal.put_file` takes, decoded (Herdr's inline put cap); its base64 stays well under the
/// 16 MiB frame.
pub const PUT_FILE_MAX: usize = 8 << 20;

/// `terminal.put_file` params: `name` is a suggestion the daemon sanitizes (`[A-Za-z0-9._-]`) and makes unique in
/// the terminal's files dir; `data` is the file as padded base64 ([`crate::base64`]), at most [`PUT_FILE_MAX`]
/// bytes decoded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalPutFile {
    pub id: TerminalId,
    pub name: String,
    pub data: String,
}

/// `terminal.put_file` result: the absolute path of the written file on the daemon's machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalFilePut {
    pub path: String,
}

/// `terminal.put_part` [`TerminalPutPart`] → [`TerminalFilesPut`]: files for a terminal in parts, each sent once the one
/// before is answered, so that what the user types passes between them on a slow connection (the app's pasted and dropped
/// files for a server). They become the terminal's files (as [`TERMINAL_PUT_FILE`]'s, but only this user can read them)
/// together, with the last part; until then they are dropped with the connection, the terminal or a refusal. An app that
/// gives an upload up sends a part whose `data` is no base64, which every daemon refuses. Also the
/// `welcome.features` entry of a daemon that takes it.
pub const TERMINAL_PUT_PART: &str = "terminal.put_part";

/// The most bytes one `terminal.put_part` holds, decoded.
pub const PUT_PART_MAX: usize = 1 << 20;

/// The most bytes a terminal's put files hold together.
pub const PUT_FILES_MAX: u64 = 4 << 30;

/// `terminal.put_part` params. The first part has `total`, the first part of each file its `name`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalPutPart {
    pub id: TerminalId,
    /// The bytes of all files together. It starts an upload: one of this connection for the same terminal that was not
    /// finished is dropped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    /// The next file starts here, under this suggested name ([`TerminalPutFile::name`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The next bytes of the file as padded base64, at most [`PUT_PART_MAX`] decoded.
    pub data: String,
    /// Every file is complete.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub last: bool,
}

/// `terminal.put_part` result: with the last part the absolute paths of the files on the daemon's machine, in the order
/// they were sent; before it none.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalFilesPut {
    pub paths: Vec<String>,
}

/// `terminal.new` params as a whole: [`TerminalNew`] plus `worktree`, a worktree selector (`id`,
/// `<project>/<name>`, path, `current`) the terminal starts in instead of `cwd`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalNewAt {
    #[serde(flatten)]
    pub params: TerminalNew,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

/// `terminal.list` params: only the terminals of one project or one worktree (selectors).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalScope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

/// `terminal.close` params: `force` closes an agent that is working or blocked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalClose {
    pub id: TerminalId,
    #[serde(default)]
    pub force: bool,
}

fn yes() -> bool {
    true
}

/// `terminal.send_key` [`TerminalSendKey`] → [`TerminalSent`]: keys, encoded by the terminal's own modes.
pub const TERMINAL_SEND_KEY: &str = "terminal.send_key";

/// `terminal.line_empty` `{id}` → `{}`, from an app alone: the user says that nothing of his stands in the terminal, so
/// the messages that wait for his line go in.
pub const TERMINAL_LINE_EMPTY: &str = "terminal.line_empty";

/// `terminal.clear` `{id}` → `{}`, from an app alone: the history of the terminal and what stands above its prompt go; the
/// program runs on. Nothing changes under a full-screen program, and one that draws its own screen on the main one (an
/// agent) keeps that.
pub const TERMINAL_CLEAR: &str = "terminal.clear";

/// `terminal.locate` [`TerminalLocate`] → [`Located`]: which file of the terminal's worktree a text it shows names, seen from
/// the folder its program is in, then from the root of the worktree.
pub const TERMINAL_LOCATE: &str = "terminal.locate";

/// `terminal.locate` params: the texts that come into question, the most likely first; what is over the first
/// [`LOCATE_MAX`] is not looked at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalLocate {
    pub id: TerminalId,
    pub names: Vec<String>,
}

pub const LOCATE_MAX: usize = 16;

/// The first of the names that a file has; empty when none has one, or none in the worktree.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Located {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<LocatedFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocatedFile {
    /// Its place among the names.
    pub name: usize,
    /// From the root of the worktree, as `files.*` takes it.
    pub path: String,
}

/// `terminal.wait` [`TerminalWait`] → [`TerminalWaited`]: answered when the command running there ends, or a
/// text appears.
pub const TERMINAL_WAIT: &str = "terminal.wait";

/// How long, in seconds, a message waits for the user to send or clear the line he is typing before it fails.
pub const SEND_HOLD_S: u64 = 60;

/// `terminal.send_key` params: key names (`ctrl+c`, `esc`, `up`); `force` sends to a blocked agent, and an Enter
/// into the user's unfinished line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSendKey {
    pub id: TerminalId,
    pub keys: Vec<String>,
    #[serde(default)]
    pub force: bool,
}

/// `terminal.wait` params: with `text`, until that appears; `timeout_s` as `agent.wait`'s.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalWait {
    pub id: TerminalId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_s: Option<u64>,
}

/// Why `terminal.wait` returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitedFor {
    /// The command running there ended.
    Command,
    /// No command runs: the shell is at its prompt. `exit_code` is the last command's.
    Idle,
    /// The terminal's program ended.
    Exit,
    /// The text appeared.
    Text,
    #[serde(other)]
    Unknown,
}

/// `terminal.wait` result: `reason` is absent when it timed out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalWaited {
    pub terminal: TerminalId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<WaitedFor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
    pub timed_out: bool,
}

/// `terminal.send` params: `enter` (default on) presses Enter after the text; `force` sends to a blocked agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSend {
    pub id: TerminalId,
    pub text: String,
    #[serde(default = "yes")]
    pub enter: bool,
    #[serde(default)]
    pub force: bool,
}

/// `terminal.send` result: the bytes written to the program (paste markers and Enter included).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSent {
    pub sent: u64,
    /// The agent it was typed into took it. Absent where nothing says so, and for a program that is no agent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub taken: bool,
}

/// The line a resumed command's fresh shell shows first (AC-STATE-21, D41): `copy.resumed_command_note` with the
/// command, in `colors.muted` (`#8a8a8a`, 24-bit), then the colour reset. The core writes it; the app's UI suite
/// draws it from here. Control characters in the command are shown as `?` so a stored string can never drive the
/// terminal.
pub fn command_note(command: &str) -> String {
    let mut note = String::from("\x1b[38;2;138;138;138mPrevious command ");
    note.extend(command.chars().map(|ch| if ch.is_control() { '?' } else { ch }));
    note.push_str(" ended; not re-run\x1b[39m\r\n");
    note
}

/// The line a shell shows that comes back without the agent the user had typed into it, because a tool restriction it
/// was started with cannot be repeated: in the colours of [`command_note`].
pub fn restriction_note(harness: &str) -> String {
    format!(
        "\x1b[38;2;138;138;138m{harness} was not resumed: it would come back without a tool restriction you gave it\x1b[39m\r\n"
    )
}

/// The line above an agent that comes back although nobody could read which options it was started with, a restriction maybe
/// among them: in the colours of [`command_note`].
pub fn options_unknown_note(harness: &str) -> String {
    format!(
        "\x1b[38;2;138;138;138m{harness} is back with its usual options: zookeepr could not read which ones you had started it with\x1b[39m\r\n"
    )
}

/// The line of a shell whose agent does not come back because its harness is no longer supported (`why`, which may name
/// a key only another release knows): in the colours of [`command_note`], and as harmless.
pub fn unsupported_note(why: &str) -> String {
    let why = why.replace(char::is_control, "?");
    format!("\x1b[38;2;138;138;138m{why}: the agent was not resumed\x1b[39m\r\n")
}

/// `terminal.update` [`TerminalUpdate`] → `{}`: moves, renames, pins and/or styles a tab; all persist.
pub const TERMINAL_UPDATE: &str = "terminal.update";
/// The `welcome.features` entry of a daemon that takes [`TerminalUpdate::pinned`]; an older one would leave it out in silence.
pub const TERMINAL_PIN: &str = "terminal.pin";
/// The `welcome.features` entry of a daemon that takes [`TerminalUpdate::worktree`].
pub const TERMINAL_TO_WORKTREE: &str = "terminal.to_worktree";

/// `terminal.update` params: `order` is the tab's new index among its worktree's tabs (clamped), in the new one when
/// `worktree` moves it too; `title` is the user's name for the tab, and an empty one clears it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalUpdate {
    pub id: TerminalId,
    /// The worktree the tab moves to, after its tabs: a selector, from where the caller is. Its program and
    /// the folder it is in stay as they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// `true`: the agent's latest result was seen (D39).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    /// The tab's own icon and colour, as [`crate::workspace::WorktreeRename`] has them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// The command a shell ran last, by the marks of the shell integration (OSC 133).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CommandState {
    Running,
    /// It ended; `code` where the shell said it.
    Ended {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<i32>,
    },
    /// A state a newer daemon sends.
    #[serde(other)]
    Unknown,
}

/// `terminal.detached` result: the names of what the user left running outside every terminal, or past its terminal's end
/// (`nohup`, `setsid`, a tmux server), and that ends with the daemon's PTY holders.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detached {
    #[serde(default)]
    pub programs: Vec<String>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn send_and_close_defaults() {
        let send: TerminalSend = serde_json::from_value(json!({"id":"t_1","text":"hi"})).unwrap();
        assert!(send.enter && !send.force);
        let send: TerminalSend = serde_json::from_value(json!({"id":"t_1","text":"","enter":false})).unwrap();
        assert!(!send.enter);
        let close: TerminalClose = serde_json::from_value(json!({"id":"t_1"})).unwrap();
        assert!(!close.force);
        let new: TerminalNewAt = serde_json::from_value(json!({"argv":["sh"],"worktree":"w_1","focus":true})).unwrap();
        assert_eq!(new.worktree.as_deref(), Some("w_1"));
        assert_eq!((new.params.argv, new.params.focus), (vec!["sh".to_owned()], true));
        let scope: TerminalScope = serde_json::from_value(json!({})).unwrap();
        assert_eq!(scope, TerminalScope::default());
    }

    #[test]
    fn put_file_wire_shape() {
        let put: TerminalPutFile =
            serde_json::from_value(json!({"id":"t_1","name":"image.png","data":"iVBO"})).unwrap();
        assert_eq!(
            (put.id.as_str(), put.name.as_str(), put.data.as_str()),
            ("t_1", "image.png", "iVBO")
        );
        assert!(serde_json::from_value::<TerminalPutFile>(json!({"id":"t_1","name":"a"})).is_err());
        assert_eq!(PUT_FILE_MAX, 8 * 1024 * 1024);
        let done = TerminalFilePut {
            path: "/s/files/t_1/image.png".into(),
        };
        assert_eq!(
            serde_json::to_value(done).unwrap(),
            json!({"path":"/s/files/t_1/image.png"})
        );
    }

    #[test]
    fn put_part_wire_shape() {
        let part = |value| serde_json::from_value::<TerminalPutPart>(value).unwrap();
        let first = json!({"id": "t_1", "total": 9, "name": "a.png", "data": "iVBO"});
        let more = json!({"id": "t_1", "data": "", "last": true});
        let read = (part(first.clone()), part(more.clone()));
        assert_eq!(
            (read.0.total, read.0.name.as_deref(), read.0.last),
            (Some(9), Some("a.png"), false)
        );
        assert_eq!((read.1.total, read.1.name.as_deref(), read.1.last), (None, None, true));
        assert_eq!(serde_json::to_value(read.0).unwrap(), first);
        assert_eq!(serde_json::to_value(read.1).unwrap(), more);
        assert_eq!((PUT_PART_MAX, PUT_FILES_MAX), (1024 * 1024, 4 * 1024 * 1024 * 1024));
        let done = TerminalFilesPut {
            paths: vec!["/s/files/t_1/a.png".into()],
        };
        assert_eq!(
            serde_json::to_value(done).unwrap(),
            json!({"paths": ["/s/files/t_1/a.png"]})
        );
    }

    #[test]
    fn command_note_is_muted_and_neutralises_control_characters() {
        assert_eq!(
            command_note("cargo watch -x test"),
            "\x1b[38;2;138;138;138mPrevious command cargo watch -x test ended; not re-run\x1b[39m\r\n"
        );
        assert_eq!(
            command_note("a\x1b]0;x\x07b\nc\u{9b}d"),
            "\x1b[38;2;138;138;138mPrevious command a?]0;x?b?c?d ended; not re-run\x1b[39m\r\n"
        );
        assert_eq!(
            unsupported_note("zookeepr no longer supports a\x1b]0;x\x07"),
            "\x1b[38;2;138;138;138mzookeepr no longer supports a?]0;x?: the agent was not resumed\x1b[39m\r\n"
        );
    }
}
