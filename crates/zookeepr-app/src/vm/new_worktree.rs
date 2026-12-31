//! The new-worktree palette steps (M2.U2; mockups f3-new-worktree, f3-reuse; AC-WT-01–04, AC-WT-06, AC-PAL-03).
//!
//! `New worktree ›` takes a branch name. A name that is not a local branch gets `Create branch <name> from
//! <base>` (second line: the sibling `<repo>.worktrees/<slug>` path it lands in) and `Create branch <name> from…`,
//! which opens `New worktree › <name> › from ›`, the ref list (the base first, then local and remote branches).
//! Below the Create rows the project's local and remote branches are fuzzy-matched; a branch checked out in a
//! worktree reads `Open worktree` and opens it instead of creating one (D33a reuse). No step follows a choice: a
//! created worktree opens one shell tab (user, 2026-12-14; AC-WT-06).

#![allow(
    clippy::single_range_in_vec_init,
    reason = "span lists (mono, muted, matched) often hold one range"
)]

use crate::{
    icons::Icon,
    vm::old_branch,
    vm::palette::{Group, Lead, PaletteItem},
};

/// `copy.open_worktree_end`.
pub const OPEN_WORKTREE: &str = "Open worktree";

const CREATE: &str = "Create branch ";
const FROM: &str = " from ";
const FROM_ELLIPSIS: &str = " from…";

/// The worktree a branch is checked out in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkout {
    pub worktree: String,
    /// The worktree's alias, shown before its path.
    pub alias: Option<String>,
    /// Where it is, shown as the second line; `None` for a worktree the app has not listed yet (made with plain
    /// `git worktree add`): choosing it reuses the checkout through `worktree.create {existing}`, which adds it
    /// (AC-WT-08).
    pub path: Option<String>,
}

/// One local or remote branch of the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// `feat/login`, or `origin/hotfix/login-fix` for a remote one.
    pub name: String,
    pub remote: bool,
    pub checkout: Option<Checkout>,
    /// Counters and age (`↓3  5d`, `2d`) for a branch without a checkout.
    pub end: Option<String>,
    /// How many commits the branch it follows is further, and which that is.
    pub behind: Option<(u32, String)>,
}

/// What the steps are built from: one project of the current environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub project: String,
    /// The main checkout, for the path preview.
    pub root: String,
    /// The environment's home, shown as `~` in the preview.
    pub home: String,
    /// The ref a new branch starts from: `worktree.branches`' base (`origin/main`, or a local default in a
    /// repository without `origin`). `None` until the core answered: no ref is ever assumed, so the Create rows name
    /// no base and do nothing on Enter until then.
    pub base: Option<String>,
    pub branches: Vec<Branch>,
}

/// What the flow asks the host to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// `worktree.create {project, name: branch, branch, from}`: a new branch.
    Create {
        project: String,
        branch: String,
        from: String,
    },
    /// `worktree.create {project, name, existing: branch}`: a local branch without a worktree, or a remote one
    /// (checked out as its tracking branch, AC-WT-09).
    Existing { project: String, branch: String },
    /// The branch is checked out already: make that worktree current.
    Open { worktree: String },
}

/// A chosen row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    Command(Command),
    /// `Create branch <name> from…`: the ref step for this branch.
    From(String),
}

/// `name` as a folder name (PLAN §Create flow): letters, marks, digits, `.`, `_` and `-` stay, the rest become `-`.
/// The daemon's slug also escapes Windows device names; this one only previews the path.
pub fn slug(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect()
}

const MINUTE_MS: u64 = 60_000;
const HOUR_MS: u64 = 60 * MINUTE_MS;
const DAY_MS: u64 = 24 * HOUR_MS;
const WEEK_MS: u64 = 7 * DAY_MS;
const YEAR_MS: u64 = 365 * DAY_MS;

/// A tip's age as the rows show it (`now`, `4m`, `2h`, `5d`, `1w`, `2y`).
pub fn age(now_ms: u64, then_ms: u64) -> String {
    let ago = now_ms.saturating_sub(then_ms);
    match ago {
        _ if ago < MINUTE_MS => "now".to_owned(),
        _ if ago < HOUR_MS => format!("{}m", ago / MINUTE_MS),
        _ if ago < DAY_MS => format!("{}h", ago / HOUR_MS),
        _ if ago < WEEK_MS => format!("{}d", ago / DAY_MS),
        _ if ago < YEAR_MS => format!("{}w", ago / WEEK_MS),
        _ => format!("{}y", ago / YEAR_MS),
    }
}

