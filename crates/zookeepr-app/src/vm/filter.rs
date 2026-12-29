//! The panel filter (M2.U4; D30b, R4, `layout-c3.html` c3-filter): which PROJECTS rows a query leaves and what
//! each row highlights.
//!
//! A row matches when the query occurs, case-insensitively, in its shown name or branch, or in one of the texts the
//! tree passes as also searchable (a worktree's directory name and branch, a project's own name under its alias;
//! AC-PANEL-10). A matching row is shown with all of its descendants (a project or group match takes its subtree,
//! AC-PANEL-10); a row that only leads to matches is an *ancestor*, drawn muted (AC-PANEL-08). Everything else goes
//! (AC-PANEL-07). The first occurrence in the shown name and in the shown branch is highlighted (R4), as c3-filter
//! draws `Log` in `Login rework` and `log` in `feat/login`.

use std::ops::Range;

use crate::vm::tree::{Row, RowKind};

/// How one shown row draws while filtering.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// Shown only because a descendant matches: name and chevron `muted` (AC-PANEL-08).
    pub ancestor: bool,
    /// The highlighted byte range of the shown name.
    pub name: Option<Range<usize>>,
    /// The highlighted byte range of the shown branch.
    pub branch: Option<Range<usize>>,
}

/// The byte range of the first case-insensitive occurrence of `query` in `text`; `None` for an empty query.
pub fn find(text: &str, query: &str) -> Option<Range<usize>> {
    if query.is_empty() {
        return None;
    }
    let folded: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    text.char_indices().find_map(|(start, _)| {
        let mut want = folded.iter();
        for (at, c) in text[start..].char_indices() {
            if !c.to_lowercase().all(|l| want.next() == Some(&l)) {
                return None;
            }
            if want.as_slice().is_empty() {
                return Some(start..start + at + c.len_utf8());
            }
        }
        None
    })
}

/// The highlights of `row`'s shown name and branch.
fn highlights(row: &Row, query: &str) -> Marks {
    let (name, branch) = match &row.kind {
        RowKind::Folder(folder) => (folder.name.as_str(), None),
        RowKind::Worktree(worktree) => (worktree.name.as_str(), worktree.branch.as_deref()),
    };
    Marks {
        ancestor: false,
        name: find(name, query),
        branch: branch.and_then(|b| find(b, query)),
    }
}

