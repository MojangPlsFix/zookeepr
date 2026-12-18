//! Palette jumps and choosers (M2.U2; PLAN §Palette `env › project › worktree › tab`, D30b; mockup f3-palette).
//!
//! - The command palette lists the current environment's worktrees after the actions (`wt:<id>`): the worktree's
//!   name, its branch as mono detail and the project as end text, after the worktree's roll-up status glyph as the
//!   tree shows it (f3-palette's `[working] Login rework`), or an empty lead slot without an agent (D27).
//! - Go to project (`project.goto`) lists every connected environment's projects as `<env> › <project>` with
//!   the environment muted (`type.roles.ancestor`); Enter makes the project current in its environment.
//! - The new-tab chooser lists Shell, then the programs on PATH, in `copy.harness_names` order, each with its
//!   quick-launch chord (AC-TABS-21, AC-TABS-25; user 2026-12-14: programs not on PATH have no row).
//! - The new-worktree step's [`Source`] comes from the project and its worktrees.

#![allow(
    clippy::single_range_in_vec_init,
    reason = "span lists (mono, muted, matched) often hold one range"
)]

use zookeepr_proto::model::{ProjectView, Worktree};
use zookeepr_proto::worktree::{BranchInfo, Branches};

use crate::vm::keymap::Keymap;
use crate::vm::new_worktree::{Branch, Checkout, Source, branch_end, tilde};
use crate::vm::palette::{Group, Lead, PaletteItem};
use crate::vm::status::TreeStatus;
use crate::vm::tabs::{ChooserEntry, Harness};

const WORKTREE: &str = "wt:";
const PROJECT: &str = "project:";
const HARNESS: &str = "harness:";
/// Between the environment and the project of a Go to project row.
const CRUMB: &str = " › ";

/// A project's display name: its alias, else its name.
pub fn project_name(project: &ProjectView) -> &str {
    project.project.alias.as_deref().unwrap_or(&project.project.name)
}

/// The command palette's worktree rows for `worktrees`, whose projects are in `projects`, each led by its glyph
/// in `status`.
pub fn worktree_items(projects: &[ProjectView], worktrees: &[Worktree], status: &TreeStatus) -> Vec<PaletteItem> {
    worktrees
        .iter()
        .map(|w| {
            let item = PaletteItem::new(format!("{WORKTREE}{}", w.id.as_str()), w.name.clone())
                .group(Group::Worktrees)
                .lead(status.glyph(w.id.as_str()).map_or(Lead::Blank, Lead::Status));
            let item = match &w.branch {
                Some(branch) => item.detail(branch.clone()),
                None => item,
            };
            match projects.iter().find(|p| p.project.id == w.project) {
                Some(project) => item.end(project_name(project).to_owned()),
                None => item,
            }
        })
        .collect()
}

/// The worktree id a `wt:<id>` row stands for.
pub fn worktree_of(key: &str) -> Option<&str> {
    key.strip_prefix(WORKTREE)
}

/// One environment's projects for Go to project.
pub struct EnvProjects<'a> {
    pub env: &'a str,
    /// The rail's label (`WSL · Ubuntu`, `Windows`).
    pub label: &'a str,
    pub projects: &'a [ProjectView],
}

/// The open Go to project palette: its rows' targets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GoToProject {
    /// (row key, environment id, project id) in row order.
    targets: Vec<(String, String, String)>,
    items: Vec<PaletteItem>,
}

