//! Palette state: modes, fuzzy ranking, selection and Enter/Escape outcomes (M1.U19, D29; R4, R14).
//!
//! The scorer ranks in tiers: a title that starts with the query, then the query as a run at a word start,
//! then anywhere in the title, then as a scattered subsequence. Inside the first three tiers every match ties
//! and the registry order decides (so `work` lists `New worktree…`, `Next worktree`, `Previous worktree` in
//! that order); subsequence matches prefer word starts and short gaps.

#![allow(
    clippy::single_range_in_vec_init,
    reason = "highlight ranges are lists that often hold one range"
)]

use std::borrow::Cow;

use crate::vm::keymap::{Chord, PaletteKey};

const TIER_PREFIX: u32 = 3000;
const TIER_WORD: u32 = 2000;
const TIER_SUBSTRING: u32 = 1000;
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
    if let Some((score, start, end)) = best {
        return Some(Match {
            score,
            ranges: vec![start..end],
        });
    }
    scatter(query, text)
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

/// One palette row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteItem {
    /// The action id (`worktree.create`) or [`CANCEL`]; the harness item key.
    pub id: &'static str,
    pub title: Cow<'static, str>,
    /// Right-aligned chord (AC-PAL-06); `None` when unbound (AC-PAL-07).
    pub chord: Option<Chord>,
}

/// The id of the Cancel row of a confirmation.
pub const CANCEL: &str = "palette.cancel";

/// What the palette is showing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `Ctrl+Shift+P`: every action.
    Commands,
    /// The rail settings button: Open config, Manage agent skills, Open logs folder (AC-RAIL-15).
    Settings,
    /// A yes/no step (start a stopped distro, quit and stop all terminals): the accept row runs `action`.
    Confirm {
        prompt: Cow<'static, str>,
        action: &'static str,
    },
}

/// The result of a palette key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The palette stays open.
    Stay,
    /// Closed without running anything; focus returns to the invoker (AC-PAL-11).
    Close,
    /// Closed; run this action.
    Run(&'static str),
}

/// A ranked row: index into the items plus its highlight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ranked {
    pub index: usize,
    pub ranges: Vec<std::ops::Range<usize>>,
}

/// Ranks `items` by `query`: score descending, then item order.
pub fn rank(query: &str, items: &[PaletteItem]) -> Vec<Ranked> {
    let mut scored: Vec<(u32, Ranked)> = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let m = fuzzy_match(query, &item.title)?;
            Some((
                m.score,
                Ranked {
                    index,
                    ranges: m.ranges,
                },
            ))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.index.cmp(&b.1.index)));
    scored.into_iter().map(|(_, r)| r).collect()
}

/// The open palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    mode: Mode,
    items: Vec<PaletteItem>,
    query: String,
    results: Vec<Ranked>,
    selected: usize,
}

impl Palette {
    /// Opens with an empty query and the first row selected. A confirmation gets its accept row (`accept`
    /// title, the first item) and a Cancel row.
    pub fn open(mode: Mode, items: Vec<PaletteItem>) -> Palette {
        let results = rank("", &items);
        Palette {
            mode,
            items,
            query: String::new(),
            results,
            selected: 0,
        }
    }

    /// A confirmation step: `accept` runs `action`, Cancel closes.
    pub fn confirm(
        prompt: impl Into<Cow<'static, str>>,
        accept: impl Into<Cow<'static, str>>,
        action: &'static str,
    ) -> Palette {
        Palette::open(
            Mode::Confirm {
                prompt: prompt.into(),
                action,
            },
            vec![
                PaletteItem {
                    id: action,
                    title: accept.into(),
                    chord: None,
                },
                PaletteItem {
                    id: CANCEL,
                    title: Cow::Borrowed("Cancel"),
                    chord: None,
                },
            ],
        )
    }