/// The rows `query` leaves, with their marks, in order. `rows` is the whole tree unfolded (each row's descendants
/// follow it at deeper levels); `also` names a row's searchable texts besides the shown ones. An empty query leaves
/// every row unmarked.
pub fn apply(rows: Vec<Row>, also: impl Fn(&Row) -> Vec<String>, query: &str) -> (Vec<Row>, Vec<Marks>) {
    if query.is_empty() {
        let marks = vec![Marks::default(); rows.len()];
        return (rows, marks);
    }
    let hits: Vec<Marks> = rows.iter().map(|row| highlights(row, query)).collect();
    let matched: Vec<bool> = rows
        .iter()
        .zip(&hits)
        .map(|(row, hit)| {
            hit.name.is_some() || hit.branch.is_some() || also(row).iter().any(|t| find(t, query).is_some())
        })
        .collect();
    let levels: Vec<usize> = rows.iter().map(|row| row.level).collect();
    let mut kept = Vec::new();
    let mut marks = Vec::new();
    // The levels of the matching rows the current row descends from.
    let mut matching: Vec<usize> = Vec::new();
    for (at, (row, hit)) in rows.into_iter().zip(hits).enumerate() {
        matching.retain(|level| *level < row.level);
        let inherited = !matching.is_empty();
        if matched[at] {
            matching.push(row.level);
        }
        let leads = levels[at + 1..]
            .iter()
            .zip(&matched[at + 1..])
            .take_while(|(level, _)| **level > row.level)
            .any(|(_, m)| *m);
        if matched[at] || inherited || leads {
            marks.push(Marks {
                ancestor: !matched[at] && !inherited,
                ..hit
            });
            kept.push(row);
        }
    }
    (kept, marks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::tree::{Folder, RowKey, WorktreeRow};

    fn folder(key: &str, level: usize, name: &str) -> Row {
        Row {
            key: RowKey::Project(key.to_owned()),
            level,
            kind: RowKind::Folder(Folder {
                name: name.to_owned(),
                icon: None,
                color: None,
                tooltip: String::new(),
                open: true,
            }),
        }
    }

    fn worktree(key: &str, level: usize, name: &str, branch: Option<&str>) -> Row {
        Row {
            key: RowKey::Worktree(key.to_owned()),
            level,
            kind: RowKind::Worktree(WorktreeRow {
                lines: None,
                name: name.to_owned(),
                style: Default::default(),
                branch: branch.map(str::to_owned),
                counters: String::new(),
                tooltip: String::new(),
            }),
        }
    }

    /// c3-main's tree, unfolded (FIXTURES §2).
    fn c3() -> Vec<Row> {
        vec![
            folder("p_zookeepr", 0, "zookeepr"),
            worktree("w_zk_main", 1, "main", None),
            worktree("w_ui_mockups", 1, "ui-mockups", None),
            worktree("w_fix_pty", 1, "fix-pty", None),
            worktree("w_login", 1, "Login rework", Some("feat/login")),
            folder("g_experiments", 1, "Experiments"),
            worktree("w_pty_spike", 2, "pty-spike", None),
            worktree("w_log_replay", 2, "log-replay", None),
            folder("p_herdr_app", 0, "herdr-app"),
            worktree("w_herdr_main", 1, "main", None),
            worktree("w_scrollback_log", 1, "scrollback-log", None),
            folder("p_dotfiles", 0, "dotfiles"),
            worktree("w_dot_main", 1, "main", None),
        ]
    }

    fn keys(rows: &[Row]) -> Vec<String> {
        rows.iter().map(|r| r.key.ui_key()).collect()
    }

    fn none(_: &Row) -> Vec<String> {
        Vec::new()
    }

    #[test]
    fn find_is_case_insensitive_and_returns_the_first_occurrence() {
        assert_eq!(find("Login rework", "log"), Some(0..3));
        assert_eq!(find("feat/login", "LOG"), Some(5..8));
        assert_eq!(find("log-replay-log", "log"), Some(0..3));
        assert_eq!(find("scrollback-log", "log"), Some(11..14));
        assert_eq!(find("scrollback-log", "logs"), None);
        assert_eq!(find("lo", "log"), None);
        assert_eq!(find("anything", ""), None);
        // A match that fails late restarts at the next character.
        assert_eq!(find("lolog", "log"), Some(2..5));
        // Byte ranges over multi-byte characters.
        assert_eq!(find("Ünïcode-Log", "log"), Some(10..13));
        assert_eq!(find("ÄBC", "äb"), Some(0..3));
    }

    #[test]
    fn ac_panel_07_08_log_leaves_matches_and_muted_ancestors() {
        let (rows, marks) = apply(c3(), none, "log");
        assert_eq!(
            keys(&rows),
            [
                "p_zookeepr",
                "w_login",
                "g_experiments",
                "w_log_replay",
                "p_herdr_app",
                "w_scrollback_log"
            ]
        );
        let ancestors: Vec<bool> = marks.iter().map(|m| m.ancestor).collect();
        assert_eq!(ancestors, [true, false, true, false, true, false]);
        assert_eq!(marks[1].name, Some(0..3), "`Log` in Login rework");
        assert_eq!(marks[1].branch, Some(5..8), "`log` in feat/login");
        assert_eq!(marks[3].name, Some(0..3));
        assert_eq!(marks[5].name, Some(11..14));
        assert_eq!(marks[0].name, None);
    }

    #[test]
    fn ac_panel_10_a_matching_folder_takes_its_whole_subtree() {
        let (rows, marks) = apply(c3(), none, "HERDR");
        assert_eq!(keys(&rows), ["p_herdr_app", "w_herdr_main", "w_scrollback_log"]);
        assert_eq!(marks[0].name, Some(0..5));
        assert!(marks.iter().all(|m| !m.ancestor), "matched, not ancestors");
        let (rows, marks) = apply(c3(), none, "experi");
        assert_eq!(
            keys(&rows),
            ["p_zookeepr", "g_experiments", "w_pty_spike", "w_log_replay"]
        );
        let ancestors: Vec<bool> = marks.iter().map(|m| m.ancestor).collect();
        assert_eq!(ancestors, [true, false, false, false]);
        // The subtree ends at the next row at the folder's level.
        let (rows, _) = apply(c3(), none, "zookeepr");
        assert_eq!(keys(&rows), keys(&c3()[..8]));
    }

    #[test]
    fn hidden_texts_match_without_a_highlight() {
        let also = |row: &Row| match row.key.ui_key().as_str() {
            "w_ui_mockups" => vec!["design/round-3".to_owned()],
            _ => Vec::new(),
        };
        let (rows, marks) = apply(c3(), also, "round");
        assert_eq!(keys(&rows), ["p_zookeepr", "w_ui_mockups"]);
        assert_eq!(marks[1], Marks::default());
    }

    #[test]
    fn ac_panel_12_no_match_leaves_nothing_and_an_empty_query_everything() {
        let (rows, marks) = apply(c3(), none, "zzz");
        assert!(rows.is_empty() && marks.is_empty());
        let (rows, marks) = apply(c3(), none, "");
        assert_eq!(rows, c3());
        assert!(marks.iter().all(|m| *m == Marks::default()));
        assert_eq!(marks.len(), rows.len());
    }

    #[test]
    fn a_match_deeper_than_a_sibling_is_not_inherited_by_the_sibling() {
        // `main` under herdr matches; dotfiles' main matches too, but neither project does.
        let (rows, marks) = apply(c3(), none, "main");
        assert_eq!(
            keys(&rows),
            [
                "p_zookeepr",
                "w_zk_main",
                "p_herdr_app",
                "w_herdr_main",
                "p_dotfiles",
                "w_dot_main"
            ]
        );
        let ancestors: Vec<bool> = marks.iter().map(|m| m.ancestor).collect();
        assert_eq!(ancestors, [true, false, true, false, true, false]);
    }
}
