//! Agent status display (M3.U3, M3.U4, M3.U10; D27, D30a, D39; PLAN §Agents, §Theme tokens).
//!
//! What a tab, a tree row, a rail button or a list row shows for an agent, decided from the daemon's `status`
//! records; `ui/*` paints it. No `gpui` import.
//!
//! - Display state (AC-STAT-09): the daemon's `state` maps one to one, except that an unseen error (`blocked`
//!   with `error`) is drawn with the error glyph while it counts as blocked; a resuming terminal shows resuming;
//!   no record shows no glyph.
//! - Roll-ups (AC-TREE-20): a worktree row shows the most urgent state of its tabs by `status.rollup_priority`.
//! - Counts (AC-RAIL-07, AC-TREE-21): the blocked display state, unseen errors included.
//! - Messages (AC-PANEL-23): bidi controls and invisible characters removed, one line, at most
//!   [`MSG_MAX_BYTES`] bytes ending in `…` when cut.
//! - Spinner (AC-STAT-05/07, AC-PERF-02/03/04, DECISIONS 2026-12-17): the working glyph turns smoothly, one turn
//!   every [`SPINNER_PERIOD_MS`], presented at most [`SPINNER_FPS`] times a second by the window itself (no app
//!   timer, no redraw); it turns while the window is shown and motion is allowed ([`spinner_turns`]), focused or
//!   not, and is static at [`SPINNER_STATIC_DEG`] otherwise.

use std::collections::BTreeMap;

use zookeepr_proto::model::{Shown, StatusView, Worktree};
use zookeepr_proto::text::{hidden, joiner};

use crate::vm::rail::Tooltip;
use crate::vm::tabs::{Harness, TabStatus};

/// `motion.spinner_period_ms`: one full turn.
pub const SPINNER_PERIOD_MS: u64 = 1000;
/// `motion.spinner_fps`: the most frames a second the window presents while only the spinner moves.
pub const SPINNER_FPS: u32 = 60;
/// `motion.spinner_static_deg`: the working glyph while it does not turn (reduced motion, hidden window).
pub const SPINNER_STATIC_DEG: f32 = 0.0;
/// `limits.status_msg_max_bytes`.
pub const MSG_MAX_BYTES: usize = 2048;
const ELLIPSIS: char = '…';

/// `status.rollup_priority`, most urgent first.
pub const ROLLUP_PRIORITY: [TabStatus; 6] = [
    TabStatus::Blocked,
    TabStatus::Error,
    TabStatus::Done,
    TabStatus::Working,
    TabStatus::Resuming,
    TabStatus::Idle,
];

/// The glyph a terminal shows: `None` without a status record (a shell, an agent that never reported).
pub fn shown(view: Option<&StatusView>, resuming: bool) -> Option<TabStatus> {
    if resuming {
        return Some(TabStatus::Resuming);
    }
    let view = view?;
    Some(match view.state? {
        Shown::Working => TabStatus::Working,
        Shown::Blocked if view.error => TabStatus::Error,
        Shown::Blocked => TabStatus::Blocked,
        Shown::Done => TabStatus::Done,
        Shown::Idle => TabStatus::Idle,
        Shown::Unknown => return None,
    })
}

/// The status a close of a tab or worktree is decided by: a state this build does not know (a newer core's) counts
/// as working, so it is asked about before anything stops it; else what the tab shows.
pub fn close_status(view: Option<&StatusView>, resuming: bool) -> Option<TabStatus> {
    if view.is_some_and(|v| v.state == Some(Shown::Unknown)) {
        return Some(TabStatus::Working);
    }
    shown(view, resuming)
}

/// Whether status `view` still holds what a program reported (a word, `app` or `msg`). A shell tab whose agent is
/// gone, or a terminal resumed as a fresh program, keeps a record with none of them (Agent decisions 2026-12-20):
/// it lists as the shell it is.
pub fn reported(view: &StatusView) -> bool {
    let status = &view.status;
    status.word.is_some() || status.app.is_some() || status.msg.is_some()
}

