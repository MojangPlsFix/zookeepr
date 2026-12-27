//! `zookeepr files …` and `zookeepr changes …`: the files of a worktree and what changed in them, asked of the core of
//! the caller's environment; `open` asks it to show them in the app (`app.ask`). Pure.

use clap::builder::RangedU64ValueParser;
use clap::{Args, Subcommand};
use zookeepr_proto::app_ask::AppOp;
use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::files::{
    Against, CHANGES_BASES, CHANGES_DIFF, CHANGES_LIST, CHANGES_STAGE, Change, ChangeId, Changes, ChangesBases,
    ChangesDiff, ChangesList, ChangesStage, FILES_FIND, FILES_LIST, FilesFind, FilesList,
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
        #[command(flatten)]
        tree: Tree,
    },
    /// Stage whole files or folders (`git add -A`). No file is changed.
    Stage {
        #[arg(required = true)]
        paths: Vec<String>,
        #[command(flatten)]
        tree: Tree,
    },
    /// Take whole files or folders out of the index again (`git reset`). No file is changed.
    Unstage {
        #[arg(required = true)]
        paths: Vec<String>,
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

fn stage(paths: Vec<String>, tree: Tree, stage: bool) -> Plan {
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
            },
            paths: paths.into_iter().map(relative).collect(),
            context,
        }),
        ChangesCmd::Bases { tree } => wire(
            CHANGES_BASES,
            &ChangesBases {
                worktree: tree.worktree,
            },
        ),
        ChangesCmd::Stage { paths, tree } => stage(paths, tree, true),
        ChangesCmd::Unstage { paths, tree } => stage(paths, tree, false),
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
            return Err(ErrorBody::bad_request(format!("nothing changed at {path:?}"))
                .with_hint("`zookeepr changes list` shows the changed files"));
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