impl GoToProject {
    /// Every project of `envs`, environment by environment in the given order, projects in user order.
    pub fn new(envs: &[EnvProjects<'_>]) -> GoToProject {
        let mut jump = GoToProject::default();
        for env in envs {
            for project in env.projects {
                let id = project.project.id.as_str();
                // The same project id may exist in two environments: the key names both.
                let key = format!("{PROJECT}{}/{id}", env.env);
                let ancestor = env.label.len() + CRUMB.len();
                let title = format!("{}{CRUMB}{}", env.label, project_name(project));
                jump.items.push(
                    PaletteItem::new(key.clone(), title)
                        .group(Group::Choices)
                        .muted(vec![0..ancestor]),
                );
                jump.targets.push((key, env.env.to_owned(), id.to_owned()));
            }
        }
        jump
    }

    pub fn items(&self) -> Vec<PaletteItem> {
        self.items.clone()
    }

    /// The (environment, project) the row `key` stands for.
    pub fn resolve(&self, key: &str) -> Option<(&str, &str)> {
        self.targets
            .iter()
            .find(|(k, _, _)| k == key)
            .map(|(_, env, project)| (env.as_str(), project.as_str()))
    }
}

/// The quick-launch action of `harness` (`tab.new_shell` … `tab.new_pi`).
pub const fn quick_launch(harness: Harness) -> &'static str {
    match harness {
        Harness::Shell => "tab.new_shell",
        Harness::Claude => "tab.new_claude",
        Harness::Codex => "tab.new_codex",
        Harness::Omp => "tab.new_omp",
        Harness::Pi => "tab.new_pi",
    }
}

/// The program whose quick-launch action is `id` (`tab.new_claude` → Claude Code).
pub fn launch_harness(id: &str) -> Option<Harness> {
    Harness::ALL.into_iter().find(|h| quick_launch(*h) == id)
}

/// The new-tab chooser rows: the entries on PATH in chooser order, each with its harness icon and its
/// quick-launch chord from `keymap`.
pub fn harness_items(entries: &[ChooserEntry], keymap: &Keymap) -> Vec<PaletteItem> {
    Harness::ALL
        .into_iter()
        .filter(|h| entries.iter().any(|e| e.harness == *h && e.on_path))
        .map(|h| {
            PaletteItem::new(format!("{HARNESS}{}", h.id()), h.name())
                .group(Group::Choices)
                .lead(Lead::Icon(h.icon()))
                .chord(keymap.chord_for(quick_launch(h)))
        })
        .collect()
}

/// The row key of `harness` in the chooser.
pub fn harness_key(harness: Harness) -> String {
    format!("{HARNESS}{}", harness.id())
}

/// The program a `harness:<kind>` row stands for.
pub fn harness_of(key: &str) -> Option<Harness> {
    key.strip_prefix(HARNESS).and_then(Harness::from_id)
}

/// The new-worktree step's source from `worktree.branches` (M2.P9): its base, then every local and `origin`
/// branch but the `origin` ones a local branch tracks (its row stands for both, FIXTURES f3-reuse); a local one
/// checked out in a listed worktree opens it, the others show counters and age at `now_ms` (Unix ms).
pub fn branches_source(
    project: &ProjectView,
    worktrees: &[Worktree],
    home: &str,
    answer: &Branches,
    now_ms: u64,
) -> Source {
    let tracked = |b: &BranchInfo| {
        answer
            .branches
            .iter()
            .any(|l| l.upstream.as_deref() == Some(b.name.as_str()))
    };
    let branches = answer
        .branches
        .iter()
        .filter(|b| !(b.remote && tracked(b)))
        .map(|b| {
            // A checkout the app has not listed yet still opens (AC-WT-08); the core adds it on reuse.
            let checkout = b
                .worktree
                .as_ref()
                .map(|id| match worktrees.iter().find(|w| w.id == *id) {
                    Some(w) => Checkout {
                        worktree: w.id.as_str().to_owned(),
                        alias: w.alias.clone(),
                        path: Some(tilde(w.path.as_str(), home)),
                    },
                    None => Checkout {
                        worktree: id.as_str().to_owned(),
                        alias: None,
                        path: None,
                    },
                });
            let end = match checkout {
                Some(_) => None,
                None => branch_end(b.ahead, b.behind, b.committed_ms, now_ms),
            };
            Branch {
                name: b.name.clone(),
                remote: b.remote,
                checkout,
                end,
            }
        })
        .collect();
    Source {
        project: project.project.id.as_str().to_owned(),
        root: project.project.root.as_str().to_owned(),
        home: home.to_owned(),
        base: Some(answer.base.clone()),
        branches,
    }
}