/// The harness of a terminal: the key its record carries (`harness`: an agent, or a shell tab's hand-typed one),
/// else the key of the program its status reports (`reported`: `status.harness`, the core's reading of its OSC 7501
/// `app`); `None` for a shell or another program.
pub fn harness_of(harness: Option<&str>, reported: Option<&str>) -> Option<Harness> {
    harness.or(reported).map(Harness::of_key)
}

/// Whether `status` is in the blocked display state (an unseen error is, D39).
pub fn counts_blocked(status: TabStatus) -> bool {
    matches!(status, TabStatus::Blocked | TabStatus::Error)
}

/// Blocked agents among `statuses` (rail badge, collapsed project count, window title).
pub fn blocked_count(statuses: impl IntoIterator<Item = Option<TabStatus>>) -> u32 {
    statuses
        .into_iter()
        .flatten()
        .filter(|s| counts_blocked(*s))
        .count()
        .try_into()
        .unwrap_or(u32::MAX)
}

/// Done agents whose result is not seen yet among `statuses` (the rail's done dot, AC-RAIL-07).
pub fn done_count(statuses: impl IntoIterator<Item = Option<TabStatus>>) -> u32 {
    statuses
        .into_iter()
        .flatten()
        .filter(|s| *s == TabStatus::Done)
        .count()
        .try_into()
        .unwrap_or(u32::MAX)
}

/// An environment's rail badge or done dot count (AC-RAIL-07): its `blocked` (or done) agents while `connected`; a
/// disconnected or stopped environment's cached agents are of unknown state, so it shows neither (DECISIONS
/// 2026-12-16).
pub fn badge_count(connected: bool, blocked: u32) -> u32 {
    if connected { blocked } else { 0 }
}

/// The window title's count (AC-TRAY-23, AC-NOTIF-10): the sum of the environments' badge counts, each given as
/// `(connected, blocked)`; a disconnected environment's cached agents are old news.
pub fn title_count(envs: impl IntoIterator<Item = (bool, u32)>) -> u32 {
    envs.into_iter().fold(0, |sum, (connected, blocked)| {
        sum.saturating_add(badge_count(connected, blocked))
    })
}

fn urgency(status: TabStatus) -> usize {
    ROLLUP_PRIORITY
        .iter()
        .position(|s| *s == status)
        .unwrap_or(ROLLUP_PRIORITY.len())
}

/// The tree's status marks (M3.U3): each worktree row's roll-up glyph (with the message of the tab it comes from)
/// and what waits in each project and group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeStatus {
    /// Worktree id → the most urgent state of its tabs (AC-TREE-20) and that tab's message.
    glyphs: BTreeMap<String, (TabStatus, Option<String>)>,
    /// Project id, or `<project id>/<group>` as `RowKey::ui_key` has it → what asks for the user in its worktrees.
    folded: BTreeMap<String, Inside>,
}

/// What a folded project or group holds for the user (AC-TREE-21, AC-TREE-25).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Inside {
    /// Blocked agents, unseen errors included.
    pub blocked: u32,
    /// Finished ones whose result was not looked at.
    pub done: u32,
}

/// One tab as the tree counts it: the worktree path it belongs to (`vm::projects::tab_worktree`), its glyph and
/// its message.
pub type TreeTab<'a> = (&'a str, Option<TabStatus>, Option<&'a str>);

