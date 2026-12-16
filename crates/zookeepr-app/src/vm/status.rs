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
//!   timer runs only while a working glyph is visible in a shown, focused window and motion is allowed.

use zookeepr_proto::model::{Shown, StatusView};

use crate::vm::rail::Tooltip;
use crate::vm::tabs::TabStatus;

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

/// The working glyph's rotation in degrees.
pub fn spinner_deg(elapsed_ms: u64, reduced: bool) -> f32 {
    if reduced {
        return SPINNER_STATIC_DEG;
    }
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
        let degs: Vec<f32> = (0..8).map(|k| spinner_deg(k * SPINNER_STEP_MS, false)).collect();
        assert_eq!(degs, [0.0, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0]);
        assert_eq!(spinner_deg(1000, false), spinner_deg(0, false), "one period later");
        assert_eq!(spinner_deg(62, false), 0.0, "half a step changes nothing");
        assert_eq!(spinner_deg(124, false), 0.0);
        assert_eq!(spinner_deg(125 + 124, false), 45.0);
        assert_eq!(spinner_step(7 * 125 + 1), 7);
        assert_eq!(spinner_step(8 * 125), 0);
        assert_eq!(next_step_in(0), 125);
        assert_eq!(next_step_in(1), 124);
        assert_eq!(next_step_in(124), 1);
        assert_eq!(next_step_in(250), 125);
    }

    #[test]
    fn ac_stat_07_reduced_motion_is_static() {
        assert!(reduce_motion(true, false) && reduce_motion(false, true) && reduce_motion(true, true));
        assert!(!reduce_motion(false, false));
        for ms in [0, 125, 300, 999] {
            assert_eq!(spinner_deg(ms, true), SPINNER_STATIC_DEG);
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
