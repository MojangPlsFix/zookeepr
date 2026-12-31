//! A core's answer made ready to be shown. A large diff takes some ms: on a background thread.

use std::sync::Arc;

use serde_json::Value;
use zookeepr_proto::base64;
use zookeepr_proto::files::{Bases, ChangeId, Changes, FileContent, FileEntries, FoundFiles};
use zookeepr_proto::notes::PlacedNote;
use zookeepr_proto::text::hidden;

use super::ask::{Answer, Ask};
use super::block::{BINARY, CONTEXT, EMPTY};
use super::code::Dress;
use super::doc::Doc;
use super::state::shown::Kind;

const UNKNOWN: &str = "Update this app to see this file";

/// What the tab of one file shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text(Arc<Doc>),
    /// A text with a terminal's colour codes, and as it reads in their colours.
    Coloured {
        raw: Arc<Doc>,
        clean: Arc<Doc>,
        dress: Box<Dress>,
    },
    /// A picture's file.
    Picture(Arc<[u8]>),
    /// A line instead.
    Note(String),
}

/// A part of a file ([`zookeepr_proto::files::FilePart`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub stamp: String,
    pub size: u64,
    pub from: u64,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    List(FileEntries),
    Read(Content),
    Part(Piece),
    /// A side of a changed file, and the bytes it has.
    Version(Content, u64),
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
    for text in note.quote.code.iter_mut().chain([&mut note.text]) {
        let odd = |c: char| (c.is_control() && !matches!(c, '\n' | '\t')) || hidden(c);
        if text.contains(odd) {
            *text = text.replace(odd, "\u{fffd}");
        }
    }
}

/// 12345 → "12.1 KB".
pub fn size(bytes: u64) -> String {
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
    /// The comment that the core made, when this is one.
    pub fn comment(self) -> Option<PlacedNote> {
        match self {
            Reply::Comment(placed) => Some(*placed),
            _ => None,
        }
    }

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
            Answer::Part(part) => Reply::Part(Piece {
                data: base64::decode(&part.data).ok_or("the core's answer is no base64")?,
                stamp: part.stamp,
                size: part.size,
                from: part.from,
            }),
            Answer::Read(content) if matches!(ask.call, super::ask::Call::Version { .. }) => {
                let bytes = match content {
                    FileContent::Text { size, .. }
                    | FileContent::Picture { size, .. }
                    | FileContent::Binary { size } => size,
                    FileContent::Unknown => 0,
                };
                Reply::Version(shown(content), bytes)
            }
            Answer::Read(content) => Reply::Read(match (&ask.call, shown(content)) {
                (super::ask::Call::Read(path), Content::Text(doc)) if Kind::of(path, None).is_none() => coloured(doc),
                (_, content) => content,
            }),
        })
    }
}

/// The file of `doc` with what its terminal codes make of it, when it has some.
fn coloured(doc: Arc<Doc>) -> Content {
    match Dress::coloured(&doc) {
        Some((clean, dress)) => Content::Coloured {
            raw: doc,
            clean: Arc::new(clean),
            dress: Box::new(dress),
        },
        None => Content::Text(doc),
    }
}

/// What the page shows of a file's `content`.
fn shown(content: FileContent) -> Content {
    match content {
        FileContent::Text { text, .. } if text.is_empty() => Content::Note(EMPTY.to_owned()),
        FileContent::Text { text, more, .. } => Content::Text(Arc::new(Doc::plain(&text, more))),
        FileContent::Picture { data, size: bytes } => match base64::decode(&data) {
            Some(data) => Content::Picture(data.into()),
            None => Content::Note(format!("{BINARY}, {}", size(bytes))),
        },
        FileContent::Binary { size: bytes } => Content::Note(format!("{BINARY}, {}", size(bytes))),
        FileContent::Unknown => Content::Note(UNKNOWN.to_owned()),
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

    /// Opened further, a file whose lines go on says so: how many were asked for decides it.
    #[test]
    fn a_wider_diff_knows_where_the_file_goes_on() {
        let lines = |same: usize| {
            let same = (0..same).map(|at| json!({ "kind": "same", "text": format!("{at}") }));
            [json!({ "kind": "added", "text": "new" })]
                .into_iter()
                .chain(same)
                .collect::<Vec<_>>()
        };
        let goes_on = |context, same| {
            let id = ChangeId {
                group: zookeepr_proto::files::ChangeGroup::Unstaged,
                path: "a".into(),
            };
            let answer = json!([{ "id": id, "hunks": [{ "old_start": 1, "new_start": 1, "lines": lines(same) }] }]);
            let call = Call::Diff {
                of: super::super::ask::Comparison::default(),
                files: vec![id],
                context,
            };
            let Reply::Diff(docs) = reply(call, answer) else {
                panic!("no diff")
            };
            !docs[0].1.gaps.is_empty()
        };
        assert!(goes_on(3, 3) && goes_on(25, 25));
        assert!(!goes_on(25, 3), "that is its end");
    }

    /// A comment may have several lines, and nothing in it turns the text around it.
    #[test]
    fn a_comment_keeps_its_lines_and_hides_nothing() {
        let note = crate::vm::files::comments::tests::note;
        let mut placed = note("n1", zookeepr_proto::files::ChangeGroup::Unstaged, 1, "a\u{202e}b");
        placed.note.text = "one\n\ttwo\x1b[2J".to_owned();
        let answer = json!({ "notes": [placed] });
        let Reply::Comments(notes) = reply(Call::Comments, answer) else {
            panic!("no comments")
        };
        assert_eq!(notes[0].note.text, "one\n\ttwo\u{fffd}[2J");
        assert_eq!(notes[0].note.quote.code, ["a\u{fffd}b"]);
    }
}