impl TreeStatus {
    /// From the environment's worktrees and its tabs. Tabs outside every worktree count nowhere; among equally
    /// urgent tabs the first gives the message.
    pub fn new<'a>(worktrees: &[Worktree], tabs: impl IntoIterator<Item = TreeTab<'a>>) -> Self {
        let mut per: BTreeMap<&str, Vec<(TabStatus, Option<&str>)>> = BTreeMap::new();
        for (path, status, msg) in tabs {
            if let Some(status) = status {
                per.entry(path).or_default().push((status, msg));
            }
        }
        let mut out = TreeStatus::default();
        for w in worktrees {
            let Some(tabs) = per.get(w.path.as_str()) else { continue };
            if let Some((glyph, msg)) = tabs.iter().min_by_key(|(s, _)| urgency(*s)) {
                out.glyphs
                    .insert(w.id.as_str().to_owned(), (*glyph, msg.map(str::to_owned)));
            }
            let of = |count: fn(&mut dyn Iterator<Item = Option<TabStatus>>) -> u32| {
                count(&mut tabs.iter().map(|(s, _)| Some(*s)))
            };
            let inside = Inside {
                blocked: of(|tabs| blocked_count(tabs)),
                done: of(|tabs| done_count(tabs)),
            };
            if inside == Inside::default() {
                continue;
            }
            let project = w.project.as_str().to_owned();
            let group = w.group.as_ref().map(|group| format!("{project}/{group}"));
            for key in group.into_iter().chain([project]) {
                let sum = out.folded.entry(key).or_default();
                sum.blocked += inside.blocked;
                sum.done += inside.done;
            }
        }
        out
    }

    /// A worktree row's glyph; `None` for a worktree without an agent (D27).
    pub fn glyph(&self, worktree: &str) -> Option<TabStatus> {
        self.glyphs.get(worktree).map(|(s, _)| *s)
    }

    /// A worktree glyph's tooltip (AC-STAT-16).
    pub fn tooltip(&self, worktree: &str) -> Option<Tooltip> {
        self.glyphs.get(worktree).map(|(s, msg)| tooltip(*s, msg.as_deref()))
    }

    /// What waits inside the project or group with the row key `key`.
    pub fn inside(&self, key: &str) -> Inside {
        self.folded.get(key).copied().unwrap_or_default()
    }
}

/// The state name of a glyph's tooltip and accessible name (AC-STAT-16, AC-A11Y-07).
pub const fn name(status: TabStatus) -> &'static str {
    match status {
        TabStatus::Working => "Working",
        TabStatus::Blocked => "Waits for you",
        TabStatus::Done => "Done",
        TabStatus::Idle => "Idle",
        TabStatus::Error => "Error",
        TabStatus::Resuming => "Resuming",
    }
}

/// A status glyph's tooltip: the state name, then the sanitized message as the muted line (AC-STAT-16).
pub fn tooltip(status: TabStatus, msg: Option<&str>) -> Tooltip {
    Tooltip {
        title: name(status).to_owned(),
        note: msg.map(sanitize_msg).filter(|m| !m.is_empty()),
    }
}

/// One displayable line: hidden characters removed, other controls (line breaks, tabs) as spaces, trimmed, cut
/// to at most [`MSG_MAX_BYTES`] bytes with a closing `…` (AC-PANEL-23).
pub fn sanitize_msg(msg: &str) -> String {
    let line: String = msg
        .chars()
        .filter(|c| !(hidden(*c) || joiner(*c)))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = line.trim();
    if line.len() <= MSG_MAX_BYTES {
        return line.to_owned();
    }
    let budget = MSG_MAX_BYTES - ELLIPSIS.len_utf8();
    let mut end = budget;
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = line[..end].trim_end().to_owned();
    out.push(ELLIPSIS);
    out
}

/// Whether motion is reduced: the OS setting or `ui.reduce_motion` (`motion.reduce_motion_sources`).
pub const fn reduce_motion(os: bool, config: bool) -> bool {
    os || config
}

