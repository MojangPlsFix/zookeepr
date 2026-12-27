//! A core's answer made ready to be shown. A large diff takes some ms: on a background thread.

use std::sync::Arc;

use serde_json::Value;
use zookeepr_proto::base64;
use zookeepr_proto::files::{Bases, ChangeId, Changes, FileContent, FileEntries, FoundFiles};
use zookeepr_proto::notes::PlacedNote;
use zookeepr_proto::text::hidden;

use super::ask::{Answer, Ask};
use super::block::{BINARY, CONTEXT};
use super::doc::Doc;

const EMPTY: &str = "Empty file";
const UNKNOWN: &str = "Update this app to see this file";

/// What the tab of one file shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text(Arc<Doc>),
    /// A picture's file.
    Picture(Arc<[u8]>),
    /// A line instead.
    Note(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    List(FileEntries),
    Read(Content),
    Find(FoundFiles),
    Changes(Changes),
    Diff(Vec<(ChangeId, Arc<Doc>)>),
    Bases(Bases),
    Comments(Vec<PlacedNote>),
    Comment(Box<PlacedNote>),
    Done,
}

/// More than a core keeps of one worktree.
const COMMENTS_MAX: usize = 1_000;

/// Nothing in the comment `placed` hides or turns the text around it.
fn show(placed: &mut PlacedNote) {
    let note = &mut placed.note;
    for text in note.code.iter_mut().chain([&mut note.text]) {
        let odd = |c: char| (c.is_control() && !matches!(c, '\n' | '\t')) || hidden(c);
        if text.contains(odd) {
            *text = text.replace(odd, "\u{fffd}");
        }
    }
}

/// 12345 → "12.1 KB".
fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{:.1} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

/// Whether `path` stays within the worktree, whatever the core sent: a server's names files, and the user's click leads there.
fn within(path: &str) -> bool {
    let part = |part: &str| !matches!(part, "" | "." | "..") && !part.contains('\0');
    path.split('/').all(part)
}

impl Reply {
    pub fn of(ask: &Ask, answer: Result<Value, String>) -> Result<Reply, String> {
        Ok(match ask.answer(answer?)? {
            Answer::List(mut entries) => {
                entries
                    .entries
                    .retain(|entry| within(&entry.name) && !entry.name.contains('/'));
                Reply::List(entries)
            }
            Answer::Find(mut found) => {
                found.paths.retain(|path| within(path));
                Reply::Find(found)
            }
            Answer::Changes(mut changes) => {
                changes.files.retain(|file| within(&file.path));
                Reply::Changes(changes)
            }
            Answer::Bases(bases) => Reply::Bases(bases),
            Answer::Comments(mut notes) => {
                notes.retain(|placed| within(&placed.note.path));
                notes.truncate(COMMENTS_MAX);
                notes.iter_mut().for_each(show);
                Reply::Comments(notes)
            }
            Answer::Comment(mut placed) => {
                show(&mut placed);
                Reply::Comment(placed)
            }
            Answer::Done => Reply::Done,
            Answer::Diff(files) => {
                let context = match &ask.call {
                    super::ask::Call::Diff { context, .. } => *context,
                    _ => CONTEXT[0],
                };
                Reply::Diff(
                    files
                        .iter()
                        .map(|file| (file.id.clone(), Arc::new(Doc::compared(file, context))))
                        .collect(),
                )
            }
            Answer::Read(content) => Reply::Read(match content {
                FileContent::Text { text, .. } if text.is_empty() => Content::Note(EMPTY.to_owned()),
                FileContent::Text { text, more, .. } => Content::Text(Arc::new(Doc::plain(&text, more))),
                FileContent::Picture { data, size: bytes } => match base64::decode(&data) {
                    Some(data) => Content::Picture(data.into()),
                    None => Content::Note(format!("{BINARY}, {}", size(bytes))),
                },
                FileContent::Binary { size: bytes } => Content::Note(format!("{BINARY}, {}", size(bytes))),
                FileContent::Unknown => Content::Note(UNKNOWN.to_owned()),
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::ask::Call;
    use super::*;

    fn reply(call: Call, answer: Value) -> Reply {
        let ask = Ask {
            worktree: "w".into(),
            serial: 1,
            call,
        };
        Reply::of(&ask, Ok(answer)).expect("read")
    }

    #[test]
    fn a_name_that_leads_out_of_the_worktree_is_left_out() {
        let entry = |name: &str| json!({ "name": name, "kind": "file" });
        let names = ["ok", "..", "a/b", "", "/etc"].map(entry);
        let Reply::List(got) = reply(Call::List(String::new()), json!({ "entries": names })) else {
            panic!("no list")
        };
        assert_eq!(got.entries.iter().map(|entry| &entry.name).collect::<Vec<_>>(), ["ok"]);
        let paths = json!({ "paths": ["a/b", "a/../../b", "/etc/passwd", "a//b"] });
        let Reply::Find(got) = reply(Call::Find("b".into()), paths) else {
            panic!("no files")
        };
        assert_eq!(got.paths, ["a/b"]);
    }

    #[test]
    fn what_is_no_text_says_so() {
        let read = |answer| match reply(Call::Read("a".into()), answer) {
            Reply::Read(Content::Note(note)) => note,
            other => format!("{other:?}"),
        };
        assert_eq!(read(json!({ "kind": "binary", "size": 2048 })), "Binary file, 2.0 KB");
        assert_eq!(read(json!({ "kind": "text", "text": "", "size": 0 })), "Empty file");
        assert_eq!(
            read(json!({ "kind": "picture", "data": "?", "size": 5 })),
            "Binary file, 5 bytes"
        );
        assert_eq!(read(json!({ "kind": "hologram" })), "Update this app to see this file");
    }
}
