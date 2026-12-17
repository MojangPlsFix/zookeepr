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
//! - Spinner (AC-STAT-05/07, AC-PERF-02/03/04): the working glyph turns by [`SPINNER_STEP_DEG`] every
//!   [`SPINNER_STEP_MS`], its step read from the clock; static at [`SPINNER_STATIC_DEG`] under reduced motion; a
//!   timer runs only while a working glyph is visible in a shown, focused window and motion is allowed, and only
//!   that timer turns the glyph ([`spinner_sync`]).

use std::collections::BTreeMap;

use zookeepr_proto::model::{Shown, StatusView, Worktree};

use crate::vm::rail::Tooltip;
use crate::vm::tabs::{Harness, TabStatus};

/// `motion.spinner_steps`.
pub const SPINNER_STEPS: u64 = 8;
/// `motion.spinner_step_ms` (1000 / `spinner_fps`).
pub const SPINNER_STEP_MS: u64 = 125;
/// `motion.spinner_step_deg`.
pub const SPINNER_STEP_DEG: f32 = 45.0;
/// `motion.spinner_static_deg`: the working glyph under reduced motion.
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
    })
}

/// The harness of a terminal: its record's harness (`agent spawn`), else the OSC 7501 `app` of a hand-typed agent
/// (PLAN §Agents: `claude-code` → claude, `codex`, `pi`, `omp`/`oh-my-pi` → omp); `None` for a shell or another
/// program.
pub fn harness_of(harness: Option<&str>, app: Option<&str>) -> Option<Harness> {
    if let Some(h) = harness.and_then(Harness::from_id) {
        return Some(h);
    }
    match app? {
        "claude-code" => Some(Harness::Claude),
        "codex" => Some(Harness::Codex),
        "pi" => Some(Harness::Pi),
        "omp" | "oh-my-pi" => Some(Harness::Omp),
        _ => None,
    }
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

/// An environment's rail badge count (AC-RAIL-07): its `blocked` agents while `connected`; a disconnected or stopped
/// environment's cached agents are of unknown state, so it shows no badge (DECISIONS 2026-12-16).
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

/// A worktree row's glyph: the most urgent of its tabs' states; `None` when no tab has one.
pub fn rollup(statuses: impl IntoIterator<Item = Option<TabStatus>>) -> Option<TabStatus> {
    statuses.into_iter().flatten().min_by_key(|s| urgency(*s))
}

/// The tree's status marks (M3.U3): each worktree row's roll-up glyph (with the message of the tab it comes from)
/// and each project's blocked count.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeStatus {
    /// Worktree id → the most urgent state of its tabs (AC-TREE-20) and that tab's message.
    glyphs: BTreeMap<String, (TabStatus, Option<String>)>,
    /// Project id → blocked agents in its worktrees (AC-TREE-21).
    blocked: BTreeMap<String, u32>,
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
            let blocked = blocked_count(tabs.iter().map(|(s, _)| Some(*s)));
            if blocked > 0 {
                *out.blocked.entry(w.project.as_str().to_owned()).or_default() += blocked;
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

    /// A collapsed project's count text, absent at 0 (AC-TREE-21).
    pub fn project_count(&self, project: &str) -> Option<String> {
        self.blocked.get(project).map(u32::to_string)
    }
}

/// The state name of a glyph's tooltip and accessible name (AC-STAT-16, AC-A11Y-07).
pub const fn name(status: TabStatus) -> &'static str {
    match status {
        TabStatus::Working => "Working",
        TabStatus::Blocked => "Blocked",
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

/// Bidi controls and invisible characters that never reach the screen (AC-PANEL-23).
fn hidden(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// One displayable line: hidden characters removed, other controls (line breaks, tabs) as spaces, trimmed, cut
/// to at most [`MSG_MAX_BYTES`] bytes with a closing `…` (AC-PANEL-23).
pub fn sanitize_msg(msg: &str) -> String {
    let line: String = msg
        .chars()
        .filter(|c| !hidden(*c))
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

/// The spinner step at `elapsed_ms` on the app's monotonic clock.
pub const fn spinner_step(elapsed_ms: u64) -> u64 {
    (elapsed_ms / SPINNER_STEP_MS) % SPINNER_STEPS
}

/// The working glyph's rotation in degrees at `elapsed_ms`.
pub fn spinner_deg(elapsed_ms: u64) -> f32 {
    // At most 7 × 45: exact in f32.
    spinner_step(elapsed_ms) as f32 * SPINNER_STEP_DEG
}

/// Milliseconds from `elapsed_ms` to the next step boundary (always > 0).
pub const fn next_step_in(elapsed_ms: u64) -> u64 {
    SPINNER_STEP_MS - elapsed_ms % SPINNER_STEP_MS
}

/// What the spinner timer depends on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Motion {
    /// A window exists and is not minimized or closed to the tray.
    pub shown: bool,
    /// The window has OS focus.
    pub focused: bool,
    /// [`reduce_motion`].
    pub reduced: bool,
    /// A working glyph is drawn (tab strip, tree rows, panel lists).
    pub working_visible: bool,
}

/// Whether the spinner timer runs (AC-PERF-02, AC-PERF-04): never while hidden, minimized, unfocused, reduced or
/// with no working glyph on screen.
pub const fn spinner_runs(m: Motion) -> bool {
    m.shown && m.focused && !m.reduced && m.working_visible
}

/// The spinner synced to `m` (each frame, focus or visibility change) with its timer `running` at `elapsed_ms`:
/// whether the timer should run, and the pose to show now. Only a starting timer sets the clock's step and reduced
/// motion the static pose; otherwise (`None`) the glyph keeps its pose, so the frames drawn for output or input
/// never step it: the running timer alone does, and with the timer off the glyph holds still.
pub fn spinner_sync(m: Motion, running: bool, elapsed_ms: u64) -> (bool, Option<f32>) {
    if !spinner_runs(m) {
        return (false, m.reduced.then_some(SPINNER_STATIC_DEG));
    }
    (true, (!running).then(|| spinner_deg(elapsed_ms)))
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

    #[test]
    fn harness_from_the_record_then_the_status_app() {
        assert_eq!(harness_of(Some("codex"), Some("claude-code")), Some(Harness::Codex));
        assert_eq!(harness_of(Some("shell"), None), Some(Harness::Shell));
        assert_eq!(harness_of(Some("nope"), Some("pi")), Some(Harness::Pi));
        assert_eq!(harness_of(None, Some("claude-code")), Some(Harness::Claude));
        assert_eq!(harness_of(None, Some("codex")), Some(Harness::Codex));
        assert_eq!(harness_of(None, Some("omp")), Some(Harness::Omp));
        assert_eq!(harness_of(None, Some("oh-my-pi")), Some(Harness::Omp));
        assert_eq!(harness_of(None, Some("vim")), None);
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
        assert_eq!(rollup([]), None);
        assert_eq!(rollup([None, None]), None, "no agent: no glyph");
        // Each state beats every one after it in `status.rollup_priority`.
        for (i, a) in ROLLUP_PRIORITY.iter().enumerate() {
            for b in &ROLLUP_PRIORITY[i + 1..] {
                assert_eq!(rollup([Some(*b), None, Some(*a)]), Some(*a), "{a:?} over {b:?}");
                assert_eq!(rollup([Some(*a), Some(*b)]), Some(*a), "{a:?} over {b:?}");
            }
        }
        assert_eq!(rollup([Some(Idle)]), Some(Idle));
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
            ("Blocked", Some("Allow edit?"))
        );
        assert_eq!(t.tooltip("w_b").map(|t| t.note), Some(None));
        assert_eq!(t.tooltip("w_d"), None);
        assert_eq!(t.project_count("p_1").as_deref(), Some("3"));
        assert_eq!(t.project_count("p_2"), None, "no blocked agent: no count");
        assert_eq!(t.project_count("p_x"), None);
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
        let ours: Vec<String> = ROLLUP_PRIORITY.iter().map(|s| name(*s).to_lowercase()).collect();
        assert_eq!(ours, order);
        let motion = &spec["motion"];
        let int = |k: &str| motion[k].as_integer().expect(k);
        assert_eq!(SPINNER_STEPS, int("spinner_steps") as u64);
        assert_eq!(SPINNER_STEP_MS, int("spinner_step_ms") as u64);
        assert_eq!(SPINNER_STEP_DEG, int("spinner_step_deg") as f32);
        assert_eq!(SPINNER_STATIC_DEG, int("spinner_static_deg") as f32);
        assert_eq!(
            MSG_MAX_BYTES,
            spec["limits"]["status_msg_max_bytes"].as_integer().expect("max") as usize
        );
    }

    #[test]
    fn ac_stat_16_tooltip_names_the_state_then_the_message() {
        let t = tooltip(TabStatus::Blocked, Some("Allow edit to docs/PLAN.md?"));
        assert_eq!(t.title, "Blocked");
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
        assert_eq!(names, ["Working", "Blocked", "Done", "Idle", "Error", "Resuming"]);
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

    #[test]
    fn ac_stat_05_spinner_steps_from_the_clock() {
        let degs: Vec<f32> = (0..8).map(|k| spinner_deg(k * SPINNER_STEP_MS)).collect();
        assert_eq!(degs, [0.0, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0]);
        assert_eq!(spinner_deg(1000), spinner_deg(0), "one period later");
        assert_eq!(spinner_deg(62), 0.0, "half a step changes nothing");
        assert_eq!(spinner_deg(124), 0.0);
        assert_eq!(spinner_deg(125 + 124), 45.0);
        assert_eq!(spinner_step(7 * 125 + 1), 7);
        assert_eq!(spinner_step(8 * 125), 0);
        assert_eq!(next_step_in(0), 125);
        assert_eq!(next_step_in(1), 124);
        assert_eq!(next_step_in(124), 1);
        assert_eq!(next_step_in(250), 125);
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
        let reduced = Motion {
            shown: true,
            focused: true,
            reduced: true,
            working_visible: true,
        };
        for ms in [0, 125, 300, 999] {
            assert_eq!(spinner_sync(reduced, false, ms), (false, Some(SPINNER_STATIC_DEG)));
            assert_eq!(spinner_sync(reduced, true, ms), (false, Some(SPINNER_STATIC_DEG)));
        }
    }

    /// Only a starting timer moves the glyph: frames drawn while the timer runs, or while it is off (an unfocused
    /// window streaming output), leave the pose alone.
    #[test]
    fn ac_stat_06_only_the_timer_turns_the_glyph() {
        let on = Motion {
            shown: true,
            focused: true,
            reduced: false,
            working_visible: true,
        };
        assert_eq!(spinner_sync(on, false, 3 * SPINNER_STEP_MS + 7), (true, Some(135.0)));
        for ms in [0, 62, 125, 333, 999] {
            assert_eq!(spinner_sync(on, true, ms), (true, None), "running, {ms} ms");
            for off in [
                Motion { focused: false, ..on },
                Motion { shown: false, ..on },
                Motion {
                    working_visible: false,
                    ..on
                },
            ] {
                assert_eq!(spinner_sync(off, true, ms), (false, None), "{off:?}, {ms} ms");
                assert_eq!(spinner_sync(off, false, ms), (false, None), "{off:?}, {ms} ms");
            }
        }
    }

    #[test]
    fn ac_perf_04_spinner_runs_only_when_seen_and_moving() {
        let on = Motion {
            shown: true,
            focused: true,
            reduced: false,
            working_visible: true,
        };
        assert!(spinner_runs(on));
        assert!(
            !spinner_runs(Motion { shown: false, ..on }),
            "hidden, minimized or tray-only"
        );
        assert!(!spinner_runs(Motion { focused: false, ..on }), "unfocused");
        assert!(!spinner_runs(Motion { reduced: true, ..on }), "reduced motion");
        assert!(
            !spinner_runs(Motion {
                working_visible: false,
                ..on
            }),
            "no working glyph"
        );
    }
}
