//! Which words of two paired lines differ.
//!
//! Derived from gpui-component 1.1.0 src/diff/presentation.rs (`changed_runs`, `push_run`), Apache-2.0; modified: words
//! alone, no graphemes.

use std::ops::Range;

use similar::{ChangeTag, TextDiff};

/// Lines sharing less than this proportion are marked as whole lines only: marking nearly every word says nothing.
const MIN_SIMILARITY: f32 = 0.25;

/// Byte ranges that differ between two lines, on each side.
pub fn changed(old: &str, new: &str) -> (Vec<Range<u32>>, Vec<Range<u32>>) {
    let diff = TextDiff::from_unicode_words(old, new);
    if diff.ratio() < MIN_SIMILARITY {
        return (Vec::new(), Vec::new());
    }
    let (mut old_runs, mut new_runs) = (Vec::new(), Vec::new());
    let (mut old_at, mut new_at) = (0, 0);
    for change in diff.iter_all_changes() {
        let len = change.value().len();
        match change.tag() {
            ChangeTag::Equal => {
                old_at += len;
                new_at += len;
            }
            ChangeTag::Delete => {
                push(&mut old_runs, old_at..old_at + len, old);
                old_at += len;
            }
            ChangeTag::Insert => {
                push(&mut new_runs, new_at..new_at + len, new);
                new_at += len;
            }
        }
    }
    (old_runs, new_runs)
}

/// Extends the last run when only spacing separates it from `range`.
fn push(runs: &mut Vec<Range<u32>>, range: Range<usize>, text: &str) {
    if let Some(last) = runs.last_mut()
        && text[last.end as usize..range.start].trim().is_empty()
    {
        last.end = range.end as u32;
        return;
    }
    runs.push(range.start as u32..range.end as u32);
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init, reason = "lists that often hold one range")]
mod tests {
    use super::*;

    #[test]
    fn changed_words_join_across_spacing_and_lines_with_little_in_common_have_none() {
        let (old, new) = changed("let total = price * count;", "let total = cost * quantity;");
        assert_eq!((old, new), (vec![12..17, 20..25], vec![12..16, 19..27]));
        let (_, new) = changed("a b c", "a x y c");
        assert_eq!(new, [2..5]);
        assert_eq!(changed("alpha", "zzzzzzzzz"), (vec![], vec![]));
        assert_eq!(changed("é a", "é b"), (vec![3..4], vec![3..4]));
    }
}