    pub fn mode(&self) -> &Mode {
        &self.mode
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn items(&self) -> &[PaletteItem] {
        &self.items
    }

    /// The visible rows in order.
    pub fn results(&self) -> &[Ranked] {
        &self.results
    }

    /// Index into [`Palette::results`] of the selected row.
    pub fn selected_index(&self) -> usize {
        self.selected
    }

    /// The selected item, if any row is visible.
    pub fn selected(&self) -> Option<&PaletteItem> {
        let ranked = self.results.get(self.selected)?;
        self.items.get(ranked.index)
    }

    /// Re-ranks for a new query; the first row becomes selected.
    pub fn set_query(&mut self, query: &str) {
        if self.query == query {
            return;
        }
        query.clone_into(&mut self.query);
        self.results = rank(query, &self.items);
        self.selected = 0;
    }

    /// Moves the selection, stopping at the first and last row.
    pub fn move_selection(&mut self, down: bool) {
        let last = self.results.len().saturating_sub(1);
        self.selected = if down {
            (self.selected + 1).min(last)
        } else {
            self.selected.saturating_sub(1)
        };
    }

    /// ↑/↓ move, Enter runs the selected row (Cancel closes), Escape closes (AC-PAL-11).
    pub fn handle(&mut self, key: PaletteKey) -> Outcome {
        match key {
            PaletteKey::Up | PaletteKey::Down => {
                self.move_selection(key == PaletteKey::Down);
                Outcome::Stay
            }
            PaletteKey::Escape => Outcome::Close,
            PaletteKey::Enter => match self.selected() {
                None => Outcome::Stay,
                Some(item) if item.id == CANCEL => Outcome::Close,
                Some(item) => Outcome::Run(item.id),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(query: &str, list: &[&'static str]) -> Vec<&'static str> {
        let items = items(list);
        rank(query, &items).into_iter().map(|r| list[r.index]).collect()
    }

    fn items(list: &[&'static str]) -> Vec<PaletteItem> {
        list.iter()
            .map(|t| PaletteItem {
                id: t,
                title: Cow::Borrowed(t),
                chord: None,
            })
            .collect()
    }

    fn ranges(query: &str, text: &str) -> Vec<std::ops::Range<usize>> {
        fuzzy_match(query, text).map(|m| m.ranges).unwrap_or_default()
    }

    #[test]
    fn tiers_rank_prefix_word_substring_scatter() {
        let list = [
            "Rename worktree…",
            "Network",
            "Worktree next",
            "New worktree…",
            "Open logs folder",
            "Wrk",
        ];
        // Prefix beats word start beats inside-word; ties keep list order; non-matches drop out.
        assert_eq!(
            titles("work", &list),
            ["Worktree next", "Rename worktree…", "New worktree…", "Network"]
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
    fn selection_enter_escape() {
        let mut p = Palette::open(
            Mode::Commands,
            items(&["New worktree…", "Next worktree", "Open config"]),
        );
        assert_eq!(p.mode(), &Mode::Commands);
        assert_eq!(p.selected().map(|i| i.id), Some("New worktree…"));
        assert_eq!(p.handle(PaletteKey::Up), Outcome::Stay);
        assert_eq!(p.selected_index(), 0);
        assert_eq!(p.handle(PaletteKey::Down), Outcome::Stay);
        p.handle(PaletteKey::Down);
        p.handle(PaletteKey::Down);
        assert_eq!(p.selected_index(), 2);
        assert_eq!(p.handle(PaletteKey::Up), Outcome::Stay);
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Run("Next worktree"));
        p.set_query("conf");
        assert_eq!(p.query(), "conf");
        assert_eq!(p.selected_index(), 0);
        assert_eq!(p.results().len(), 1);
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Run("Open config"));
        // Same query keeps the selection.
        p.set_query("");
        p.handle(PaletteKey::Down);
        p.set_query("");
        assert_eq!(p.selected_index(), 1);
        p.set_query("qqq");
        assert!(p.results().is_empty());
        assert_eq!(p.selected(), None);
        p.handle(PaletteKey::Down);
        assert_eq!(p.selected_index(), 0);
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
        assert_eq!(p.handle(PaletteKey::Escape), Outcome::Close);
        assert_eq!(p.items().len(), 3);
    }

    #[test]
    fn confirmation_mode() {
        let mut p = Palette::confirm("Start Ubuntu?", "Start Ubuntu", "env.start");
        assert_eq!(
            p.mode(),
            &Mode::Confirm {
                prompt: "Start Ubuntu?".into(),
                action: "env.start"
            }
        );
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Run("env.start"));
        p.handle(PaletteKey::Down);
        assert_eq!(p.selected().map(|i| i.title.as_ref()), Some("Cancel"));
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Close);
        assert_eq!(p.handle(PaletteKey::Escape), Outcome::Close);
    }
}