/// Whether working glyphs turn (AC-STAT-05/07, AC-PERF-02/04): while the window is `shown` (not minimized, hidden or
/// closed to the tray) and motion is not `reduced`, whether or not it has focus. A turning glyph costs frames only
/// while it is painted, so no working glyph on screen means no frames.
pub const fn spinner_turns(shown: bool, reduced: bool) -> bool {
    shown && !reduced
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::model::AgentStatus;

    use super::*;

    fn view(state: Option<Shown>, error: bool) -> StatusView {
        StatusView {
            status: AgentStatus::default(),
            state,
            error,
            seen: false,
        }
    }

    #[test]
    fn ac_stat_09_display_state_mapping() {
        let cases = [
            (Some(Shown::Working), false, Some(TabStatus::Working)),
            (Some(Shown::Blocked), false, Some(TabStatus::Blocked)),
            (Some(Shown::Blocked), true, Some(TabStatus::Error)),
            (Some(Shown::Done), false, Some(TabStatus::Done)),
            (Some(Shown::Idle), false, Some(TabStatus::Idle)),
            // A seen error is idle at the daemon; the flag alone never makes a glyph.
            (Some(Shown::Idle), true, Some(TabStatus::Idle)),
            (None, false, None),
        ];
        for (state, error, want) in cases {
            assert_eq!(shown(Some(&view(state, error)), false), want, "{state:?} {error}");
        }
        assert_eq!(shown(None, false), None, "no record: no glyph");
        assert_eq!(shown(None, true), Some(TabStatus::Resuming));
        assert_eq!(
            shown(Some(&view(Some(Shown::Working), false)), true),
            Some(TabStatus::Resuming)
        );
    }

    /// A newer core's state shows no glyph, yet closing asks as for a working agent.
    #[test]
    fn an_unknown_state_counts_as_working_for_a_close() {
        let unknown = view(Some(Shown::Unknown), false);
        assert_eq!(shown(Some(&unknown), false), None);
        assert_eq!(close_status(Some(&unknown), false), Some(TabStatus::Working));
        assert_eq!(close_status(Some(&unknown), true), Some(TabStatus::Working));
        assert_eq!(
            close_status(Some(&view(Some(Shown::Idle), false)), false),
            Some(TabStatus::Idle)
        );
        assert_eq!(close_status(None, false), None);
    }

    /// The record's key, else the key the core read from the status; one the app does not know is still a harness.
    #[test]
    fn harness_from_the_record_then_the_status() {
        assert_eq!(harness_of(Some("codex"), Some("claude")), Some(Harness::Codex));
        assert_eq!(harness_of(Some("shell"), None), Some(Harness::Shell));
        assert_eq!(harness_of(None, Some("claude")), Some(Harness::Claude));
        assert_eq!(harness_of(None, Some("omp")), Some(Harness::Omp));
        assert_eq!(harness_of(Some("hermes"), Some("pi")), Some(Harness::Other("hermes")));
        assert_eq!(harness_of(None, None), None);
    }

    /// AC-NOTIF-10: only connected environments count toward the window title.
    #[test]
    fn title_count_blocked_connected_envs() {
        assert_eq!(title_count([]), 0);
        assert_eq!(title_count([(true, 2), (true, 1)]), 3);
        assert_eq!(
            title_count([(true, 2), (false, 5)]),
            2,
            "a disconnected environment is not counted"
        );
        assert_eq!(title_count([(false, 4)]), 0);
        assert_eq!(title_count([(true, u32::MAX), (true, 1)]), u32::MAX);
    }

    /// AC-RAIL-07, DECISIONS 2026-12-16: a disconnected environment shows no badge, so the title is the badges' sum.
    #[test]
    fn badge_only_while_connected_and_the_title_is_their_sum() {
        assert_eq!(badge_count(true, 3), 3);
        assert_eq!(badge_count(true, 0), 0);
        assert_eq!(
            badge_count(false, 3),
            0,
            "a disconnected environment's cache is not counted"
        );
        let envs = [(true, 2), (false, 5), (true, 1)];
        let badges: u32 = envs.iter().map(|&(c, n)| badge_count(c, n)).sum();
        assert_eq!(title_count(envs), badges);
    }

    /// The rail's done dot counts results not seen yet, and only while connected (DECISIONS 2026-12-18).
    #[test]
    fn ac_rail_07_done_count_is_unseen_results_while_connected() {
        use TabStatus::*;
        let all = [
            Some(Done),
            Some(Blocked),
            Some(Error),
            Some(Working),
            Some(Idle),
            Some(Resuming),
            None,
            Some(Done),
        ];
        assert_eq!(done_count(all), 2);
        assert_eq!(done_count([]), 0);
        assert_eq!(badge_count(true, done_count(all)), 2);
        assert_eq!(badge_count(false, done_count(all)), 0);
    }

    #[test]
    fn ac_rail_07_blocked_count_includes_unseen_errors() {
        use TabStatus::*;
        assert!(counts_blocked(Blocked) && counts_blocked(Error));
        for s in [Working, Done, Idle, Resuming] {
            assert!(!counts_blocked(s), "{s:?}");
        }
        let all = [
            Some(Blocked),
            Some(Error),
            None,
            Some(Working),
            Some(Done),
            Some(Idle),
            Some(Resuming),
        ];
        assert_eq!(blocked_count(all), 2);
        assert_eq!(blocked_count([None, Some(Idle)]), 0);
    }

    #[test]
    fn ac_tree_20_rollup_takes_the_most_urgent_state() {
        use TabStatus::*;
        let rollup = |tabs: &[Option<TabStatus>]| {
            let tabs = tabs.iter().map(|status| ("/w", *status, None));
            TreeStatus::new(&[worktree("w_a", "p_1", "/w")], tabs).glyph("w_a")
        };
        assert_eq!(rollup(&[None, None]), None, "no agent: no glyph");
        // Each state beats every one after it in `status.rollup_priority`.
        for (i, a) in ROLLUP_PRIORITY.iter().enumerate() {
            for b in &ROLLUP_PRIORITY[i + 1..] {
                assert_eq!(rollup(&[Some(*b), None, Some(*a)]), Some(*a), "{a:?} over {b:?}");
                assert_eq!(rollup(&[Some(*a), Some(*b)]), Some(*a), "{a:?} over {b:?}");
            }
        }
        assert_eq!(rollup(&[Some(Idle)]), Some(Idle));
    }

    fn worktree(id: &str, project: &str, path: &str) -> Worktree {
        serde_json::from_value(serde_json::json!({
            "id": id, "project": project, "env": "native", "name": id, "path": path, "main": false, "order": 0,
        }))
        .expect("worktree")
    }

    #[test]
    fn ac_tree_21_tree_glyphs_and_project_counts() {
        use TabStatus::*;
        let worktrees = [
            worktree("w_a", "p_1", "/p1/a"),
            worktree("w_b", "p_1", "/p1/b"),
            worktree("w_c", "p_2", "/p2/c"),
            worktree("w_d", "p_2", "/p2/d"),
        ];
        let tabs = [
            ("/p1/a", Some(Working), Some("busy")),
            ("/p1/a", Some(Blocked), Some("Allow edit?")),
            ("/p1/a", Some(Blocked), Some("second")),
            ("/p1/b", Some(Error), None),
            ("/p1/b", None, Some("shell")),
            ("/p2/c", Some(Idle), None),
            ("/p2/c", None, None),
            ("/elsewhere", Some(Blocked), None),
        ];
        let t = TreeStatus::new(&worktrees, tabs);
        assert_eq!(t.glyph("w_a"), Some(Blocked));
        assert_eq!(t.glyph("w_b"), Some(Error));
        assert_eq!(t.glyph("w_c"), Some(Idle));
        assert_eq!(t.glyph("w_d"), None, "no tabs: no glyph");
        let tip = t.tooltip("w_a").expect("tooltip");
        assert_eq!(
            (tip.title.as_str(), tip.note.as_deref()),
            ("Waits for you", Some("Allow edit?"))
        );
        assert_eq!(t.tooltip("w_b").map(|t| t.note), Some(None));
        assert_eq!(t.tooltip("w_d"), None);
        assert_eq!(t.inside("p_1"), Inside { blocked: 3, done: 0 });
        assert_eq!(t.inside("p_2"), Inside::default(), "no blocked agent: no count");
        assert_eq!(t.inside("p_x"), Inside::default());
        let t = TreeStatus::new(
            &worktrees,
            [("/p2/d", Some(Working), None), ("/p2/d", Some(Idle), None)],
        );
        assert_eq!(t.glyph("w_d"), Some(Working));
        assert_eq!(
            TreeStatus::new(&worktrees, [("/p2/d", None, None)]),
            TreeStatus::default()
        );
        assert_eq!(TreeStatus::new(&worktrees, []), TreeStatus::default());
    }

    /// AC-TREE-25: a folded project tells of everything in it, a folded group of its own worktrees alone; a result that was
    /// looked at is idle and counts no more.
    #[test]
    fn a_folded_row_knows_what_waits_inside() {
        use TabStatus::*;
        let grouped = |id: &str, group: &str| Worktree {
            group: Some(group.to_owned()),
            ..worktree(id, "p_1", &format!("/p1/{id}"))
        };
        let worktrees = [
            worktree("w_a", "p_1", "/p1/w_a"),
            grouped("w_b", "tests"),
            grouped("w_c", "old"),
        ];
        let t = TreeStatus::new(
            &worktrees,
            [
                ("/p1/w_a", Some(Done), None),
                ("/p1/w_b", Some(Done), None),
                ("/p1/w_b", Some(Blocked), None),
                ("/p1/w_c", Some(Idle), None),
                ("/p1/w_c", Some(Working), None),
            ],
        );
        assert_eq!(t.inside("p_1"), Inside { blocked: 1, done: 2 });
        assert_eq!(t.inside("p_1/tests"), Inside { blocked: 1, done: 1 });
        assert_eq!(t.inside("p_1/old"), Inside::default());
    }

    #[test]
    fn rollup_priority_matches_the_spec() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let text = std::fs::read_to_string(&path).expect("read ui-spec.toml");
        let spec: toml::Table = toml::from_str(&text).expect("parse ui-spec.toml");
        let order: Vec<&str> = spec["status"]["rollup_priority"]
            .as_array()
            .expect("rollup_priority")
            .iter()
            .filter_map(toml::Value::as_str)
            .collect();
        let ours = ROLLUP_PRIORITY.map(|s| format!("{s:?}").to_lowercase());
        assert_eq!(ours[..], order[..]);
        let motion = &spec["motion"];
        let int = |k: &str| motion[k].as_integer().expect(k);
        assert_eq!(SPINNER_PERIOD_MS, int("spinner_period_ms") as u64);
        assert_eq!(i64::from(SPINNER_FPS), int("spinner_fps"));
        assert!(i64::from(SPINNER_FPS) <= int("max_animation_fps"));
        assert_eq!(SPINNER_STATIC_DEG, int("spinner_static_deg") as f32);
        assert_eq!(
            MSG_MAX_BYTES,
            spec["limits"]["status_msg_max_bytes"].as_integer().expect("max") as usize
        );
    }

    #[test]
    fn ac_stat_16_tooltip_names_the_state_then_the_message() {
        let t = tooltip(TabStatus::Blocked, Some("Allow edit to docs/PLAN.md?"));
        assert_eq!(t.title, "Waits for you");
        assert_eq!(t.note.as_deref(), Some("Allow edit to docs/PLAN.md?"));
        assert_eq!(tooltip(TabStatus::Working, None).note, None);
        assert_eq!(
            tooltip(TabStatus::Idle, Some("\u{200B} ")).note,
            None,
            "nothing left to show"
        );
        let names: Vec<&str> = [
            TabStatus::Working,
            TabStatus::Blocked,
            TabStatus::Done,
            TabStatus::Idle,
            TabStatus::Error,
            TabStatus::Resuming,
        ]
        .map(name)
        .to_vec();
        assert_eq!(names, ["Working", "Waits for you", "Done", "Idle", "Error", "Resuming"]);
    }

    #[test]
    fn ac_panel_23_messages_lose_bidi_and_invisible_characters() {
        let hidden_chars = [
            '\u{00AD}', '\u{061C}', '\u{180E}', '\u{200B}', '\u{200C}', '\u{200D}', '\u{200E}', '\u{200F}', '\u{202A}',
            '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{2060}', '\u{2064}', '\u{2066}', '\u{2069}', '\u{FEFF}',
        ];
        for c in hidden_chars {
            assert_eq!(sanitize_msg(&format!("a{c}b")), "ab", "U+{:04X}", c as u32);
        }
        // Neighbours of the ranges stay.
        for c in ['\u{00AC}', '\u{2010}', '\u{2029}', '\u{2070}', '\u{FEFE}', 'é'] {
            assert_eq!(sanitize_msg(&format!("a{c}b")), format!("a{c}b"), "U+{:04X}", c as u32);
        }
        assert_eq!(sanitize_msg("  one\nline\ttwo \r"), "one line two");
        assert_eq!(
            sanitize_msg("Run cargo test -p zookeepr-app?"),
            "Run cargo test -p zookeepr-app?"
        );
    }

    #[test]
    fn ac_panel_23_long_messages_are_cut_with_an_ellipsis() {
        let exact = "x".repeat(MSG_MAX_BYTES);
        assert_eq!(sanitize_msg(&exact), exact, "at the limit: untouched");
        let long = format!("Run cargo test -p zookeepr-app?\u{202E}\u{200B}{}", "y".repeat(2100));
        let out = sanitize_msg(&long);
        assert!(out.len() <= MSG_MAX_BYTES, "{}", out.len());
        assert_eq!(out.len(), MSG_MAX_BYTES);
        assert!(out.starts_with("Run cargo test -p zookeepr-app?y"));
        assert!(out.ends_with('…'));
        // A cut inside a multi-byte character backs off to its start.
        let wide = "é".repeat(MSG_MAX_BYTES);
        let out = sanitize_msg(&wide);
        assert!(out.len() <= MSG_MAX_BYTES && out.ends_with('…'));
        assert_eq!(out.chars().filter(|c| *c == 'é').count(), (MSG_MAX_BYTES - 3) / 2);
        // Trailing space before the cut is dropped.
        let spaced = format!("{} {}", "a".repeat(MSG_MAX_BYTES - 4), "b".repeat(10));
        assert_eq!(sanitize_msg(&spaced), format!("{}…", "a".repeat(MSG_MAX_BYTES - 4)));
    }

    /// AC-STAT-10: a result is seen once its tab is visible in the focused window. The app names that tab and the
    /// window's focus in `app.view`; the daemon then publishes the result as idle, which is what the glyph shows.
    #[test]
    fn ac_stat_10_a_result_turns_idle_once_its_tab_is_visible_in_the_focused_window() {
        use crate::vm::conn_state::{ViewInput, view_for};

        let input = ViewInput {
            shown: true,
            focused: true,
            selected_env: "wsl:Ubuntu",
            selected_project: Some("p_1"),
            selected_worktree: None,
            visible_terminal: Some("t_done"),
        };
        let seen_by = |input: &ViewInput<'_>| {
            let view = view_for("wsl:Ubuntu", input);
            view.visible && view.focused && view.visible_terminal.as_deref() == Some("t_done")
        };
        assert!(
            seen_by(&input),
            "tab visible in the focused window: sent through app.view"
        );
        assert!(
            !seen_by(&ViewInput {
                focused: false,
                ..input
            }),
            "unfocused window"
        );
        assert!(
            !seen_by(&ViewInput {
                visible_terminal: Some("t_other"),
                ..input
            }),
            "another tab"
        );
        // Before the view: the result shows done (an error, the error glyph); after it, the daemon says idle.
        let result = |state, error, seen| StatusView {
            seen,
            ..view(Some(state), error)
        };
        assert_eq!(
            shown(Some(&result(Shown::Done, false, false)), false),
            Some(TabStatus::Done)
        );
        assert_eq!(
            shown(Some(&result(Shown::Blocked, true, false)), false),
            Some(TabStatus::Error)
        );
        assert_eq!(
            shown(Some(&result(Shown::Idle, false, true)), false),
            Some(TabStatus::Idle)
        );
        assert_eq!(
            shown(Some(&result(Shown::Idle, true, true)), false),
            Some(TabStatus::Idle)
        );
    }

    #[test]
    fn ac_stat_07_reduced_motion_is_static() {
        assert!(reduce_motion(true, false) && reduce_motion(false, true) && reduce_motion(true, true));
        assert!(!reduce_motion(false, false));
        assert!(!spinner_turns(true, true), "reduced motion: static");
    }

    #[test]
    fn ac_perf_02_spinner_turns_only_in_a_shown_window() {
        assert!(spinner_turns(true, false), "shown, focused or not");
        assert!(!spinner_turns(false, false), "hidden, minimized or tray-only");
        assert!(!spinner_turns(false, true));
    }
}
