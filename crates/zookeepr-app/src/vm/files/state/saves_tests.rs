//! Random walks over writing and saving comments, with answers that come late, cross each other or get lost with the
//! connection, and worktrees left meanwhile: no word of his is lost, and none is saved twice.

use super::*;

/// xorshift64.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }
}

#[derive(Default)]
struct Core {
    notes: Vec<PlacedNote>,
    made: usize,
    /// The questions, and the answers of those it has done.
    open: Vec<(Ask, Option<Value>)>,
}

impl Core {
    fn does(&mut self, ask: &Ask) -> Value {
        match &ask.call {
            Call::AddComment { text, .. } => {
                self.made += 1;
                let note = made(&format!("n{}", self.made), text);
                self.notes.push(note.clone());
                serde_json::to_value(note).expect("json")
            }
            Call::EditComment { id, text, .. } => {
                let of = self.notes.iter_mut().find(|placed| placed.note.id == *id);
                text.clone_into(&mut of.expect("a comment of its own").note.text);
                json!({})
            }
            Call::Comments => json!({ "notes": self.notes }),
            Call::Changes(_) => {
                json!({ "files": [change(ChangeGroup::Unstaged, "a", ChangeKind::Modified, 1, 0)], "more": false })
            }
            Call::Bases(_) => json!({ "branches": ["main"] }),
            other => panic!("{other:?}"),
        }
    }

    fn hears(&mut self, files: &mut Files) {
        let known = |ask: &Ask| !matches!(ask.call, Call::Diff { .. } | Call::Stands { .. } | Call::Read(_));
        let asks = files.take_asks().into_iter().filter(known);
        self.open.extend(asks.map(|ask| (ask, None)));
    }

    fn answers(&mut self, files: &mut Files, at: usize, here: bool, now: u64) {
        let (ask, done) = self.open.remove(at);
        let value = done.unwrap_or_else(|| self.does(&ask));
        let reply = Reply::of(&ask, Ok(value));
        if here {
            files.answer(&ask, reply, now);
        } else {
            files.answer_away(&ask, reply);
        }
        self.hears(files);
    }
}

fn walk(seed: u64) -> Result<(), String> {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut files = files(Vec::new());
    files.changes.step(true);
    let mut core = Core::default();
    let (mut words, mut here, mut walked) = (Vec::new(), true, Vec::new());
    for now in 10..60 {
        let step = dice.roll(12);
        walked.push(match step {
            0..=2 if here => {
                if files.comments.open().is_none() {
                    let boxes: Vec<_> = files
                        .comments
                        .writings()
                        .map(|writing| Item::Writing(writing.id))
                        .collect();
                    let notes = files
                        .comments
                        .notes()
                        .iter()
                        .map(|placed| Item::Note(placed.note.id.clone()));
                    let items: Vec<_> = boxes.into_iter().chain(notes).collect();
                    match dice.roll(items.len() + 1) {
                        0 => _ = files.comment_here(),
                        at => files.edit(&items[at - 1]),
                    }
                }
                let Some(open) = files.comments.open() else { continue };
                words.push(format!("<{}>", words.len()));
                let text = format!("{}{}", open.text, words[words.len() - 1]);
                files.write(&text);
                "written"
            }
            3 | 4 if here => {
                files.save_writing();
                "saved"
            }
            5 if here => {
                files.close_writing();
                "closed"
            }
            6 => {
                here = !here;
                if here {
                    files.set_live(true, now)
                } else {
                    files.leave()
                }
                if here { "back" } else { "left" }
            }
            7 if dice.roll(3) == 0 => {
                // Some of what was asked was done all the same.
                for (ask, done) in std::mem::take(&mut core.open) {
                    if done.is_none() && dice.roll(2) == 0 {
                        core.does(&ask);
                    }
                }
                files.lose_message();
                files.set_live(false, now);
                if here {
                    files.set_live(true, now);
                }
                "cut off"
            }
            8 if !core.open.is_empty() => {
                let at = dice.roll(core.open.len());
                if core.open[at].1.is_none() {
                    let ask = core.open[at].0.clone();
                    core.open[at].1 = Some(core.does(&ask));
                }
                "done"
            }
            _ if !core.open.is_empty() => {
                let at = dice.roll(core.open.len());
                core.answers(&mut files, at, here, now);
                "answered"
            }
            _ => "nothing",
        });
        files.pump();
        core.hears(&mut files);
    }
    if !here {
        files.set_live(true, 100);
    }
    for round in 0..10 {
        files.refresh(1_000 * round);
        core.hears(&mut files);
        while !core.open.is_empty() {
            core.answers(&mut files, 0, true, 1_000 * round + 1);
        }
    }
    let wrong = |what: &str| {
        Err(format!(
            "{what} after {walked:?}: {:?} and {:?}",
            core.notes, files.comments
        ))
    };
    for word in &words {
        let saved = core
            .notes
            .iter()
            .filter(|placed| placed.note.text.contains(word.as_str()))
            .count();
        let stands = files
            .comments
            .writings()
            .any(|writing| writing.text.contains(word.as_str()));
        if saved > 1 || saved == 0 && !stands {
            return wrong(&format!("{word} is saved {saved} times"));
        }
    }
    for writing in files.comments.writings().filter(|writing| !writing.open) {
        let of = core
            .notes
            .iter()
            .find(|placed| Some(&placed.note.id) == writing.note.as_ref());
        if writing.sent.is_some() || of.is_some_and(|placed| placed.note.text == writing.text) {
            return wrong("a box says that it is not saved");
        }
    }
    Ok(())
}

#[test]
fn no_word_is_lost_or_saved_twice() {
    for seed in 1..=1_500 {
        if let Err(wrong) = walk(seed) {
            panic!("seed {seed}: {wrong}");
        }
    }
}