/// The new-worktree step's source for `project` until `worktree.branches` answers: no base yet (none is assumed,
/// a repository may have no `origin`), and every worktree's branch is a local branch that opens it. Paths are
/// shown with the environment's `home` as `~`.
pub fn worktree_source(project: &ProjectView, worktrees: &[Worktree], home: &str) -> Source {
    let own: Vec<&Worktree> = worktrees.iter().filter(|w| w.project == project.project.id).collect();
    let branches = own
        .iter()
        .filter_map(|w| {
            Some(Branch {
                name: w.branch.clone()?,
                remote: false,
                checkout: Some(Checkout {
                    worktree: w.id.as_str().to_owned(),
                    alias: w.alias.clone(),
                    path: Some(tilde(w.path.as_str(), home)),
                }),
                end: None,
            })
        })
        .collect();
    Source {
        project: project.project.id.as_str().to_owned(),
        root: project.project.root.as_str().to_owned(),
        home: home.to_owned(),
        base: None,
        branches,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use zookeepr_proto::model::{EnvId, EnvPath, Project, ProjectKind};

    use super::*;
    use crate::vm::tabs::TabStatus;

    fn project(id: &str, name: &str, alias: Option<&str>, default: Option<&str>) -> ProjectView {
        ProjectView {
            env: EnvId::Wsl("Ubuntu".into()),
            project: Project {
                id: id.parse().expect("project id"),
                name: name.into(),
                alias: alias.map(Into::into),
                icon: None,
                color: None,
                groups: Vec::new(),
                root: EnvPath(format!("/src/{name}")),
                kind: ProjectKind::Git,
                default_branch: default.map(Into::into),
                order: 0,
                worktrees: Vec::new(),
            },
        }
    }

    fn worktree(id: &str, project: &str, name: &str, branch: Option<&str>, main: bool) -> Worktree {
        Worktree {
            hidden: false,
            id: id.parse().expect("worktree id"),
            project: project.parse().expect("project id"),
            env: EnvId::Wsl("Ubuntu".into()),
            name: name.into(),
            path: EnvPath(format!("/src/{name}")),
            main,
            order: 0,
            branch: branch.map(Into::into),
            detached: None,
            locked: None,
            prunable: None,
            alias: (name == "Login rework").then(|| name.to_owned()),
            group: None,
            status: None,
        }
    }

    const P: &str = "p_00000001";
    const Q: &str = "p_00000002";

    #[test]
    fn worktree_rows_show_branch_and_project() {
        let projects = [
            project(P, "zookeepr", None, None),
            project(Q, "herdr", Some("Herdr app"), None),
        ];
        let worktrees = [
            worktree("w_00000001", P, "Login rework", Some("feat/login"), false),
            worktree("w_00000002", Q, "main", None, true),
            worktree("w_00000003", "p_00000009", "orphan", None, false),
        ];
        let status = TreeStatus::new(
            &worktrees,
            [
                ("/src/Login rework", Some(TabStatus::Idle), None),
                ("/src/Login rework", Some(TabStatus::Working), None),
                ("/src/main", None, None),
            ],
        );
        let items = worktree_items(&projects, &worktrees, &status);
        let login = &items[0];
        assert_eq!(
            (
                login.id.as_ref(),
                login.title.as_ref(),
                login.detail.as_deref(),
                login.end.as_deref()
            ),
            ("wt:w_00000001", "Login rework", Some("feat/login"), Some("zookeepr"))
        );
        // The tree's roll-up glyph leads the row; a worktree without an agent keeps the slot empty (D27).
        assert_eq!(
            (login.group, login.lead),
            (Group::Worktrees, Lead::Status(TabStatus::Working))
        );
        assert_eq!(items[1].lead, Lead::Blank);
        assert_eq!(
            (items[1].detail.as_deref(), items[1].end.as_deref()),
            (None, Some("Herdr app"))
        );
        assert_eq!(items[2].end, None);
        assert_eq!(worktree_of("wt:w_00000001"), Some("w_00000001"));
        assert_eq!(worktree_of("project:p_1"), None);
    }

    #[test]
    fn go_to_project_spans_environments() {
        let native = [project(P, "mc-modpack", None, None)];
        let wsl = [
            project(Q, "zookeepr", None, None),
            project("p_00000003", "x", Some("dotfiles"), None),
        ];
        let jump = GoToProject::new(&[
            EnvProjects {
                env: "native",
                label: "Windows",
                projects: &native,
            },
            EnvProjects {
                env: "wsl:Ubuntu",
                label: "WSL · Ubuntu",
                projects: &wsl,
            },
        ]);
        let items = jump.items();
        let titles: Vec<&str> = items.iter().map(|i| i.title.as_ref()).collect();
        assert_eq!(
            titles,
            [
                "Windows › mc-modpack",
                "WSL · Ubuntu › zookeepr",
                "WSL · Ubuntu › dotfiles"
            ]
        );
        assert_eq!(items[0].muted, [0..12]);
        assert_eq!(items[1].muted, [0.."WSL · Ubuntu › ".len()]);
        assert!(items.iter().all(|i| i.group == Group::Choices && i.lead == Lead::None));
        assert_eq!(jump.resolve("project:wsl:Ubuntu/p_00000002"), Some(("wsl:Ubuntu", Q)));
        assert_eq!(jump.resolve("project:native/p_00000001"), Some(("native", P)));
        assert_eq!(jump.resolve("project:p_00000001"), None);
        assert_eq!(jump.resolve("wt:p_00000001"), None);
        // One project id in two environments: two rows, each resolving to its own environment.
        let twice = GoToProject::new(&[
            EnvProjects {
                env: "native",
                label: "Linux",
                projects: &native,
            },
            EnvProjects {
                env: "wsl:Ubuntu",
                label: "WSL · Ubuntu",
                projects: &native,
            },
        ]);
        let keys: Vec<String> = twice.items().iter().map(|i| i.id.to_string()).collect();
        assert_eq!(keys, ["project:native/p_00000001", "project:wsl:Ubuntu/p_00000001"]);
        assert_eq!(twice.resolve(&keys[1]), Some(("wsl:Ubuntu", P)));
    }

    #[test]
    fn quick_launch_ids_name_their_program() {
        for h in Harness::ALL {
            assert_eq!(launch_harness(quick_launch(h)), Some(h));
        }
        assert_eq!(launch_harness("tab.new"), None);
        assert_eq!(launch_harness("tab.new_emacs"), None);
    }

    #[test]
    fn chooser_lists_programs_on_path_with_their_chords() {
        let (keymap, _) = Keymap::from_config(
            &BTreeMap::from([("tab.new_codex".to_owned(), "none".to_owned())]),
            crate::vm::keymap::DEFAULT_KEYS.iter().map(|(id, _)| *id),
        );
        let entry = |harness, on_path| ChooserEntry { harness, on_path };
        let entries = [
            entry(Harness::Omp, true),
            entry(Harness::Codex, true),
            entry(Harness::Pi, false),
            entry(Harness::Shell, true),
            entry(Harness::Claude, true),
        ];
        let items = harness_items(&entries, &keymap);
        let keys: Vec<&str> = items.iter().map(|i| i.id.as_ref()).collect();
        assert_eq!(
            keys,
            ["harness:shell", "harness:claude", "harness:codex", "harness:omp"]
        );
        let titles: Vec<&str> = items.iter().map(|i| i.title.as_ref()).collect();
        assert_eq!(titles, ["Shell", "Claude Code", "Codex", "omp"]);
        assert_eq!(items[0].chord.map(|c| c.to_string()).as_deref(), Some("Ctrl+Shift+1"));
        assert_eq!(items[1].chord.map(|c| c.to_string()).as_deref(), Some("Ctrl+Shift+2"));
        assert_eq!(items[2].chord, None, "unbound");
        assert_eq!(items[3].lead, Lead::Icon(Harness::Omp.icon()));
        assert!(items.iter().all(|i| i.group == Group::Choices));
        assert_eq!(harness_of("harness:codex"), Some(Harness::Codex));
        assert_eq!(harness_of("harness:nope"), None);
        assert_eq!(harness_of("codex"), None);
        assert_eq!(harness_key(Harness::Pi), "harness:pi");
        assert_eq!(
            Harness::ALL.map(quick_launch),
            [
                "tab.new_shell",
                "tab.new_claude",
                "tab.new_codex",
                "tab.new_omp",
                "tab.new_pi"
            ]
        );
    }

    #[test]
    fn branches_source_from_worktree_branches() {
        const DAY: u64 = 86_400_000;
        let now = 1_000 * DAY;
        let info = |name: &str, remote, worktree: Option<&str>, behind, days: Option<u64>| BranchInfo {
            name: name.into(),
            remote,
            worktree: worktree.map(|w| w.parse().expect("worktree id")),
            upstream: None,
            ahead: 0,
            behind,
            committed_ms: days.map(|d| now - d * DAY),
        };
        let worktrees = [
            worktree("w_00000001", P, "zookeepr", Some("main"), true),
            worktree("w_00000002", P, "Login rework", Some("feat/login"), false),
        ];
        let answer = Branches {
            base: "origin/main".into(),
            branches: vec![
                info("feat/login", false, Some("w_00000002"), 0, Some(1)),
                BranchInfo {
                    upstream: Some("origin/feat/login-sso".into()),
                    ..info("feat/login-sso", false, None, 3, Some(5))
                },
                info("gone", false, Some("w_00000009"), 0, None),
                info("origin/feat/login-sso", true, None, 0, Some(1)),
                info("origin/hotfix/login-fix", true, None, 0, Some(2)),
            ],
        };
        let source = branches_source(&project(P, "zookeepr", None, None), &worktrees, "/src", &answer, now);
        assert_eq!(
            (
                source.project.as_str(),
                source.root.as_str(),
                source.home.as_str(),
                source.base.as_deref().unwrap_or_default()
            ),
            (P, "/src/zookeepr", "/src", "origin/main")
        );
        let rows: Vec<(&str, bool, Option<&str>, Option<&str>)> = source
            .branches
            .iter()
            .map(|b| {
                let path = b.checkout.as_ref().and_then(|c| c.path.as_deref());
                (b.name.as_str(), b.remote, path, b.end.as_deref())
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("feat/login", false, Some("~/Login rework"), None),
                ("feat/login-sso", false, None, Some("↓3  5d")),
                ("gone", false, None, None),
                ("origin/hotfix/login-fix", true, None, Some("2d")),
            ]
        );
        // AC-WT-08: a checkout the app has not listed still opens, by its id, with no path to show.
        assert_eq!(
            source.branches[2].checkout,
            Some(Checkout {
                worktree: "w_00000009".into(),
                alias: None,
                path: None
            })
        );
        let login = source.branches[0].checkout.as_ref().expect("checkout");
        assert_eq!(
            (login.worktree.as_str(), login.alias.as_deref()),
            ("w_00000002", Some("Login rework"))
        );
    }

    #[test]
    fn worktree_source_from_the_model() {
        let worktrees = [
            worktree("w_00000001", P, "zookeepr", Some("main"), true),
            worktree("w_00000002", P, "Login rework", Some("feat/login"), false),
            worktree("w_00000003", P, "detached", None, false),
            worktree("w_00000004", Q, "other", Some("x"), true),
        ];
        let source = worktree_source(
            &project(P, "zookeepr", None, Some("trunk")),
            &worktrees,
            "/src/zookeepr",
        );
        assert_eq!((source.project.as_str(), source.root.as_str()), (P, "/src/zookeepr"));
        assert_eq!(source.home, "/src/zookeepr");
        assert_eq!(source.base, None, "never assumed before the core answers");
        let names: Vec<&str> = source.branches.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["main", "feat/login"]);
        assert_eq!(
            source.branches[1].checkout,
            Some(Checkout {
                worktree: "w_00000002".into(),
                alias: Some("Login rework".into()),
                path: Some("/src/Login rework".into())
            })
        );
        assert_eq!(
            source.branches[0].checkout.as_ref().and_then(|c| c.path.as_deref()),
            Some("~")
        );
        assert!(source.branches.iter().all(|b| !b.remote && b.end.is_none()));
        let no_default = worktree_source(&project(P, "zookeepr", None, None), &worktrees, "");
        assert_eq!(
            no_default.branches[0].checkout.as_ref().and_then(|c| c.path.as_deref()),
            Some("/src/zookeepr")
        );
    }
}
