use super::*;
use crate::vm::agents::{attention, sessions};
use crate::vm::palette::{Mode, Palette, SEARCH_PLACEHOLDER};
use crate::vm::session::tests::{NOW, UB, WIN, project, with_f3, worktree};
use crate::vm::tabs::{Harness, TabStatus};

/// The open search over base-f3 with `query` typed, and its targets.
fn f3(query: &str) -> (Palette, Search) {
    open(with_f3(|envs| Search::new(&sessions(envs), envs, NOW)), query)
}

fn open(mut search: Search, query: &str) -> (Palette, Search) {
    let mut palette = Palette::open(Mode::Search, search.take_items());
    palette.set_query(query);
    (palette, search)
}

fn rows(p: &Palette) -> Vec<&PaletteItem> {
    p.results().iter().map(|r| &p.items()[r.index]).collect()
}

fn titles(p: &Palette) -> Vec<&str> {
    rows(p).iter().map(|i| i.title.as_ref()).collect()
}

fn ids(p: &Palette) -> Vec<&str> {
    rows(p).iter().map(|i| i.id.as_ref()).collect()
}

fn second(item: &PaletteItem) -> &str {
    item.second.as_ref().map_or("", |line| line.text.as_ref())
}

/// AC-PAL-15: before anything is typed, every terminal of every environment and nothing else, as two-line rows (glyph
/// · harness icon · title, then `Env › project › worktree · message`), first one selected.
#[test]
fn ac_pal_15_at_rest_the_open_tabs_of_every_environment() {
    let (p, search) = f3("");
    assert_eq!(p.mode().placeholder(), SEARCH_PLACEHOLDER);
    assert_eq!(p.results().len(), 8);
    assert!(ids(&p).iter().all(|id| id.starts_with("session:")), "{:?}", ids(&p));
    assert_eq!(p.selected_index(), Some(0));
    let first = rows(&p)[0];
    assert_eq!(first.title, "Update PLAN.md");
    assert_eq!(
        first.lead,
        Lead::Found {
            status: Some(TabStatus::Blocked),
            icon: Harness::Claude.icon(),
            style: Default::default(),
        }
    );
    assert_eq!(
        second(first),
        "WSL · Ubuntu › zookeepr › ui-mockups · Allow edit to docs/PLAN.md?"
    );
    assert_eq!(first.end.as_deref(), Some("2m"));
    let find = |title: &str| p.items().iter().find(|i| i.title == title).unwrap();
    assert_eq!(
        second(find("Upgrade to 1.21.4")),
        "Windows › mc-modpack › main · Writing the upgrade plan to NOTES.md"
    );
    // A shell: no glyph, the shell icon, no message; its time is its last activity (AC-COPY-09).
    let shell = find("nvim docs/PLAN.md");
    assert_eq!(
        shell.lead,
        Lead::Found {
            status: None,
            icon: Harness::Shell.icon(),
            style: Default::default(),
        }
    );
    assert_eq!(
        (second(shell), shell.end.as_deref()),
        ("WSL · Ubuntu › zookeepr › main", Some("1d"))
    );
    // A shell without a recorded activity (a daemon that predates the field) has no time.
    assert_eq!(find("cargo watch").end, None);
    // Keys resolve to their environment, project, worktree and tab.
    assert_eq!(first.id, "session:wsl:Ubuntu/t_updateplanmd");
    assert_eq!(
        search.resolve(&first.id),
        Some(&Target {
            env: UB.into(),
            project: Some("p_zk".into()),
            worktree: Some("w_ui".into()),
            tab: Some("t_updateplanmd".into())
        })
    );
    assert_eq!(search.resolve("session:native/t_updateplanmd"), None);
}

/// AC-PAL-16: `plan` lists the tabs whose title holds it as a run, by recency, then the one whose message does; both
/// lines are highlighted.
#[test]
fn ac_pal_16_plan_finds_titles_then_messages_by_recency() {
    let (p, _) = f3("plan");
    assert_eq!(
        titles(&p),
        [
            "Update PLAN.md",
            "Plan split-pane layout",
            "nvim docs/PLAN.md",
            "Upgrade to 1.21.4"
        ]
    );
    let ranked = &p.results()[0];
    assert_eq!(ranked.ranges, vec![7..11]);
    assert_eq!(&second(rows(&p)[0])[ranked.second[0].clone()], "PLAN");
    // A second-line-only match highlights only there.
    let upgrade = &p.results()[3];
    assert!(upgrade.ranges.is_empty());
    assert_eq!(&second(rows(&p)[3])[upgrade.second[0].clone()], "plan");
}

