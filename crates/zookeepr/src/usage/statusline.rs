//! The Claude statusline source (M4.Q3, D48): `usage.claude_statusline` posts become readings. Pure.

use std::path::Path;

use zookeepr_proto::model::EnvId;
use zookeepr_proto::usage::{Provider, RateWindow, Reading, Source, Status, Statusline, WinKind, Window};

use super::time::epoch_to_ms;

/// An identical post within this long of the last one is dropped (several terminals tick the same account).
pub const DEDUPE_MS: i64 = 30_000;
/// Minutes in Claude's 5 h and 7 day windows.
const FIVE_HOUR_MIN: u32 = 300;
const WEEK_MIN: u32 = 10_080;

fn window(kind: WinKind, window_min: u32, raw: &RateWindow) -> Option<Window> {
    raw.used_percentage.is_finite().then(|| Window {
        kind,
        used_pct: raw.used_percentage.clamp(0.0, 100.0) as f32,
        window_min,
        resets_at_ms: raw
            .resets_at
            .filter(|at| at.is_finite() && *at > 0.0)
            .map(|at| epoch_to_ms(at as i64)),
    })
}

/// The windows of `post`: 5 h and weekly, in that order; a window with a non-numeric percentage is skipped.
pub fn windows(post: &Statusline) -> Vec<Window> {
    [
        post.five_hour
            .as_ref()
            .and_then(|w| window(WinKind::FiveHour, FIVE_HOUR_MIN, w)),
        post.seven_day
            .as_ref()
            .and_then(|w| window(WinKind::Weekly, WEEK_MIN, w)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The reading a post carries at `now_ms`; `None` when it has no usable window.
pub fn reading(windows: Vec<Window>, env: &EnvId, now_ms: i64) -> Option<Reading> {
    (!windows.is_empty()).then(|| Reading {
        provider: Provider::Claude,
        env: env.clone(),
        account: None,
        account_label: None,
        plan: None,
        windows,
        status: Status::Ok,
        failure: None,
        message: None,
        source: Source::ClaudeStatusline,
        observed_at_ms: now_ms,
        checked_at_ms: now_ms,
        retry_at_ms: None,
    })
}

/// Whether `post` belongs to the Claude account whose credentials live in `root`: it names no config dir (the
/// default one), or the same one. Paths compare by component, ignoring a trailing separator and, on Windows,
/// ASCII case. No root known: every post is accepted.
pub fn from_root(root: Option<&Path>, post: &Statusline) -> bool {
    let (Some(root), Some(dir)) = (root, post.config_dir.as_deref()) else {
        return true;
    };
    let dir = Path::new(dir);
    if cfg!(windows) {
        root.to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .eq_ignore_ascii_case(dir.to_string_lossy().trim_end_matches(['\\', '/']))
    } else {
        root == dir
    }
}

/// The last accepted post's windows and time.
pub type Last = Option<(Vec<Window>, i64)>;

/// Whether `windows` repeat the last accepted post within [`DEDUPE_MS`].
pub fn is_duplicate(last: &Last, windows: &[Window], now_ms: i64) -> bool {
    last.as_ref()
        .is_some_and(|(held, at)| held == windows && now_ms.saturating_sub(*at) < DEDUPE_MS)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn post(value: serde_json::Value) -> Statusline {
        let mut base = json!({"terminal": "t_00000001"});
        base.as_object_mut().unwrap().extend(value.as_object().unwrap().clone());
        serde_json::from_value(base).unwrap()
    }

    #[test]
    fn maps_both_windows_with_second_or_millisecond_resets() {
        let w = windows(&post(json!({
            "five_hour": {"used_percentage": 23.5, "resets_at": 1_738_425_600},
            "seven_day": {"used_percentage": 41, "resets_at": 1_738_425_600_000_i64}
        })));
        assert_eq!(w.len(), 2);
        assert_eq!((w[0].kind.clone(), w[0].window_min), (WinKind::FiveHour, 300));
        assert_eq!((w[1].kind.clone(), w[1].window_min), (WinKind::Weekly, 10_080));
        assert_eq!(w[0].used_pct, 23.5);
        assert_eq!(w[0].resets_at_ms, Some(1_738_425_600_000));
        assert_eq!(w[1].resets_at_ms, Some(1_738_425_600_000));
    }

    #[test]
    fn clamps_and_skips_unusable_values() {
        let w = windows(&post(json!({
            "five_hour": {"used_percentage": 140.0, "resets_at": 0},
            "seven_day": {"used_percentage": -3.0}
        })));
        assert_eq!(
            (w[0].used_pct, w[0].resets_at_ms),
            (100.0, None),
            "a zero reset time is no reset time"
        );
        assert_eq!(w[1].used_pct, 0.0);
        let nan = RateWindow {
            used_percentage: f64::NAN,
            resets_at: Some(f64::INFINITY),
        };
        assert_eq!(window(WinKind::Weekly, 1, &nan), None);
        let inf_reset = RateWindow {
            used_percentage: 5.0,
            resets_at: Some(f64::INFINITY),
        };
        assert_eq!(window(WinKind::Weekly, 1, &inf_reset).unwrap().resets_at_ms, None);
        assert!(windows(&post(json!({}))).is_empty());
    }

    #[test]
    fn reading_needs_a_window_and_is_a_fresh_statusline_ok() {
        assert_eq!(reading(Vec::new(), &EnvId::Native, 5), None);
        let w = windows(&post(json!({"five_hour": {"used_percentage": 1}})));
        let r = reading(w, &EnvId::Wsl("U".into()), 7).unwrap();
        assert_eq!(
            (r.provider, r.source, r.status),
            (Provider::Claude, Source::ClaudeStatusline, Status::Ok)
        );
        assert_eq!(
            (r.observed_at_ms, r.checked_at_ms, r.env),
            (7, 7, EnvId::Wsl("U".into()))
        );
    }

    #[test]
    fn posts_from_another_config_dir_are_not_this_accounts() {
        let mut p = post(json!({"five_hour": {"used_percentage": 1}}));
        let root = Path::new("/home/u/.claude");
        assert!(from_root(Some(root), &p), "no config dir: the default one");
        assert!(from_root(None, &p));
        p.config_dir = Some("/home/u/.claude".to_owned());
        assert!(from_root(Some(root), &p));
        p.config_dir = Some("/home/u/.claude/".to_owned());
        assert!(from_root(Some(root), &p), "a trailing separator is the same directory");
        p.config_dir = Some("/home/u/.claude-work".to_owned());
        assert!(!from_root(Some(root), &p));
        assert!(from_root(None, &p), "no root known: accepted");
    }

    #[test]
    fn duplicates_are_identical_windows_inside_thirty_seconds() {
        let w = windows(&post(json!({"five_hour": {"used_percentage": 1, "resets_at": 100}})));
        let last: Last = Some((w.clone(), 1_000));
        assert!(is_duplicate(&last, &w, 1_000 + DEDUPE_MS - 1));
        assert!(!is_duplicate(&last, &w, 1_000 + DEDUPE_MS));
        let other = windows(&post(json!({"five_hour": {"used_percentage": 2, "resets_at": 100}})));
        assert!(!is_duplicate(&last, &other, 1_001));
        assert!(!is_duplicate(&None, &w, 1_001));
    }
}