/// A branch row's end text without a worktree (AC-WT-04): its non-zero counters, then its age (`↓3  5d`, `2d`);
/// `None` when it has neither.
pub fn branch_end(ahead: u32, behind: u32, committed_ms: Option<u64>, now_ms: u64) -> Option<String> {
    let mut parts = Vec::with_capacity(2);
    let counters: Vec<String> = [(ahead, '↑'), (behind, '↓')]
        .into_iter()
        .filter(|&(n, _)| n > 0)
        .map(|(n, arrow)| format!("{arrow}{n}"))
        .collect();
    if !counters.is_empty() {
        parts.push(counters.join(" "));
    }
    if let Some(then) = committed_ms {
        parts.push(age(now_ms, then));
    }
    (!parts.is_empty()).then(|| parts.join("  "))
}

/// `path` as the mockups show it: under the environment's `home` it starts with `~` (`~/src/zookeepr`).
pub fn tilde(path: &str, home: &str) -> String {
    match path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with(['/', '\\'])) => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

/// Where a new worktree for `branch` lands: `<repo-parent>/<repo>.worktrees/<slug>`, in `root`'s separator style.
pub fn preview_path(root: &str, branch: &str) -> String {
    let sep = if root.contains('\\') && !root.contains('/') {
        '\\'
    } else {
        '/'
    };
    let root = root.trim_end_matches(sep);
    let (parent, repo) = root.rsplit_once(sep).unwrap_or(("", root));
    format!("{parent}{sep}{repo}.worktrees{sep}{}", slug(branch))
}

fn branch_item(branch: &Branch, key: &str) -> PaletteItem {
    let group = if branch.remote { Group::Remote } else { Group::Local };
    let item = PaletteItem::new(format!("{key}:{}", branch.name), branch.name.clone())
        .group(group)
        .lead(Lead::Icon(Icon::Branch))
        .mono(vec![0..branch.name.len()]);
    match (&branch.checkout, &branch.end) {
        (
            Some(Checkout {
                path: Some(path),
                alias,
                ..
            }),
            _,
        ) => {
            let text = match alias {
                Some(alias) => format!("{alias} · {path}"),
                None => path.clone(),
            };
            let mono = text.len() - path.len()..text.len();
            item.second(text, vec![mono]).end(OPEN_WORKTREE)
        }
        (Some(Checkout { path: None, .. }), _) => item.end(OPEN_WORKTREE),
        (None, Some(end)) => item.counted_end(end.clone()),
        (None, None) => item,
    }
}

/// The `New worktree ›` rows for `query`: the Create rows unless the name is a local branch, then every branch
/// (the palette ranks and filters them by the query), the local branch the name equals first: a longer name it
/// prefixes scores the same, and ties keep this order (AC-WT-08).
pub fn name_items(source: &Source, query: &str) -> Vec<PaletteItem> {
    let name = query.trim();
    let mut items = Vec::with_capacity(source.branches.len() + 2);
    let exact = source.branches.iter().position(|b| !b.remote && b.name == name);
    if !name.is_empty() && exact.is_none() {
        let at = CREATE.len();
        let named = at..at + name.len();
        let path = tilde(&preview_path(&source.root, name), &source.home);
        let path_len = path.len();
        let (title, mono) = match &source.base {
            Some(base) => {
                let base_at = named.end + FROM.len();
                (
                    format!("{CREATE}{name}{FROM}{base}"),
                    vec![named.clone(), base_at..base_at + base.len()],
                )
            }
            None => (format!("{CREATE}{name}"), vec![named.clone()]),
        };
        items.push(
            PaletteItem::new(format!("create:{name}"), title)
                .group(Group::Choices)
                .lead(Lead::Icon(Icon::Add))
                .mono(mono)
                .second(path, vec![0..path_len])
                .fixed(),
        );
        items.push(
            PaletteItem::new(format!("create_from:{name}"), format!("{CREATE}{name}{FROM_ELLIPSIS}"))
                .group(Group::Choices)
                .lead(Lead::Icon(Icon::Add))
                .mono(vec![named])
                .fixed(),
        );
    }
    let exact_branch = exact.map(|at| &source.branches[at]);
    let others = source.branches.iter().enumerate().filter(|(at, _)| Some(*at) != exact);
    items.extend(
        exact_branch
            .into_iter()
            .chain(others.map(|(_, b)| b))
            .map(|b| branch_item(b, "branch")),
    );
    items
}