/// AC-PAL-26: the agent message is searched; `token refresh` lists exactly `t_logincodex`.
#[test]
fn ac_pal_26_message_search() {
    let (p, search) = f3("token refresh");
    assert_eq!(p.results().len(), 1);
    let item = rows(&p)[0];
    assert_eq!(search.resolve(&item.id).unwrap().tab.as_deref(), Some("t_logincodex"));
    assert_eq!(&second(item)[p.results()[0].second[0].clone()], "token refresh");
}

/// AC-PAL-27: what a row is called comes before where a tab is, and open tabs before projects and worktrees of an
/// equal match. A harness names its tabs though it is not drawn; projects and worktrees are not found by their place.
#[test]
fn ac_pal_27_named_before_placed_and_tabs_first() {
    // `herdr` names the project (its main worktree is `main`), then finds the tab in it.
    let (p, _) = f3("herdr");
    assert_eq!(ids(&p), ["project:wsl:Ubuntu/p_herdr", "session:wsl:Ubuntu/t_herdromp"]);
    // `LOGIN` names the worktree; its two tabs follow, by recency.
    let (p, _) = f3("LOGIN");
    assert_eq!(titles(&p), ["login", "codex", "cargo watch"]);
    // `c` names tabs (by title or harness) and the project `mc-modpack`; the omp tab holds it only in its message.
    let (p, _) = f3("c");
    let at = |id: &str| ids(&p).iter().position(|x| *x == id).expect(id);
    let project = at("project:native/p_mc");
    assert!(at("session:wsl:Ubuntu/t_zkcodex") < project && at("session:wsl:Ubuntu/t_cargowatch") < project);
    assert!(project < at("session:wsl:Ubuntu/t_herdromp"));
    // The environments' places in the rail's order.
    let (p, _) = f3("main");
    assert_eq!(ids(&p)[..2], ["wt:native/w_mc", "wt:wsl:Ubuntu/w_zkmain"]);
    // A harness's name finds its tabs, unmarked.
    let (p, _) = f3("claude code");
    assert_eq!(titles(&p), ["Update PLAN.md", "Upgrade to 1.21.4"]);
    assert!(p.results().iter().all(|r| r.ranges.is_empty() && r.second.is_empty()));
    let (p, _) = f3("zzz");
    assert!(p.results().is_empty());
}

