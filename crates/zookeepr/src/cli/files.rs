//! `zookeepr files …` and `zookeepr changes …`: the files of a worktree and what changed in them, asked of the core of
//! the caller's environment; `open` asks it to show them in the app (`app.ask`). Pure.

use crate::changes::MAX_CHANGES;
use clap::builder::RangedU64ValueParser;
use clap::{Args, Subcommand};
use zookeepr_proto::app_ask::AppOp;
use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::files::{
    Against, Block, CHANGES_BASES, CHANGES_DIFF, CHANGES_LIST, CHANGES_STAGE, Change, ChangeGroup, ChangeId, Changes,
    ChangesBases, ChangesDiff, ChangesList, ChangesStage, FILES_FIND, FILES_LIST, FileDiff, FilesFind, FilesList, Hunk,
    LineKind, Part,
};
use zookeepr_proto::notes::{
    CHANGES_NOTE_ADD, CHANGES_NOTE_EDIT, CHANGES_NOTE_MARK, CHANGES_NOTE_REMOVE, CHANGES_NOTES, NoteAdd, NoteEdit,
    NoteMark, NoteRemove, NoteState, NotesList, Side,
};

use super::args::{Call, Plan, to_value};
use super::env;

/// `--worktree W`, the caller's without it.
#[derive(Debug, Args)]
pub struct Tree {
    /// A worktree id, `<project>/<branch>` or path.
    #[arg(long, default_value = "current")]
    pub worktree: String,
}

/// `--against B`.
#[derive(Debug, Args)]
pub struct Compare {
    /// Compare with where the worktree's branch left this one, committed or not: what the branch adds. Without it,
    /// what is not committed, staged and not.
    #[arg(long, value_name = "BRANCH")]
    pub against: Option<String>,
}

/// Paths are those `files list` and `changes list` print: from the worktree's root.
#[derive(Debug, Subcommand)]
pub enum FilesCmd {
    /// List one folder, the root without one: folders first, what git ignores marked.
    List {
        dir: Option<String>,
        #[command(flatten)]
        tree: Tree,
    },
    /// Find files by a part of their name or path, the best first.
    Find {
        text: String,
        #[command(flatten)]
        tree: Tree,
    },
    /// Show a file in the app.
    Open {
        path: String,
        /// The line to show, from 1.
        #[arg(long, value_parser = RangedU64ValueParser::<u32>::new().range(1..))]
        line: Option<u32>,
        /// Bring it before the user.
        #[arg(long)]
        focus: bool,
        #[command(flatten)]
        tree: Tree,
    },
}

/// `PATH:LINE` or `PATH:FIRST-LAST`, lines from 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lines {
    pub path: String,
    pub first: u32,
    pub last: u32,
}

fn lines(value: &str) -> Result<Lines, String> {
    let parsed = value.rsplit_once(':').and_then(|(path, range)| {
        let (first, last) = range.split_once('-').unwrap_or((range, range));
        let (first, last) = (first.parse().ok()?, last.parse().ok()?);
        (!path.is_empty() && first >= 1 && last >= first).then(|| Lines {
            path: path.to_owned(),
            first,
            last,
        })
    });
    parsed.ok_or_else(|| "expected PATH:LINE or PATH:FIRST-LAST, lines from 1".into())
}

