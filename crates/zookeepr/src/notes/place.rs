//! The lines of a note: what is kept of them when it is made, and where they are later, found again by their text
//! nearest to where they were. Pure.

use zookeepr_proto::error::ErrorBody;

/// How many of a note's lines are kept, and how many characters of each.
pub const MAX_CODE_LINES: usize = 50;
pub const MAX_CODE_CHARS: usize = 500;

/// A line as it is kept and compared.
fn cut(line: &str) -> &str {
    let line = line.strip_suffix('\r').unwrap_or(line);
    line.char_indices()
        .nth(MAX_CODE_CHARS)
        .map_or(line, |(end, _)| &line[..end])
}

/// The lines `first..=last` (from 1) of `content`, as a note keeps them.
///
/// # Errors
/// `bad_request` when the file has no such lines.
pub fn code(content: &str, first: u32, last: u32) -> Result<Vec<String>, ErrorBody> {
    let count = content.split_terminator('\n').count();
    if first == 0 || last < first || last as usize > count {
        return Err(ErrorBody::bad_request(format!(
            "there are no lines {first}-{last}: the file has {count}"
        )));
    }
    let kept = (last - first + 1).min(MAX_CODE_LINES as u32) as usize;
    let lines = content.split_terminator('\n').skip(first as usize - 1).take(kept);
    Ok(lines.map(|line| cut(line).to_owned()).collect())
}

/// Where the lines of a note made at `first..=last` are in `content` now; `None` when their text is not there.
#[must_use]
pub fn now(code: &[String], first: u32, last: u32, content: &str) -> Option<(u32, u32)> {
    let lines: Vec<&str> = content.split_terminator('\n').map(cut).collect();
    let was = first.saturating_sub(1) as usize;
    let at = lines
        .windows(code.len().max(1))
        .enumerate()
        .filter(|(_, window)| !code.is_empty() && window.iter().zip(code).all(|(line, kept)| line == kept))
        .map(|(at, _)| at)
        .min_by_key(|at| at.abs_diff(was))?;
    let start = u32::try_from(at + 1).ok()?;
    let end = start.saturating_add(last.saturating_sub(first));
    Some((start, end.min(u32::try_from(lines.len()).unwrap_or(u32::MAX))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_found_again_nearest_to_where_they_were() {
        let kept = code("a\nx\r\ny\nb\n", 2, 3).unwrap();
        assert_eq!(kept, ["x", "y"]);
        assert_eq!(now(&kept, 2, 3, "x\ny\nq\nx\ny\n"), Some((1, 2)));
        assert_eq!(now(&kept, 4, 5, "x\ny\nq\nx\ny\n"), Some((4, 5)));
        assert_eq!(now(&kept, 2, 3, "x\nz\ny\n"), None, "split up");
        assert_eq!(now(&kept, 2, 3, ""), None);
        assert_eq!(now(&[], 1, 1, "a\n"), None);
    }

    #[test]
    fn a_range_is_of_the_file_and_only_its_start_is_kept() {
        for (first, last) in [(0, 1), (2, 1), (1, 3)] {
            assert!(code("a\nb", first, last).is_err(), "{first}-{last}");
        }
        let long: String = (1..=80).map(|n| format!("{n}{}\n", "é".repeat(600))).collect();
        let kept = code(&long, 1, 80).unwrap();
        assert_eq!((kept.len(), kept[0].chars().count()), (MAX_CODE_LINES, MAX_CODE_CHARS));
        assert_eq!(now(&kept, 1, 80, &long), Some((1, 80)));
    }
}
