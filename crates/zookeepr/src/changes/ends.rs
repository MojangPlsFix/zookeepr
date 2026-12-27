//! A diff never leaves out fewer than four unchanged lines in a row: between hunks git is told so, before the first and
//! after the last the one to three lines come from the file as it is now. Pure.

use zookeepr_proto::files::{DiffLine, Hunk, LineKind};

/// The most lines shown rather than left out.
pub const GAP: u32 = 3;

/// What the added lines of one file may take.
const MAX_BYTES: usize = 64 * 1024;

/// The first line and the number of lines of the side of `hunk` that lines of kind `other` are not of. git names the
/// line before where a side has none.
fn side(hunk: &Hunk, start: u32, other: LineKind) -> (u32, u32) {
    let count = u32::try_from(hunk.lines.iter().filter(|line| line.kind != other).count()).unwrap_or(u32::MAX);
    (start.saturating_add(u32::from(count == 0)), count)
}

fn new_side(hunk: &Hunk) -> (u32, u32) {
    side(hunk, hunk.new_start, LineKind::Removed)
}

/// Whether the file is needed to close the ends of `hunks`, made with `context` lines: the first begins within [`GAP`]
/// lines of the top, or the last has all the context asked for, so that lines may follow it.
#[must_use]
pub fn wanted(hunks: &[Hunk], context: u32) -> bool {
    let (Some(first), Some(last)) = (hunks.first(), hunks.last()) else {
        return false;
    };
    let trailing = last
        .lines
        .iter()
        .rev()
        .take_while(|line| line.kind == LineKind::Same)
        .count();
    (2..=GAP + 1).contains(&new_side(first).0) || trailing >= context as usize
}

/// A line without its ending, or without any spacing where the diff ignores it.
fn bare(line: &str, ignore_spacing: bool) -> impl Iterator<Item = char> + '_ {
    let line = line.strip_suffix('\r').unwrap_or(line);
    line.chars().filter(move |c| !ignore_spacing || !c.is_whitespace())
}

/// Adds to `hunks` the lines of `new`, the file's new side, that would be left out as one to [`GAP`] at an end. Nothing
/// is added when `new` is not what the hunks are of (a filter of git's stands between them, or it changed meanwhile).
/// Returns whether the last hunk goes to the end of the file.
pub fn close(hunks: &mut [Hunk], new: &str, ignore_spacing: bool) -> bool {
    let lines: Vec<&str> = new.split_terminator('\n').collect();
    let total = u32::try_from(lines.len()).unwrap_or(u32::MAX);
    let at = |number: u32| lines.get((number as usize).checked_sub(1)?).copied();
    let fits = hunks.iter().all(|hunk| {
        let shown = hunk.lines.iter().filter(|line| line.kind != LineKind::Removed);
        shown.zip(new_side(hunk).0..).all(|(line, number)| {
            at(number).is_some_and(|whole| bare(whole, ignore_spacing).eq(bare(&line.text, ignore_spacing)))
        })
    });
    let size = |range: &[&str]| range.iter().map(|line| line.len()).sum::<usize>();
    let same = |number: u32| DiffLine {
        kind: LineKind::Same,
        text: at(number)
            .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
            .unwrap_or_default(),
        moved: false,
        no_newline: number == total && !new.ends_with('\n'),
    };
    if !fits {
        return false;
    }
    if let Some(hunk) = hunks.first_mut() {
        // Before the first change both sides have the same lines.
        let above = new_side(hunk).0.saturating_sub(1);
        let old_above = side(hunk, hunk.old_start, LineKind::Added).0.saturating_sub(1);
        if (1..=GAP).contains(&above) && above == old_above && size(&lines[..above as usize]) <= MAX_BYTES {
            hunk.lines.splice(0..0, (1..=above).map(same));
            (hunk.old_start, hunk.new_start) = (1, 1);
        }
    }
    if let Some(hunk) = hunks.last_mut() {
        let (first, count) = new_side(hunk);
        let end = first.saturating_add(count).saturating_sub(1);
        let below = total.saturating_sub(end);
        if (1..=GAP).contains(&below) && size(&lines[end as usize..]) <= MAX_BYTES {
            // A side that had no line begins with these.
            let old = side(hunk, hunk.old_start, LineKind::Added).0;
            (hunk.old_start, hunk.new_start) = (old, first);
            hunk.lines.extend((end + 1..=total).map(same));
            return true;
        }
        return below == 0;
    }
    false
}

