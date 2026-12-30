//! Random walks over the page of the changes: an agent writes, questions and answers cross each other, one gets lost, the
//! connection goes, and he presses about. Whatever happened, the page ends up with what is there.

use super::*;

const FILES: [&str; 4] = ["a", "b", "c", "d"];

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

/// The worktree and its core: how often each file was written, and the questions with their answers, once it has them.
struct Core {
    rounds: [u32; FILES.len()],
    checks: u64,
    open: Vec<(Ask, Option<Value>)>,
}

impl Core {
    fn text(&self, path: &str) -> String {
        let at = FILES.iter().position(|file| *file == path).expect("a file");
        format!("{path} in round {}", self.rounds[at])
    }

    /// Reads the worktree as it is now.
    fn reads(&self, ask: &Ask) -> Value {
        match &ask.call {
            Call::Changes(_) => listed(&FILES.map(|path| (path, ChangeKind::Modified))),
            Call::Diff { files, .. } => {
                let of = |id: &ChangeId| {
                    let line = json!({ "kind": "added", "text": self.text(&id.path) });
                    json!({ "id": id, "hunks": [{ "old_start": 1, "new_start": 1, "lines": [line] }] })
                };
                files.iter().map(of).collect()
            }
            Call::Bases(_) => json!({ "branches": ["main"] }),
            other => panic!("{other:?}"),
        }
    }

    fn answers(&mut self, files: &mut Files, at: usize, now: u64) {
        let (ask, read) = self.open.remove(at);
        let value = read.unwrap_or_else(|| self.reads(&ask));
        answer(files, &ask, value, now);
    }

    fn wrong(&self, files: &Files) -> Vec<String> {
        let shown = |path: &str| {
            let is = |block: &&crate::vm::files::block::Block| block.path() == path;
            let doc = files.changes.blocks.iter().find(is)?.doc.as_ref()?;
            Some(doc.text(0).to_owned())
        };
        let wrong = FILES.iter().filter(|path| shown(path) != Some(self.text(path)));
        wrong.map(|path| format!("{path}: {:?}", shown(path))).collect()
    }
}

fn walk(seed: u64) -> (Vec<&'static str>, Vec<String>) {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut files = files(PAGE);
    files.open_changes(None, 0);
    let mut core = Core {
        rounds: [0; FILES.len()],
        checks: 1,
        open: Vec::new(),
    };
    let (mut now, mut walked) = (0, Vec::new());
    for _ in 0..30 {
        now += [10, 300, POLL_MS][dice.roll(3)];
        let step = dice.roll(10);
        walked.push(match step {
            0 | 1 => {
                core.rounds[dice.roll(FILES.len())] += 1;
                core.checks += 1;
                files.set_status(status(core.checks, true), now);
                "written"
            }
            2 => {
                files.poll(now);
                "polled"
            }
            3 => {
                files.widen(dice.roll(FILES.len()));
                "widened"
            }
            4 if dice.roll(3) == 0 => {
                files.set_live(false, now);
                core.open.clear();
                files.set_live(true, now);
                "connected again"
            }
            5 if !core.open.is_empty() => {
                let at = dice.roll(core.open.len());
                core.open[at].1 = Some(core.reads(&core.open[at].0));
                "read"
            }
            6 if !core.open.is_empty() && dice.roll(3) == 0 => {
                let (ask, _) = core.open.remove(dice.roll(core.open.len()));
                files.answer(&ask, Reply::of(&ask, Err("git is busy".to_owned())), now);
                "refused"
            }
            _ if !core.open.is_empty() => {
                core.answers(&mut files, dice.roll(core.open.len()), now);
                "answered"
            }
            _ => "nothing",
        });
        core.open.extend(sent(&mut files).1.into_iter().map(|ask| (ask, None)));
    }
    // The agent is done, which the core tells, and everything is answered.
    core.checks += 1;
    files.set_status(status(core.checks, false), now);
    for _ in 0..12 {
        now += 10 * POLL_MS;
        files.poll(now);
        core.open.extend(sent(&mut files).1.into_iter().map(|ask| (ask, None)));
        while !core.open.is_empty() {
            core.answers(&mut files, 0, now);
            core.open.extend(sent(&mut files).1.into_iter().map(|ask| (ask, None)));
        }
    }
    (walked, core.wrong(&files))
}

#[test]
fn the_page_ends_up_with_what_is_there() {
    for seed in 1..=1_500 {
        let (walked, wrong) = walk(seed);
        assert!(wrong.is_empty(), "seed {seed}: {wrong:?} after {walked:?}");
    }
}

/// The lines around one file are opened while all are compared: the others are not left as they are.
#[test]
fn opening_unchanged_lines_leaves_no_other_file_behind() {
    let mut files = files(PAGE);
    files.open_changes(None, 0);
    let (_, asks) = sent(&mut files);
    let two = [("a", ChangeKind::Modified), ("b", ChangeKind::Modified)];
    answer(&mut files, &asks[0], listed(&two), 1);
    assert_eq!(sent(&mut files).0, ["diff 2"]);
    files.widen(0);
    let (names, asks) = sent(&mut files);
    assert_eq!(names, ["diff 1"], "the one he looks at first");
    answer(&mut files, &asks[0], diff_of(&asks[0]), 2);
    let (names, asks) = sent(&mut files);
    assert_eq!(names, ["diff 1"]);
    answer(&mut files, &asks[0], diff_of(&asks[0]), 3);
    assert!(files.changes.blocks.iter().all(|block| block.doc.is_some()));
}