/// Paths are those `changes list` prints: from the worktree's root.
#[derive(Debug, Subcommand)]
pub enum ChangesCmd {
    /// List the changed files with their added and removed lines.
    List {
        #[command(flatten)]
        compare: Compare,
        /// Leave out what differs only in spacing.
        #[arg(long)]
        ignore_spacing: bool,
        #[command(flatten)]
        tree: Tree,
    },
    /// Show the changed lines of files or folders; of every changed file without a path.
    Show {
        paths: Vec<String>,
        #[command(flatten)]
        compare: Compare,
        #[arg(long)]
        ignore_spacing: bool,
        /// Unchanged lines around a change (3 without it).
        #[arg(long)]
        context: Option<u32>,
        #[command(flatten)]
        tree: Tree,
    },
    /// List what the worktree can be compared with, and the branch it most likely left.
    Bases {
        /// Also how many commits this branch lacks of the one it follows.
        #[arg(long, value_name = "BRANCH")]
        against: Option<String>,
        #[command(flatten)]
        tree: Tree,
    },
    /// Stage whole files or folders (`git add -A`), or with --hunk blocks of one file. No file is changed.
    Stage {
        #[arg(required = true)]
        paths: Vec<String>,
        /// Only this block of the one file: its place, from 1, among the hunks `changes show <path>` lists under
        /// `unstaged`. Can be given more than once.
        #[arg(long, value_name = "N", value_parser = RangedU64ValueParser::<u32>::new().range(1..))]
        hunk: Vec<u32>,
        #[command(flatten)]
        tree: Tree,
    },
    /// Take whole files or folders out of the index again (`git reset`), or with --hunk blocks of one file. No file is
    /// changed.
    Unstage {
        #[arg(required = true)]
        paths: Vec<String>,
        /// As for `stage`, among the hunks under `staged`.
        #[arg(long, value_name = "N", value_parser = RangedU64ValueParser::<u32>::new().range(1..))]
        hunk: Vec<u32>,
        #[command(flatten)]
        tree: Tree,
    },
    /// Leave a comment on lines of a changed file. From an agent's terminal it is the agent's comment, which the user reads
    /// beside the diff; from anywhere else it is "a command's". Neither goes into a message of the user's: only the app
    /// writes those.
    #[command(alias = "note")]
    Comment {
        /// PATH:LINE or PATH:FIRST-LAST, lines from 1, of the file as it is now.
        #[arg(value_name = "PATH:LINES", value_parser = lines)]
        at: Lines,
        #[arg(required = true)]
        text: Vec<String>,
        /// The lines are of the file as it was.
        #[arg(long)]
        old: bool,
        /// The comment is on the staged change: the lines are of the index (with --old, of the last commit).
        #[arg(long, conflicts_with = "against")]
        staged: bool,
        #[command(flatten)]
        compare: Compare,
        #[command(flatten)]
        tree: Tree,
    },
    /// The comments of the worktree with where their lines are now; without `at`, the lines are gone (outdated).
    #[command(alias = "notes")]
    Comments {
        #[command(flatten)]
        tree: Tree,
    },
    /// Change the text of a comment; an agent only of its own.
    #[command(alias = "note-edit")]
    CommentEdit {
        id: String,
        #[arg(required = true)]
        text: Vec<String>,
        #[command(flatten)]
        tree: Tree,
    },
    /// Remove a comment; an agent only one of its own.
    #[command(alias = "note-remove")]
    CommentRemove {
        id: String,
        #[command(flatten)]
        tree: Tree,
    },
    /// Mark a comment as dealt with, after doing what it asks for.
    #[command(alias = "note-done")]
    CommentDone {
        id: String,
        #[command(flatten)]
        tree: Tree,
    },
    /// Show what changed in the app, with a path at that file.
    Open {
        path: Option<String>,
        #[command(flatten)]
        compare: Compare,
        /// Bring it before the user.
        #[arg(long)]
        focus: bool,
        #[command(flatten)]
        tree: Tree,
    },
}

/// `changes show`: the list first, then the lines of what in it was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Show {
    pub list: ChangesList,
    pub paths: Vec<String>,
    pub context: Option<u32>,
}

/// `changes stage|unstage --hunk`: the file's diff first, for what it is and where its blocks are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunks {
    pub worktree: String,
    pub paths: Vec<String>,
    pub stage: bool,
    pub hunks: Vec<u32>,
}

impl Hunks {
    fn group(&self) -> ChangeGroup {
        if self.stage {
            ChangeGroup::Unstaged
        } else {
            ChangeGroup::Staged
        }
    }

    /// `changes.diff` of the file, in the group its blocks are moved out of.
    ///
    /// # Errors
    /// `bad_request` for more than one file.
    pub(super) fn diff_call(&self) -> Result<Call, ErrorBody> {
        let [path] = self.paths.as_slice() else {
            return Err(ErrorBody::bad_request("--hunk takes one file"));
        };
        Ok(Call {
            method: CHANGES_DIFF,
            params: to_value(&ChangesDiff {
                worktree: self.worktree.clone(),
                against: Against::Commit,
                ignore_spacing: false,
                files: vec![ChangeId {
                    group: self.group(),
                    path: path.clone(),
                }],
                context: None,
            }),
        })
    }