/// The blobs of `git cat-file --batch`, in the order asked; `None` for one git has not.
#[must_use]
pub fn blobs(mut out: &[u8]) -> Vec<Option<&[u8]>> {
    let mut blobs = Vec::new();
    while let Some(end) = out.iter().position(|&b| b == b'\n') {
        let header = String::from_utf8_lossy(&out[..end]);
        out = &out[end + 1..];
        let size = header.rsplit(' ').next().and_then(|size| size.parse::<usize>().ok());
        let blob = size.and_then(|size| out.get(..size));
        out = blob.map_or(out, |blob| out.get(blob.len() + 1..).unwrap_or_default());
        blobs.push(blob);
    }
    blobs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hunk from `text`, one line per character of its kind: ` `, `+` or `-`.
    fn hunk(old_start: u32, new_start: u32, lines: &[&str]) -> Hunk {
        let line = |spec: &&str| DiffLine {
            kind: match spec.as_bytes()[0] {
                b'+' => LineKind::Added,
                b'-' => LineKind::Removed,
                _ => LineKind::Same,
            },
            text: spec[1..].to_owned(),
            moved: false,
            no_newline: false,
        };
        Hunk {
            old_start,
            new_start,
            title: String::new(),
            lines: lines.iter().map(line).collect(),
        }
    }

    fn shape(hunk: &Hunk) -> (u32, u32, Vec<&str>) {
        let texts = hunk.lines.iter().map(|line| line.text.as_str()).collect();
        (hunk.old_start, hunk.new_start, texts)
    }

    fn numbered(n: u32) -> String {
        (1..=n).map(|n| format!("{n}\r\n")).collect()
    }

    #[test]
    fn one_to_three_lines_at_an_end_are_shown() {
        // Lines 5 changed, one line of context: 3 above (4 is shown), 3 below after 6.
        let mut hunks = [hunk(4, 4, &[" 4", "-x", "+5", " 6"])];
        assert!(wanted(&hunks, 1));
        assert!(close(&mut hunks, &numbered(9), false));
        assert_eq!(
            shape(&hunks[0]),
            (1, 1, vec!["1", "2", "3", "4", "x", "5", "6", "7", "8", "9"])
        );
        // Four on either side stay out.
        let mut hunks = [hunk(5, 5, &[" 5", "-x", "+6", " 7"])];
        assert!(!close(&mut hunks, &numbered(11), false));
        assert_eq!(shape(&hunks[0]), (5, 5, vec!["5", "x", "6", "7"]));
        assert!(close(&mut hunks, &numbered(7), false), "it ends there");
        assert!(
            !wanted(&[hunk(6, 6, &["-x", "+6"])], 1),
            "no context after it and none due above"
        );
    }

    #[test]
    fn a_side_without_lines_begins_with_the_added_ones() {
        // No context: line 3 of the old file is gone; new lines 1 and 2 precede, 3 and 4 follow.
        let mut hunks = [hunk(3, 2, &["-gone"])];
        assert!(wanted(&hunks, 0));
        let _ = close(&mut hunks, "a\nb\nc\nd", false);
        assert_eq!(shape(&hunks[0]), (1, 1, vec!["a", "b", "gone", "c", "d"]));
        assert!(hunks[0].lines[4].no_newline && !hunks[0].lines[3].no_newline);
        // Only below: the old side's start is the removed line itself.
        let mut hunks = [hunk(9, 8, &["-gone"])];
        let _ = close(&mut hunks, &numbered(10), false);
        assert_eq!(shape(&hunks[0]), (9, 9, vec!["gone", "9", "10"]));
        // A line added with none removed: the old side had no line there.
        let mut hunks = [hunk(8, 9, &["+9"])];
        let _ = close(&mut hunks, &numbered(10), false);
        assert_eq!(shape(&hunks[0]), (9, 9, vec!["9", "10"]));
    }

    #[test]
    fn another_file_adds_nothing() {
        let before = hunk(2, 2, &["-x", "+other"]);
        let mut hunks = [before.clone()];
        let _ = close(&mut hunks, &numbered(3), false);
        assert_eq!(hunks[0], before);
        let mut hunks = [hunk(2, 2, &["-x", "+ 2 "])];
        let _ = close(&mut hunks, &numbered(3), true);
        assert_eq!(hunks[0].lines.len(), 4, "spacing aside it is the file");
    }

    #[test]
    fn batched_blobs_come_back_in_order() {
        let out = b"aaa blob 3\nx\ny\nbbb missing\nccc blob 0\n\n";
        assert_eq!(blobs(out), [Some(b"x\ny".as_slice()), None, Some(b"".as_slice())]);
        assert!(blobs(b"").is_empty());
    }
}
