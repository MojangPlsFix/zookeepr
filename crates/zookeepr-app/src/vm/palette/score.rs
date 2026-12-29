//! The palette scorer (M1.U19, R4): a title that starts with the query, then the query as a run at a word start,
//! then anywhere in the title, then as a run in the words it is not drawn with ([`PaletteItem::keywords`]), then as a
//! scattered subsequence. Inside the first three tiers every match ties and
//! the row order decides (so `work` lists `New worktree…`, `Next worktree`, `Previous worktree` in that order);
//! subsequence matches prefer word starts and short gaps. [`rank`] sorts rows by kind first, fixed rows first.

#![allow(
    clippy::single_range_in_vec_init,
    reason = "span lists (mono, muted, matched) often hold one range"
)]

use super::row::{Group, PaletteItem, Span};

const TIER_PREFIX: u32 = 3000;
const TIER_WORD: u32 = 2000;
const TIER_SUBSTRING: u32 = 1000;
const TIER_KEYWORDS: u32 = 999;
const SCATTER_BASE: u32 = 500;
const SCATTER_WORD_BONUS: u32 = 20;

/// A match of a query in one text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// Higher is better.
    pub score: u32,
    /// Byte ranges of the matched characters, ascending and merged, for the R4 highlight.
    pub ranges: Vec<std::ops::Range<usize>>,
}

/// True when the char at `i` (byte index, with `prev` the char before it) starts a word.
fn word_start(prev: Option<char>, c: char) -> bool {
    match prev {
        None => true,
        Some(p) => !p.is_alphanumeric() && c.is_alphanumeric() || p.is_lowercase() && c.is_uppercase(),
    }
}

fn eq_fold(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

fn push_range(ranges: &mut Vec<std::ops::Range<usize>>, range: std::ops::Range<usize>) {
    match ranges.last_mut() {
        Some(last) if last.end == range.start => last.end = range.end,
        _ => ranges.push(range),
    }
}

/// Matches `query` in `text` case-insensitively. An empty query matches everything with score 0.
pub fn fuzzy_match(query: &str, text: &str) -> Option<Match> {
    if query.is_empty() {
        return Some(Match {
            score: 0,
            ranges: Vec::new(),
        });
    }
    // Contiguous runs: the best start wins (prefix, then word start, then anywhere).
    let mut best: Option<(u32, usize, usize)> = None;
    let mut prev = None;
    for (start, c) in text.char_indices() {
        if let Some(end) = run_at(query, text, start) {
            let tier = if start == 0 {
                TIER_PREFIX
            } else if word_start(prev, c) {
                TIER_WORD
            } else {
                TIER_SUBSTRING
            };
            if best.is_none_or(|(score, _, _)| tier > score) {
                best = Some((tier, start, end));
            }
        }
        prev = Some(c);
    }
    best.map(|(score, start, end)| Match {
        score,
        ranges: vec![start..end],
    })
    .or_else(|| scatter(query, text))
}

/// Matches `query` in `text` case-insensitively as one contiguous run (no scattered subsequence); an empty query
/// matches with no range.
pub fn run_match(query: &str, text: &str) -> Option<Vec<Span>> {
    if query.is_empty() {
        return Some(Vec::new());
    }
    text.char_indices()
        .find_map(|(start, _)| run_at(query, text, start).map(|end| vec![start..end]))
}

/// The end of `query` matched contiguously at byte `start` of `text`.
fn run_at(query: &str, text: &str, start: usize) -> Option<usize> {
    let mut rest = text.get(start..)?.char_indices();
    let mut end = start;
    for q in query.chars() {
        let (i, c) = rest.next()?;
        if !eq_fold(q, c) {
            return None;
        }
        end = start + i + c.len_utf8();
    }
    Some(end)
}

/// Greedy subsequence match that takes a word-start occurrence of each query char when one lies ahead.
fn scatter(query: &str, text: &str) -> Option<Match> {
    let chars: Vec<(usize, char, bool)> = {
        let mut prev = None;
        text.char_indices()
            .map(|(i, c)| {
                let start = word_start(prev, c);
                prev = Some(c);
                (i, c, start)
            })
            .collect()
    };
    let mut ranges = Vec::new();
    let mut at = 0;
    let mut words = 0u32;
    let mut gaps = 0u32;
    let mut last: Option<usize> = None;
    for (qi, q) in query.char_indices() {
        let rest = query.get(qi + q.len_utf8()..).unwrap_or_default();
        let candidates = chars.get(at..)?;
        let next = candidates.iter().position(|&(_, c, _)| eq_fold(q, c))?;
        let pick = candidates
            .iter()
            .position(|&(_, c, start)| start && eq_fold(q, c))
            // Only jump to a later word start when the rest of the query still fits after it.
            .filter(|&w| fits(rest, &chars, at + w))
            .unwrap_or(next);
        let index = at + pick;
        let &(byte, c, start) = chars.get(index)?;
        words += u32::from(start);
        gaps += last.map_or(0, |l| (index - l - 1) as u32);
        last = Some(index);
        push_range(&mut ranges, byte..byte + c.len_utf8());
        at = index + 1;
    }
    let score = (SCATTER_BASE + SCATTER_WORD_BONUS * words)
        .saturating_sub(gaps)
        .min(TIER_SUBSTRING - 1);
    Some(Match { score, ranges })
}

/// True when `rest` is a subsequence of the text after the char at `index`.
fn fits(rest: &str, chars: &[(usize, char, bool)], index: usize) -> bool {
    let mut after = chars.iter().skip(index + 1);
    rest.chars().all(|q| after.any(|&(_, c, _)| eq_fold(q, c)))
}

/// A ranked row: index into the items plus its highlights.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ranked {
    pub index: usize,
    /// Matched spans of the title (R4).
    pub ranges: Vec<Span>,
    /// Matched spans of the detail.
    pub detail: Vec<Span>,
    /// Matched spans of the second line.
    pub second: Vec<Span>,
}