/// `item` to start a new branch from `branch`: one that is far behind says so, whatever else stands at the end.
fn old_item(branch: &Branch, item: PaletteItem) -> PaletteItem {
    match &branch.behind {
        Some((count, of)) if *count >= old_branch::FAR => item.counted_end(old_branch::told(*count, of)),
        _ => item,
    }
}

/// The `from ›` rows: the base first (once known), then the other local and remote branches.
pub fn from_items(source: &Source) -> Vec<PaletteItem> {
    let base = source.base.as_ref().map(|base| {
        let item = PaletteItem::new(format!("ref:{base}"), base.clone())
            .group(Group::Choices)
            .lead(Lead::Icon(Icon::Branch))
            .mono(vec![0..base.len()]);
        match source.branches.iter().find(|b| b.name == *base) {
            Some(branch) => old_item(branch, item),
            None => item,
        }
    });
    base.into_iter()
        .chain(
            source
                .branches
                .iter()
                .filter(|b| source.base.as_ref() != Some(&b.name))
                .map(|b| old_item(b, branch_item(b, "ref"))),
        )
        .collect()
}

/// What the row `key` stands for: in the name step (`from` = `None`) a Create, `from…` or branch row; in the ref
/// step of `from` a ref row.
pub fn choose(source: &Source, from: Option<&str>, key: &str) -> Option<Choice> {
    let project = source.project.clone();
    if let Some(branch) = from {
        let reference = key.strip_prefix("ref:")?;
        return Some(Choice::Command(Command::Create {
            project,
            branch: branch.to_owned(),
            from: reference.to_owned(),
        }));
    }
    if let Some(branch) = key.strip_prefix("create:") {
        return Some(Choice::Command(Command::Create {
            project,
            branch: branch.to_owned(),
            from: source.base.clone()?,
        }));
    }
    if let Some(branch) = key.strip_prefix("create_from:") {
        return Some(Choice::From(branch.to_owned()));
    }
    let name = key.strip_prefix("branch:")?;
    let branch = source.branches.iter().find(|b| b.name == name)?;
    Some(Choice::Command(match &branch.checkout {
        Some(Checkout {
            worktree,
            path: Some(_),
            ..
        }) => Command::Open {
            worktree: worktree.clone(),
        },
        // Not checked out, or checked out where the app has not listed it: the core reuses or creates.
        _ => Command::Existing {
            project,
            branch: branch.name.clone(),
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::keymap::PaletteKey;
    use crate::vm::palette::{Line, Mode, Outcome, PENDING_END, Palette, Step};

    /// The f3 project: `zookeepr` with the branches of FIXTURES §4.
    fn source() -> Source {
        Source {
            project: "p_zookeepr".into(),
            root: "/home/u/src/zookeepr".into(),
            home: "/home/u".into(),
            base: Some("origin/main".into()),
            branches: vec![
                Branch {
                    name: "main".into(),
                    remote: false,
                    checkout: Some(Checkout {
                        worktree: "w_main".into(),
                        alias: None,
                        path: Some("~/src/zookeepr".into()),
                    }),
                    end: None,
                    behind: None,
                },
                Branch {
                    name: "fix/login-firefox".into(),
                    remote: false,
                    checkout: Some(Checkout {
                        worktree: "w_login_firefox".into(),
                        alias: None,
                        path: Some("~/src/zookeepr.worktrees/login-firefox".into()),
                    }),
                    end: None,
                    behind: None,
                },
                Branch {
                    name: "feat/login".into(),
                    remote: false,
                    checkout: Some(Checkout {
                        worktree: "w_login".into(),
                        alias: Some("Login rework".into()),
                        path: Some("~/src/zookeepr-login".into()),
                    }),
                    end: None,
                    behind: None,
                },
                Branch {
                    name: "feat/login-sso".into(),
                    remote: false,
                    checkout: None,
                    end: Some("↓3  5d".into()),
                    behind: None,
                },
                Branch {
                    name: "origin/hotfix/login-fix".into(),
                    remote: true,
                    checkout: None,
                    end: Some("2d".into()),
                    behind: None,
                },
                Branch {
                    name: "origin/feat/login-magic-link".into(),
                    remote: true,
                    checkout: None,
                    end: Some("1w".into()),
                    behind: None,
                },
                Branch {
                    name: "origin/main".into(),
                    remote: true,
                    checkout: None,
                    end: None,
                    behind: None,
                },
            ],
        }
    }

    fn open() -> Palette {
        Palette::text(Step::NewWorktree(source()), "")
    }

    fn keys(p: &Palette) -> Vec<String> {
        p.results().iter().map(|r| p.items()[r.index].id.to_string()).collect()
    }

    fn row<'a>(p: &'a Palette, key: &str) -> &'a PaletteItem {
        p.items().iter().find(|i| i.id == key).expect(key)
    }

    #[test]
    fn ac_wt_01_path_and_placeholder() {
        let p = open();
        assert_eq!(p.mode().path().as_deref(), Some("New worktree ›"));
        assert_eq!(p.mode().placeholder(), "Branch name");
        // An empty name lists the branches only.
        assert!(!keys(&p).iter().any(|k| k.starts_with("create")), "{:?}", keys(&p));
        assert_eq!(p.selected_index(), Some(0));
    }

    #[test]
    fn ac_wt_02_create_rows_then_matching_branches() {
        let mut p = open();
        p.set_query("login-fix");
        assert_eq!(
            keys(&p),
            [
                "create:login-fix",
                "create_from:login-fix",
                "branch:fix/login-firefox",
                "branch:origin/hotfix/login-fix",
            ]
        );
        assert!(p.headings(), "Local and Remote branches headings");
        assert_eq!(p.selected_index(), Some(0));
        let create = row(&p, "create:login-fix");
        assert_eq!(create.title, "Create branch login-fix from origin/main");
        assert_eq!(create.mono, [14..23, 29..40]);
        assert_eq!(create.lead, Lead::Icon(Icon::Add));
        assert_eq!(
            create.second,
            Some(Line {
                text: "~/src/zookeepr.worktrees/login-fix".into(),
                mono: vec![0..34]
            })
        );
        assert!(create.fixed && create.end.is_none());
        let from = row(&p, "create_from:login-fix");
        assert_eq!(
            (from.title.as_ref(), from.mono.clone()),
            ("Create branch login-fix from…", vec![14..23])
        );
        assert!(from.second.is_none() && from.fixed);
        // AC-WT-03/AC-WT-04: mono branch rows with the fuzzy highlight, `Open worktree` or the age as end text.
        let local = p.results()[2].clone();
        assert_eq!(local.ranges, [4..12, 16..17], "`login-fi` and `x`");
        let firefox = row(&p, "branch:fix/login-firefox");
        assert_eq!(
            (firefox.group, firefox.lead.clone(), firefox.mono.clone()),
            (Group::Local, Lead::Icon(Icon::Branch), vec![0..17])
        );
        assert_eq!(firefox.end.as_deref(), Some(OPEN_WORKTREE));
        assert_eq!(
            firefox.second,
            Some(Line {
                text: "~/src/zookeepr.worktrees/login-firefox".into(),
                mono: vec![0..38]
            })
        );
        let remote = row(&p, "branch:origin/hotfix/login-fix");
        assert_eq!((remote.group, remote.end.as_deref()), (Group::Remote, Some("2d")));
        assert!(remote.second.is_none());
    }

    #[test]
    fn reuse_lists_no_create_row_and_opens_the_worktree() {
        let mut p = open();
        p.set_query("feat/login");
        assert_eq!(
            keys(&p),
            [
                "branch:feat/login",
                "branch:feat/login-sso",
                "branch:origin/feat/login-magic-link"
            ]
        );
        let login = row(&p, "branch:feat/login");
        assert_eq!(
            login.second,
            Some(Line {
                text: "Login rework · ~/src/zookeepr-login".into(),
                mono: vec![16..36]
            })
        );
        assert_eq!(row(&p, "branch:feat/login-sso").end.as_deref(), Some("↓3  5d"));
        assert_eq!(
            p.handle(PaletteKey::Enter),
            Outcome::Worktree(Command::Open {
                worktree: "w_login".into()
            })
        );
        // A local branch without a worktree, and a remote one, are checked out (AC-WT-09).
        p.handle(PaletteKey::Down);
        assert_eq!(
            p.handle(PaletteKey::Enter),
            Outcome::Worktree(Command::Existing {
                project: "p_zookeepr".into(),
                branch: "feat/login-sso".into()
            })
        );
        p.handle(PaletteKey::Down);
        assert_eq!(
            p.handle(PaletteKey::Enter),
            Outcome::Worktree(Command::Existing {
                project: "p_zookeepr".into(),
                branch: "origin/feat/login-magic-link".into()
            })
        );
        // A remote branch's name does not hide the Create rows.
        p.set_query("origin/main");
        assert_eq!(keys(&p)[0], "create:origin/main");
    }

    /// AC-WT-08 (E2E-08): the checked-out branch the query names leads even when a longer branch it prefixes comes
    /// first in the core's list, and Enter opens its worktree.
    #[test]
    fn the_named_branch_leads_a_longer_one() {
        let mut source = source();
        let at = source
            .branches
            .iter()
            .position(|b| b.name == "feat/login")
            .expect("feat/login");
        let login = source.branches.remove(at);
        source.branches.push(login);
        let mut p = Palette::text(Step::NewWorktree(source), "");
        p.set_query("feat/login");
        assert_eq!(keys(&p)[..2], ["branch:feat/login", "branch:feat/login-sso"]);
        assert_eq!(p.selected().map(|i| i.id.as_ref()), Some("branch:feat/login"));
        assert_eq!(
            p.handle(PaletteKey::Enter),
            Outcome::Worktree(Command::Open {
                worktree: "w_login".into()
            })
        );
        // Without an exact name the core's order stands.
        p.set_query("feat/logi");
        assert_eq!(keys(&p)[0], "create:feat/logi");
        assert_eq!(keys(&p)[2..4], ["branch:feat/login-sso", "branch:feat/login"]);
    }

    #[test]
    fn ac_wt_05_06_create_closes_with_one_command() {
        let mut p = open();
        p.set_query("  login-fix ");
        assert_eq!(
            p.handle(PaletteKey::Enter),
            Outcome::Worktree(Command::Create {
                project: "p_zookeepr".into(),
                branch: "login-fix".into(),
                from: "origin/main".into()
            })
        );
        assert!(p.items().iter().all(|i| !i.id.starts_with("harness:")), "AC-WT-06");
    }

    #[test]
    fn s_new_worktree_from_lists_refs_and_creates() {
        let mut p = open();
        p.set_query("login-fix");
        p.handle(PaletteKey::Down);
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Fill(String::new()));
        assert_eq!(p.mode(), &Mode::Text(Step::From(source(), "login-fix".into())));
        assert_eq!(p.mode().path().as_deref(), Some("New worktree › login-fix › from ›"));
        assert_eq!(p.query(), "");
        let all = keys(&p);
        assert_eq!(all[0], "ref:origin/main", "the base first");
        assert_eq!(all.iter().filter(|k| *k == "ref:origin/main").count(), 1);
        assert_eq!(all.len(), 7);
        assert!(p.headings());
        assert_eq!(p.selected_index(), Some(0));
        p.set_query("sso");
        assert_eq!(keys(&p), ["ref:feat/login-sso"]);
        assert_eq!(
            p.handle(PaletteKey::Enter),
            Outcome::Worktree(Command::Create {
                project: "p_zookeepr".into(),
                branch: "login-fix".into(),
                from: "feat/login-sso".into()
            })
        );
        // Typing in the ref step keeps it the ref step.
        assert!(matches!(p.mode(), Mode::Text(Step::From(..))));
    }

    /// AC-WT-15: a branch that is far behind the one it follows says so where a new one can start from it, checked out or the
    /// base itself; where branches are opened nothing changes.
    #[test]
    fn a_ref_that_is_old_says_how_old() {
        let mut old = source();
        old.branches[0].behind = Some((400, "origin/main".into()));
        old.branches[1].behind = Some((9, "origin/fix/login-firefox".into()));
        old.branches[3].behind = Some((10, "origin/feat/login-sso".into()));
        let end = |items: &[PaletteItem], key: &str| {
            let item = items.iter().find(|item| item.id == key).expect(key);
            item.end.as_deref().map(str::to_owned)
        };
        let from = from_items(&old);
        assert_eq!(end(&from, "ref:main").as_deref(), Some("400 behind origin/main"));
        assert_eq!(end(&from, "ref:fix/login-firefox").as_deref(), Some(OPEN_WORKTREE));
        let sso = end(&from, "ref:feat/login-sso");
        assert_eq!(sso.as_deref(), Some("10 behind origin/feat/login-sso"));
        assert_eq!(
            end(&name_items(&old, ""), "branch:main").as_deref(),
            Some(OPEN_WORKTREE)
        );
        // A repository without a default at `origin` starts from its own main.
        old.base = Some("main".into());
        let from = from_items(&old);
        assert_eq!(from[0].id, "ref:main");
        assert_eq!(end(&from, "ref:main").as_deref(), Some("400 behind origin/main"));
    }

    #[test]
    fn create_waits_for_the_cores_base() {
        let pending = Source { base: None, ..source() };
        let mut p = Palette::text(Step::NewWorktree(pending.clone()), "");
        p.set_query("login-fix");
        let create = row(&p, "create:login-fix");
        assert_eq!(
            (create.title.as_ref(), create.mono.clone()),
            ("Create branch login-fix", vec![14..23])
        );
        assert_eq!(create.end, None);
        // Enter before the base is known is held: the row shows it waits, nothing runs yet.
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
        assert_eq!(p.pending(), Some("create:login-fix"));
        assert_eq!(row(&p, "create:login-fix").end.as_deref(), Some(PENDING_END));
        assert_eq!(p.selected().map(|i| i.id.as_ref()), Some("create:login-fix"));
        // Another project's answer does not release it; this project's does, as that Enter.
        assert_eq!(
            p.set_source(Source {
                project: "p_other".into(),
                ..source()
            }),
            None
        );
        assert_eq!(p.pending(), Some("create:login-fix"));
        assert_eq!(
            p.set_source(source()),
            Some(Outcome::Worktree(Command::Create {
                project: "p_zookeepr".into(),
                branch: "login-fix".into(),
                from: "origin/main".into()
            }))
        );
        assert_eq!(p.pending(), None);
        assert_eq!(row(&p, "create:login-fix").end, None);
        // An answer with nothing held only lists the branches.
        assert_eq!(p.set_source(source()), None);
        // Typing drops a held Create.
        let mut q = Palette::text(Step::NewWorktree(pending.clone()), "");
        q.set_query("a");
        q.handle(PaletteKey::Enter);
        q.set_query("ab");
        assert_eq!(q.pending(), None);
        assert_eq!(q.set_source(source()), None);
        // The ref step lists the branches without a base row; a ref still creates.
        assert_eq!(
            from_items(&pending).first().map(|i| i.id.to_string()).as_deref(),
            Some("ref:main")
        );
        assert_eq!(
            choose(&pending, Some("x"), "ref:main"),
            Some(Choice::Command(Command::Create {
                project: "p_zookeepr".into(),
                branch: "x".into(),
                from: "main".into()
            }))
        );
    }

    #[test]
    fn no_base_shows_the_refusal() {
        let pending = Source { base: None, ..source() };
        // Failure after a held Enter: the refusal shows, nothing runs.
        let mut p = Palette::text(Step::NewWorktree(pending.clone()), "");
        p.set_query("x");
        p.handle(PaletteKey::Enter);
        p.branches_failed("p_other", "nope");
        assert_eq!(
            (p.pending(), p.error()),
            (Some("create:x"), None),
            "another project's failure"
        );
        p.branches_failed("p_zookeepr", "/src/notes is not a git repository");
        assert_eq!(
            (p.pending(), p.error()),
            (None, Some("/src/notes is not a git repository"))
        );
        assert_eq!(row(&p, "create:x").end, None);
        // Failure first: a later Create shows it at once.
        let mut q = Palette::text(Step::NewWorktree(pending), "");
        q.branches_failed("p_zookeepr", "no branches");
        assert_eq!(q.error(), None, "nothing chosen yet");
        q.set_query("y");
        assert_eq!(q.handle(PaletteKey::Enter), Outcome::Stay);
        assert_eq!((q.pending(), q.error()), (None, Some("no branches")));
        // A base arriving later clears it.
        q.set_source(source());
        assert_eq!(
            q.handle(PaletteKey::Enter),
            Outcome::Worktree(Command::Create {
                project: "p_zookeepr".into(),
                branch: "y".into(),
                from: "origin/main".into()
            })
        );
        // Other palettes ignore both.
        let mut other = Palette::open(Mode::Commands, Vec::new());
        other.branches_failed("p_zookeepr", "x");
        assert_eq!(other.set_source(source()), None);
        assert_eq!(other.error(), None);
    }

    #[test]
    fn ac_wt_08_an_unlisted_checkout_opens_through_reuse() {
        let mut s = source();
        s.branches.push(Branch {
            name: "feat/by-hand".into(),
            remote: false,
            checkout: Some(Checkout {
                worktree: "w_unlisted".into(),
                alias: None,
                path: None,
            }),
            end: None,
            behind: None,
        });
        let mut p = Palette::text(Step::NewWorktree(s), "");
        p.set_query("feat/by-hand");
        let by_hand = row(&p, "branch:feat/by-hand");
        assert_eq!(
            (by_hand.end.as_deref(), by_hand.second.clone()),
            (Some(OPEN_WORKTREE), None)
        );
        assert!(
            !keys(&p).iter().any(|k| k.starts_with("create")),
            "a local branch: no Create rows"
        );
        // The app cannot open what it has not listed: the core reuses the checkout and adds it.
        assert_eq!(
            p.handle(PaletteKey::Enter),
            Outcome::Worktree(Command::Existing {
                project: "p_zookeepr".into(),
                branch: "feat/by-hand".into()
            })
        );
    }

    #[test]
    fn choose_rejects_foreign_keys() {
        let s = source();
        assert_eq!(choose(&s, None, "worktree.create"), None);
        assert_eq!(choose(&s, None, "branch:nope"), None);
        assert_eq!(choose(&s, Some("x"), "branch:main"), None);
        assert_eq!(choose(&s, None, "create_from:x"), Some(Choice::From("x".into())));
        let mut p = open();
        p.set_items(vec![PaletteItem::new("other", "other")]);
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
    }

    #[test]
    fn ages_and_end_text() {
        let now = 100 * YEAR_MS;
        assert_eq!(age(now, now), "now");
        assert_eq!(age(now, now + 5), "now", "a future tip");
        assert_eq!(age(now, now - 59 * MINUTE_MS), "59m");
        assert_eq!(age(now, now - HOUR_MS), "1h");
        assert_eq!(age(now, now - 23 * HOUR_MS), "23h");
        assert_eq!(age(now, now - DAY_MS), "1d");
        assert_eq!(age(now, now - 6 * DAY_MS), "6d");
        assert_eq!(age(now, now - WEEK_MS), "1w");
        assert_eq!(age(now, now - 51 * WEEK_MS), "51w");
        assert_eq!(age(now, now - YEAR_MS), "1y");
        assert_eq!(branch_end(0, 3, Some(now - 5 * DAY_MS), now).as_deref(), Some("↓3  5d"));
        assert_eq!(branch_end(2, 1, None, now).as_deref(), Some("↑2 ↓1"));
        assert_eq!(branch_end(0, 0, Some(now - 2 * DAY_MS), now).as_deref(), Some("2d"));
        assert_eq!(branch_end(0, 0, None, now), None);
    }

    #[test]
    fn slug_and_preview_path() {
        assert_eq!(slug("feat/login fix:é.1_a-b"), "feat-login-fix-é.1_a-b");
        assert_eq!(
            preview_path("/home/u/src/zookeepr", "a/b"),
            "/home/u/src/zookeepr.worktrees/a-b"
        );
        assert_eq!(
            preview_path("/home/u/src/zookeepr/", "x"),
            "/home/u/src/zookeepr.worktrees/x"
        );
        assert_eq!(preview_path("C:\\src\\app", "x"), "C:\\src\\app.worktrees\\x");
        assert_eq!(preview_path("app", "x"), "/app.worktrees/x");
    }

    #[test]
    fn tilde_shortens_only_the_home_prefix() {
        assert_eq!(tilde("/home/u/src/app", "/home/u"), "~/src/app");
        assert_eq!(tilde("/home/u", "/home/u"), "~");
        assert_eq!(tilde("/home/user2/x", "/home/u"), "/home/user2/x");
        assert_eq!(tilde("C:\\Users\\u\\src", "C:\\Users\\u"), "~\\src");
        assert_eq!(tilde("/srv/x", "/home/u"), "/srv/x");
        assert_eq!(tilde("/srv/x", ""), "/srv/x");
    }
}