/// The lists of one environment for the project and worktree rows.
fn places<T>(read: impl FnOnce(&[EnvLists<'_>]) -> T) -> T {
    let mut later = project(WIN, "p_a", "alpha");
    later.project.order = 2;
    let mut aliased = project(WIN, "p_b", "beta");
    aliased.project.alias = Some("Billing".into());
    aliased.project.order = 1;
    let projects = [later, aliased];
    let mut main = worktree(WIN, "w_main", "p_b", "C:/src/beta", true);
    main.branch = Some("trunk".into());
    let mut feature = worktree(WIN, "w_feat", "p_b", "C:/src/beta.wt/pay", false);
    feature.branch = Some("feat/invoices".into());
    let mut hidden = worktree(WIN, "w_gone", "p_b", "C:/src/beta.wt/gone", false);
    hidden.hidden = true;
    let other = worktree(WIN, "w_alpha", "p_a", "C:/src/alpha", true);
    read(&[EnvLists {
        id: WIN,
        label: "Windows",
        stale: true,
        known_ms: 0,
        projects: &projects,
        worktrees: &[main, feature, hidden, other],
        terminals: &[],
    }])
}

fn find(query: &str) -> (Palette, Search) {
    open(places(|envs| Search::new(&[], envs, NOW)), query)
}

/// AC-PAL-19: a project is found by its name or alias, a worktree by its name or branch; the rows say what they are and
/// where, and go to that project or worktree. A worktree removed from the list has no row.
#[test]
fn ac_pal_19_projects_and_worktrees_by_name_alias_and_branch() {
    let (p, _) = find("");
    assert!(p.results().is_empty(), "nothing typed, no tab open");
    let (p, search) = find("bill");
    let row = rows(&p)[0];
    assert_eq!(
        (row.title.as_ref(), second(row), row.end.as_deref()),
        ("Billing", "Windows", Some("Project"))
    );
    assert_eq!(
        row.lead,
        Lead::Found {
            status: None,
            icon: Icon::Folder,
            style: Default::default(),
        }
    );
    assert_eq!(p.results()[0].ranges, vec![0..4]);
    let to_project = Target {
        env: WIN.into(),
        project: Some("p_b".into()),
        worktree: None,
        tab: None,
    };
    assert_eq!(search.resolve(&row.id), Some(&to_project));
    // The name under the alias finds it too, unmarked; its worktrees do not follow the project's name.
    let (p, _) = find("beta");
    assert_eq!(ids(&p), ["project:native/p_b"]);
    assert!(p.results()[0].ranges.is_empty());

    let (p, search) = find("invoices");
    let row = rows(&p)[0];
    assert_eq!(
        (
            row.title.as_ref(),
            row.detail.as_deref(),
            second(row),
            row.end.as_deref()
        ),
        ("pay", Some("feat/invoices"), "Windows › Billing", Some("Worktree"))
    );
    assert_eq!(
        row.lead,
        Lead::Found {
            status: None,
            icon: Icon::Branch,
            style: Default::default(),
        }
    );
    assert_eq!(p.results()[0].detail, vec![5..13]);
    assert_eq!(
        search.resolve(&row.id),
        Some(&Target {
            worktree: Some("w_feat".into()),
            ..to_project
        })
    );
    // The main checkout is called by its branch, which is not repeated behind it.
    let (p, _) = find("trunk");
    assert_eq!((titles(&p), rows(&p)[0].detail.as_deref()), (vec!["trunk"], None));
    assert!(find("gone").0.results().is_empty(), "removed from the list");
    // Projects in the user's order, each followed by its worktrees.
    let (p, _) = find("a");
    assert_eq!(
        ids(&p),
        [
            "project:native/p_b",
            "wt:native/w_feat",
            "project:native/p_a",
            "wt:native/w_alpha"
        ]
    );
}

/// A folder project's only worktree is the project: one row, unless the user named the worktree.
#[test]
fn a_folder_project_has_one_row() {
    let ids_of = |alias: Option<&str>| {
        let mut folder = project(WIN, "p_n", "notes");
        folder.project.kind = ProjectKind::Folder;
        let mut only = worktree(WIN, "w_n", "p_n", "C:/notes", true);
        only.branch = None;
        only.alias = alias.map(str::to_owned);
        let envs = [EnvLists {
            id: WIN,
            label: "Windows",
            stale: false,
            known_ms: 0,
            projects: &[folder],
            worktrees: &[only],
            terminals: &[],
        }];
        let (p, _) = open(Search::new(&[], &envs, NOW), "notes");
        ids(&p).iter().map(|id| (*id).to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(ids_of(None), ["project:native/p_n"]);
    assert_eq!(ids_of(Some("notes")), ["project:native/p_n", "wt:native/w_n"]);
}

/// AC-PANEL-21: the Attention `+N` entry opens the search on the items the strip does not show, in the strip's order;
/// typing searches everything.
#[test]
fn ac_panel_21_the_search_starts_with_the_rest_of_attention() {
    let (at_rest, typed) = with_f3(|envs| {
        let all = sessions(envs);
        let rest: Vec<_> = attention(&all).into_iter().skip(1).collect();
        let search = || Search::new(&all, envs, NOW).starting_with(&rest);
        (open(search(), "").0, open(search(), "plan").0)
    });
    assert_eq!(ids(&at_rest), ["session:wsl:Ubuntu/t_zkcodex"]);
    assert_eq!(typed.results().len(), 4);
}

/// AC-COPY-14: the placeholder and the rows' end words are the spec's; the placeholder is short, with no chord.
#[test]
fn ac_copy_14_search_copy() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table =
        toml::from_str(&std::fs::read_to_string(path).expect("read ui-spec.toml")).expect("parse ui-spec.toml");
    for (ours, key) in [
        (SEARCH_PLACEHOLDER, "search_placeholder"),
        (PROJECT_END, "search_end_project"),
        (WORKTREE_END, "search_end_worktree"),
    ] {
        assert_eq!(Some(ours), spec["copy"][key].as_str(), "copy.{key}");
    }
    let max = spec["limits"]["placeholder_max_chars"]
        .as_integer()
        .expect("limits.placeholder_max_chars");
    assert!(SEARCH_PLACEHOLDER.chars().count() as i64 <= max);
    assert!(!SEARCH_PLACEHOLDER.contains("Ctrl"));
}