    /// `changes.stage` of the blocks asked for of `diffs`, the diff's answer.
    ///
    /// # Errors
    /// `bad_request` for a file whose blocks cannot be moved alone, or a hunk it has not.
    pub(super) fn stage_call(self, diffs: &[FileDiff]) -> Result<Call, ErrorBody> {
        let Some(diff) = diffs.first().filter(|diff| !diff.hunks.is_empty()) else {
            return Err(ErrorBody::bad_request("nothing changed there: take the whole file"));
        };
        let Some(stamp) = diff.stamp.clone() else {
            return Err(ErrorBody::bad_request(
                "this file has no blocks to take one by one: take the whole file",
            ));
        };
        let blocks = self
            .hunks
            .iter()
            .map(|&number| {
                let hunk = usize::try_from(number - 1).ok().and_then(|at| diff.hunks.get(at));
                hunk.map(block).ok_or_else(|| {
                    ErrorBody::bad_request(format!("there is no hunk {number}: the file has {}", diff.hunks.len()))
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(Call {
            method: CHANGES_STAGE,
            params: to_value(&ChangesStage {
                worktree: self.worktree,
                paths: self.paths,
                stage: self.stage,
                part: Some(Part {
                    stamp,
                    ignore_spacing: false,
                    blocks,
                }),
            }),
        })
    }
}

/// Every changed line of `hunk`.
fn block(hunk: &Hunk) -> Block {
    let (mut old, mut new) = (hunk.old_start, hunk.new_start);
    let mut block = Block::default();
    let widen = |span: &mut Option<(u32, u32)>, line| *span = Some((span.map_or(line, |span| span.0), line));
    for line in &hunk.lines {
        match line.kind {
            LineKind::Removed => widen(&mut block.old, old),
            LineKind::Added => widen(&mut block.new, new),
            LineKind::Same => {}
        }
        old += u32::from(line.kind != LineKind::Added);
        new += u32::from(line.kind != LineKind::Removed);
    }
    block
}

/// `path` as the core takes it: without a leading `./`, and on Windows with `/` for `\`.
fn relative(path: String) -> String {
    let path = if cfg!(windows) { path.replace('\\', "/") } else { path };
    match path.strip_prefix("./") {
        Some(rest) => rest.to_owned(),
        None => path,
    }
}

fn against(compare: Compare) -> Against {
    compare.against.map_or(Against::Commit, Against::Branch)
}

fn wire<T: serde::Serialize>(method: &'static str, params: &T) -> Plan {
    Plan::Wire(Call {
        method,
        params: to_value(params),
    })
}

pub(super) fn files(cmd: FilesCmd) -> Plan {
    match cmd {
        FilesCmd::List { dir, tree } => wire(
            FILES_LIST,
            &FilesList {
                worktree: tree.worktree,
                dir: dir.map(relative).filter(|dir| dir != ".").unwrap_or_default(),
            },
        ),
        FilesCmd::Find { text, tree } => wire(
            FILES_FIND,
            &FilesFind {
                worktree: tree.worktree,
                text,
            },
        ),
        FilesCmd::Open {
            path,
            line,
            focus,
            tree,
        } => Plan::Wire(env::ask(
            AppOp::FileOpen {
                worktree: tree.worktree,
                path: relative(path),
                line,
                focus,
            },
            None,
        )),
    }
}

fn stage(paths: Vec<String>, hunks: Vec<u32>, tree: Tree, stage: bool) -> Plan {
    if !hunks.is_empty() {
        return Plan::Hunks(Hunks {
            worktree: tree.worktree,
            paths: paths.into_iter().map(relative).collect(),
            stage,
            hunks,
        });
    }
    wire(
        CHANGES_STAGE,
        &ChangesStage {
            worktree: tree.worktree,
            paths: paths.into_iter().map(relative).collect(),
            stage,
            part: None,
        },
    )
}

pub(super) fn changes(cmd: ChangesCmd) -> Plan {
    match cmd {
        ChangesCmd::List {
            compare,
            ignore_spacing,
            tree,
        } => wire(
            CHANGES_LIST,
            &ChangesList {
                worktree: tree.worktree,
                against: against(compare),
                ignore_spacing,
                contents: Vec::new(),
            },
        ),
        ChangesCmd::Show {
            paths,
            compare,
            ignore_spacing,
            context,
            tree,
        } => Plan::Show(Show {
            list: ChangesList {
                worktree: tree.worktree,
                against: against(compare),
                ignore_spacing,
                contents: Vec::new(),
            },
            paths: paths.into_iter().map(relative).collect(),
            context,
        }),
        ChangesCmd::Bases { against, tree } => wire(
            CHANGES_BASES,
            &ChangesBases {
                worktree: tree.worktree,
                against,
            },
        ),
        ChangesCmd::Comment {
            at,
            text,
            old,
            staged,
            compare,
            tree,
        } => {
            let against = against(compare);
            let group = match (&against, staged) {
                (Against::Commit, true) => ChangeGroup::Staged,
                (Against::Commit, false) => ChangeGroup::Unstaged,
                _ => ChangeGroup::Branch,
            };
            wire(
                CHANGES_NOTE_ADD,
                &NoteAdd {
                    worktree: tree.worktree,
                    path: relative(at.path),
                    group,
                    against,
                    side: if old { Side::Old } else { Side::New },
                    first: at.first,
                    last: at.last,
                    text: text.join(" "),
                    // Whoever types the number says no more; the answer has the code it is on.
                    quote: None,
                },
            )
        }
        ChangesCmd::Comments { tree } => wire(
            CHANGES_NOTES,
            &NotesList {
                worktree: tree.worktree,
            },
        ),
        ChangesCmd::CommentEdit { id, text, tree } => wire(
            CHANGES_NOTE_EDIT,
            &NoteEdit {
                worktree: tree.worktree,
                id,
                text: text.join(" "),
            },
        ),
        ChangesCmd::CommentRemove { id, tree } => wire(
            CHANGES_NOTE_REMOVE,
            &NoteRemove {
                worktree: tree.worktree,
                id,
            },
        ),
        ChangesCmd::CommentDone { id, tree } => wire(
            CHANGES_NOTE_MARK,
            &NoteMark {
                worktree: tree.worktree,
                id,
                state: NoteState::Done,
            },
        ),
        ChangesCmd::Stage { paths, hunk, tree } => stage(paths, hunk, tree, true),
        ChangesCmd::Unstage { paths, hunk, tree } => stage(paths, hunk, tree, false),
        ChangesCmd::Open {
            path,
            compare,
            focus,
            tree,
        } => Plan::Wire(env::ask(
            AppOp::ChangesOpen {
                worktree: tree.worktree,
                against: against(compare),
                path: path.map(relative),
                focus,
            },
            None,
        )),
    }
}

impl Show {
    /// `changes.list` of it.
    pub(super) fn list_call(&self) -> Call {
        Call {
            method: CHANGES_LIST,
            params: to_value(&self.list),
        }
    }

    /// `changes.diff` of the files of `changes`, the list's answer, that were asked for: a path names a file, the old
    /// name of a renamed one, or a folder.
    ///
    /// # Errors
    /// `bad_request` for a path with no change.
    pub(super) fn diff_call(self, changes: Changes) -> Result<Call, ErrorBody> {
        let holds = |asked: &str, path: &str| {
            let asked = asked.strip_suffix('/').unwrap_or(asked);
            path.strip_prefix(asked)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        let is = |asked: &str, change: &Change| {
            holds(asked, &change.path) || change.old_path.as_deref().is_some_and(|old| holds(asked, old))
        };
        if let Some(path) = self
            .paths
            .iter()
            .find(|path| !changes.files.iter().any(|change| is(path, change)))
        {
            let (why, hint) = if changes.more {
                (
                    format!("no change at {path:?} among the first {MAX_CHANGES} changed files"),
                    "the list is cut there: git shows the rest",
                )
            } else {
                (
                    format!("nothing changed at {path:?}"),
                    "`zookeepr changes list` shows the changed files",
                )
            };
            return Err(ErrorBody::bad_request(why).with_hint(hint));
        }
        let files = changes
            .files
            .into_iter()
            .filter(|change| self.paths.is_empty() || self.paths.iter().any(|path| is(path, change)))
            .map(|change| ChangeId {
                group: change.group,
                path: change.path,
            })
            .collect();
        Ok(Call {
            method: CHANGES_DIFF,
            params: to_value(&ChangesDiff {
                worktree: self.list.worktree,
                against: self.list.against,
                ignore_spacing: self.list.ignore_spacing,
                files,
                context: self.context,
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use clap::Parser;
    use serde_json::{Value, json};

    use super::*;
    use crate::cli::args::{self, Cli};

    fn planned(argv: &str) -> Plan {
        let argv = std::iter::once("zookeepr").chain(argv.split(' '));
        let cli = Cli::try_parse_from(argv).unwrap_or_else(|err| panic!("{err}"));
        args::plan(cli.noun, Path::new("/w"))
    }

    fn sent(argv: &str) -> (&'static str, Value) {
        match planned(argv) {
            Plan::Wire(Call { method, params }) => (method, params),
            other => panic!("{argv} planned {other:?}"),
        }
    }

    #[test]
    fn verbs_ask_about_the_callers_worktree_unless_told() {
        for (argv, method, params) in [
            ("files list", "files.list", json!({"worktree": "current", "dir": ""})),
            (
                "files list ./src --worktree app/x",
                "files.list",
                json!({"worktree": "app/x", "dir": "src"}),
            ),
            (
                "files find conn",
                "files.find",
                json!({"worktree": "current", "text": "conn"}),
            ),
            (
                "files open ./a.rs --line 3",
                "app.ask",
                json!({"op": {"do": "file_open", "worktree": "current", "path": "a.rs", "line": 3, "focus": false}}),
            ),
            (
                "changes list --against main --ignore-spacing",
                "changes.list",
                json!({"worktree": "current", "against": {"branch": "main"}, "ignore_spacing": true}),
            ),
            ("changes bases", "changes.bases", json!({"worktree": "current"})),
            (
                "changes bases --against main",
                "changes.bases",
                json!({"worktree": "current", "against": "main"}),
            ),
            (
                "changes stage a b",
                "changes.stage",
                json!({"worktree": "current", "paths": ["a", "b"], "stage": true}),
            ),
            (
                "changes unstage a --worktree w_1",
                "changes.stage",
                json!({"worktree": "w_1", "paths": ["a"], "stage": false}),
            ),
            (
                "changes open a.rs --focus",
                "app.ask",
                json!({"op": {"do": "changes_open", "worktree": "current", "against": "commit", "path": "a.rs",
                    "focus": true}}),
            ),
        ] {
            assert_eq!(sent(argv), (method, params), "{argv}");
        }
        for wrong in ["changes stage", "files open a --line 0", "files open"] {
            let argv = std::iter::once("zookeepr").chain(wrong.split(' '));
            assert!(Cli::try_parse_from(argv).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_comment_names_its_lines_and_what_they_are_compared_with() {
        let params = |argv: &str| match planned(argv) {
            Plan::Wire(call) => call.params,
            other => panic!("{argv} planned {other:?}"),
        };
        assert_eq!(
            params("changes comment ./a:b:3-7 two words"),
            json!({"worktree": "current", "path": "a:b", "group": "unstaged", "against": "commit", "side": "new",
                "first": 3, "last": 7, "text": "two words"})
        );
        let old = params("changes note a:3 x --old --against main");
        assert_eq!(
            (&old["group"], &old["side"], &old["last"]),
            (&json!("branch"), &json!("old"), &json!(3))
        );
        assert_eq!(params("changes comment a:3 x --staged")["group"], "staged");
        for bad in ["a", "a:0", "a:3-2", ":3", "a:x"] {
            assert!(lines(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_hunk_is_every_changed_line_of_it() {
        let diffs: Vec<FileDiff> =
            serde_json::from_value(json!([{"id": {"group": "staged", "path": "a"}, "stamp": "s",
            "hunks": [
                {"old_start": 1, "new_start": 1, "lines": [{"kind": "added", "text": "x"}]},
                {"old_start": 7, "new_start": 9, "lines": [
                    {"kind": "same", "text": "a"}, {"kind": "removed", "text": "b"}, {"kind": "removed", "text": "c"},
                    {"kind": "added", "text": "d"}, {"kind": "same", "text": "e"}, {"kind": "added", "text": "f"}]},
            ]}]))
            .unwrap();
        let hunks = |argv: &str| match planned(argv) {
            Plan::Hunks(hunks) => hunks,
            other => panic!("{argv} planned {other:?}"),
        };
        let unstage = hunks("changes unstage a --hunk 2");
        assert_eq!(
            unstage.diff_call().unwrap().params["files"],
            json!([{"group": "staged", "path": "a"}])
        );
        assert_eq!(
            unstage.stage_call(&diffs).unwrap().params,
            json!({"worktree": "current", "paths": ["a"], "stage": false,
                "part": {"stamp": "s", "blocks": [{"old": [8, 9], "new": [10, 12]}]}})
        );
        assert!(hunks("changes stage a --hunk 3").stage_call(&diffs).is_err());
        assert!(hunks("changes stage a b --hunk 1").diff_call().is_err());
    }

    #[test]
    fn show_asks_for_the_changed_files_under_its_paths() {
        let changes: Changes = serde_json::from_value(json!({"files": [
            {"group": "staged", "path": "src/a", "kind": "modified"},
            {"group": "unstaged", "path": "src/a", "kind": "modified"},
            {"group": "unstaged", "path": "new", "old_path": "was", "kind": "renamed"},
            {"group": "unstaged", "path": "srcx", "kind": "added"},
        ]}))
        .unwrap();
        let shown = |argv: &str| {
            let Plan::Show(show) = planned(argv) else {
                panic!("{argv}");
            };
            show.diff_call(changes.clone())
        };
        let files = |argv: &str| shown(argv).unwrap().params["files"].clone();
        assert_eq!(files("changes show").as_array().unwrap().len(), 4);
        assert_eq!(
            files("changes show src/ was"),
            json!([
                {"group": "staged", "path": "src/a"},
                {"group": "unstaged", "path": "src/a"},
                {"group": "unstaged", "path": "new"},
            ])
        );
        assert!(shown("changes show src nothing").is_err());
    }
}