/// The better of the title's and the detail's match, or that of the keywords, which marks nothing.
pub(super) fn match_item(query: &str, item: &PaletteItem) -> Option<(u32, Ranked)> {
    if query.is_empty() {
        return Some((0, Ranked::default()));
    }
    let title = fuzzy_match(query, &item.title);
    let detail = item.detail.as_deref().and_then(|d| fuzzy_match(query, d));
    let (score, ranges, detail) = match (title, detail) {
        (Some(t), Some(d)) if d.score > t.score => (d.score, Vec::new(), d.ranges),
        (Some(t), _) => (t.score, t.ranges, Vec::new()),
        (None, Some(d)) => (d.score, Vec::new(), d.ranges),
        (None, None) => (0, Vec::new(), Vec::new()),
    };
    let named = |k: &str| run_match(query, k).is_some();
    let (score, ranges, detail) = match item.keywords.as_deref() {
        Some(k) if score < TIER_KEYWORDS && named(k) => (TIER_KEYWORDS, Vec::new(), Vec::new()),
        _ if score == 0 => return None,
        _ => (score, ranges, detail),
    };
    Some((
        score,
        Ranked {
            index: 0,
            ranges,
            detail,
            second: Vec::new(),
        },
    ))
}

/// Ranks `items` by `query`: by group, fixed rows first, then score descending, then item order.
pub fn rank(query: &str, items: &[PaletteItem]) -> Vec<Ranked> {
    let mut scored: Vec<(Group, u32, Ranked)> = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let (score, ranked) = if item.fixed {
                (u32::MAX, Ranked::default())
            } else {
                match_item(query, item)?
            };
            Some((item.group, score, Ranked { index, ..ranked }))
        })
        .collect();
    scored.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.index.cmp(&b.2.index)));
    scored.into_iter().map(|(_, _, r)| r).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::palette::{Mode, Palette};

    fn titles(query: &str, list: &[&'static str]) -> Vec<&'static str> {
        let items = items(list);
        rank(query, &items).into_iter().map(|r| list[r.index]).collect()
    }

    fn items(list: &[&'static str]) -> Vec<PaletteItem> {
        list.iter().map(|t| PaletteItem::new(*t, *t)).collect()
    }

    fn keys(p: &Palette) -> Vec<String> {
        p.results().iter().map(|r| p.items()[r.index].id.to_string()).collect()
    }

    fn ranges(query: &str, text: &str) -> Vec<std::ops::Range<usize>> {
        fuzzy_match(query, text).map(|m| m.ranges).unwrap_or_default()
    }

    #[test]
    fn tiers_rank_prefix_word_substring_scatter() {
        let list = [
            "Edit worktree…",
            "Network",
            "Worktree next",
            "New worktree…",
            "Open logs folder",
            "Wrk",
        ];
        // Prefix beats word start beats inside-word; ties keep list order; non-matches drop out.
        assert_eq!(
            titles("work", &list),
            ["Worktree next", "Edit worktree…", "New worktree…", "Network"]
        );
        assert_eq!(titles("WORK", &list), titles("work", &list));
        assert_eq!(titles("", &list), list);
        assert_eq!(titles("zzz", &list), Vec::<&str>::new());
        // Scattered: word starts beat inner letters.
        assert_eq!(
            titles("olf", &["Toolsfix", "Open logs folder"]),
            ["Open logs folder", "Toolsfix"]
        );
        // Shorter gaps win among word-start hits.
        assert_eq!(
            titles("nw", &["Next worktree", "New worktree…", "Unaware"]),
            ["New worktree…", "Next worktree", "Unaware"]
        );
    }

    /// `rename` finds what says `Edit …` now, below the titles that hold the query and above scattered letters.
    #[test]
    fn a_row_is_found_by_its_other_name() {
        let edit = PaletteItem::new("tab.rename", "Edit tab…").keywords("Rename tab");
        let list = [
            PaletteItem::new("a", "Reveal new name"),
            edit,
            PaletteItem::new("b", "Rename file"),
        ];
        let found = |query: &str| {
            let ranked = rank(query, &list);
            ranked
                .into_iter()
                .map(|r| (r.index, !r.ranges.is_empty()))
                .collect::<Vec<_>>()
        };
        assert_eq!(found("rename"), [(2, true), (1, false), (0, true)]);
        assert_eq!(found("rename t"), [(1, false)]);
        assert_eq!(found("edit"), [(1, true)]);
        assert_eq!(found("rnt"), [], "the other name is not matched by scattered letters");
        assert_eq!(found("").len(), 3);
    }

    #[test]
    fn scores_and_ranges() {
        assert_eq!(
            fuzzy_match("", "x"),
            Some(Match {
                score: 0,
                ranges: vec![]
            })
        );
        assert_eq!(fuzzy_match("ab", "abc").map(|m| m.score), Some(TIER_PREFIX));
        assert_eq!(fuzzy_match("bc", "a bc").map(|m| m.score), Some(TIER_WORD));
        assert_eq!(fuzzy_match("bc", "a-bc").map(|m| m.score), Some(TIER_WORD));
        assert_eq!(fuzzy_match("Bc", "aBc").map(|m| m.score), Some(TIER_WORD));
        assert_eq!(fuzzy_match("bc", "abc").map(|m| m.score), Some(TIER_SUBSTRING));
        assert_eq!(fuzzy_match("abc", "ab"), None);
        assert_eq!(fuzzy_match("ba", "ab"), None);
        assert_eq!(ranges("work", "New worktree…"), [4..8]);
        // The best start is kept even when an earlier inner occurrence exists.
        assert_eq!(ranges("ork", "fork orkney"), [5..8]);
        // Scatter: adjacent hits merge; word starts are preferred when the rest still fits.
        assert_eq!(ranges("olf", "Open logs folder"), [0..1, 5..6, 10..11]);
        assert_eq!(
            fuzzy_match("olf", "Open logs folder").map(|m| m.score),
            Some(SCATTER_BASE + 60 - 8)
        );
        assert_eq!(ranges("tf", "Toolfix"), [0..1, 4..5]);
        assert_eq!(
            fuzzy_match("tf", "Toolfix").map(|m| m.score),
            Some(SCATTER_BASE + 20 - 3)
        );
        assert_eq!(ranges("lx", "llx"), [1..3]);
        assert_eq!(ranges("ab", "x ab ab"), [2..4]);
        assert_eq!(ranges("ab", "a xab"), [3..5]);
        // A later word start that leaves no room for the rest is not taken; one that does is.
        assert_eq!(ranges("ab", "xa b Ac"), [1..2, 3..4]);
        assert_eq!(ranges("lo", "l Lo"), [2..4]);
        assert_eq!(ranges("ac", "abc ad c"), [0..1, 7..8]);
        assert_eq!(ranges("abd", "xab c Ab d"), [6..8, 9..10]);
        // Each query char takes its own text char: a word start is not reused for the next one.
        assert_eq!(fuzzy_match("aa", "ab"), None);
        assert_eq!(ranges("aa", "xa a"), [1..2, 3..4]);
        // Unicode case folding and multi-byte ranges.
        assert_eq!(ranges("é", "CAFÉ"), [3..5]);
        assert_eq!(ranges("ÉX", "éaX"), [0..2, 3..4]);
        // Scores stay below the substring tier.
        let long = format!("a{}b", "-".repeat(10));
        assert_eq!(fuzzy_match("ab", &long).map(|m| m.score), Some(SCATTER_BASE + 40 - 10));
        assert!(
            fuzzy_match(
                "abcdefghijklmnopqrstuvwxyz1234",
                "a b c d e f g h i j k l m n o p q r s t u v w x y z 1 2 3 4"
            )
            .is_some_and(|m| m.score == TIER_SUBSTRING - 1)
        );
        let far = format!("a{}b", "x".repeat(600));
        assert_eq!(fuzzy_match("ab", &far).map(|m| m.score), Some(0));
    }

    #[test]
    fn fixed_rows_lead_their_group_and_detail_matches() {
        let list = vec![
            PaletteItem::new("b", "zzz").detail("feat/login"),
            PaletteItem::new("a", "login"),
            PaletteItem::new("c", "Create x").fixed(),
        ];
        let p = {
            let mut p = Palette::open(Mode::Commands, list);
            p.set_query("login");
            p
        };
        assert_eq!(keys(&p), ["c", "a", "b"]);
        let r = p.results();
        assert_eq!((r[0].ranges.clone(), r[0].detail.clone()), (vec![], vec![]));
        assert_eq!((r[1].ranges.clone(), r[1].detail.clone()), (vec![0..5], vec![]));
        assert_eq!((r[2].ranges.clone(), r[2].detail.clone()), (vec![], vec![5..10]));
        // A title match beats an equal or worse detail match; a better detail match wins.
        let both = PaletteItem::new("x", "a login").detail("login");
        let m = match_item("login", &both).map(|(s, r)| (s, r.ranges, r.detail));
        assert_eq!(m, Some((TIER_PREFIX, vec![], vec![0..5])));
        let tie = PaletteItem::new("x", "login").detail("login");
        let m = match_item("login", &tie).map(|(s, r)| (s, r.ranges, r.detail));
        assert_eq!(m, Some((TIER_PREFIX, vec![0..5], vec![])));
        let title = PaletteItem::new("x", "login").detail("a login");
        let m = match_item("login", &title).map(|(s, r)| (s, r.ranges, r.detail));
        assert_eq!(m, Some((TIER_PREFIX, vec![0..5], vec![])));
        assert_eq!(match_item("q", &title), None);
    }
}
