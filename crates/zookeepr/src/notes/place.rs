//! The lines of a note: what is kept of them when it is made, and where they are later ([`Quote`]). Pure.

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::notes::Note;
use zookeepr_proto::quote::{MAX_CODE_LINES, Quote};

fn lines(content: &str) -> Vec<Option<&str>> {
    content.split_terminator('\n').map(Some).collect()
}

/// The lines `first..=last` (from 1) of `content`, as a note keeps them.
///
/// # Errors
/// `bad_request` when the file has no such lines.
pub fn quote(content: &str, first: u32, last: u32) -> Result<Quote, ErrorBody> {
    let lines = lines(content);
    if first == 0 || last < first || last as usize > lines.len() {
        return Err(ErrorBody::bad_request(format!(
            "there are no lines {first}-{last}: the file has {}",
            lines.len()
        )));
    }
    Ok(Quote::of(&lines, first, last, true))
}

/// Where the lines are that read `said` to who writes about them, and what is kept of them: that alone, never what stands
/// there or beside them now, as the file may have changed since he looked. `None` for the place when they are gone.
///
/// # Errors
/// `bad_request` for a range or a quote that cannot be one of a file.
pub fn meant(content: &str, first: u32, last: u32, said: &Quote) -> Result<(Quote, Option<(u32, u32)>), ErrorBody> {
    let long = |lines: &[String]| lines.iter().any(|line| line.contains('\n'));
    let range = (last.saturating_sub(first) as usize + 1).min(MAX_CODE_LINES);
    if first == 0
        || last < first
        || said.code.is_empty()
        || said.code.len() > range
        || long(&said.code)
        || said.before.len() + said.after.len() > MAX_CODE_LINES
    {
        return Err(ErrorBody::bad_request("the quote is not of these lines"));
    }
    let lines = lines(content);
    let mut said = Quote::cut(said);
    let at = said.find(first, last, &lines);
    if let Some((first, last)) = at {
        // Who sees a part of a file does not know whether the code stands in it once.
        said.alone |= said.is_whole(first, last, &lines) && Quote::of(&lines, first, last, true).alone;
    }
    Ok((said, at))
}

/// Where the lines of `note` are in `content` now; `None` when their text is not there.
#[must_use]
pub fn now(note: &Note, content: &str) -> Option<(u32, u32)> {
    note.quote.find(note.first, note.last, &lines(content))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_is_of_the_file() {
        for (first, last) in [(0, 1), (2, 1), (1, 3)] {
            assert!(quote("a\nb", first, last).is_err(), "{first}-{last}");
        }
        assert_eq!(quote("a\nx\r\ny\nb\n", 2, 3).unwrap().code, ["x", "y"]);
    }

    #[test]
    fn a_note_is_on_the_lines_its_writer_saw() {
        let was = "one\ntwo words\nthree\n";
        let said = quote(was, 2, 2).unwrap();
        let (now, at) = meant("new\none\ntwo words\nthree\n", 2, 2, &said).unwrap();
        assert_eq!((now, at), (said.clone(), Some((3, 3))), "with what he saw");
        let (kept, at) = meant("one\n", 2, 2, &said).unwrap();
        assert_eq!(
            (kept, at),
            (said, None),
            "gone: with the words it had, though the file is shorter"
        );
        let bad = |code: &[&str], first, last| {
            let code = code.iter().map(|line| (*line).to_owned()).collect();
            meant(
                was,
                first,
                last,
                &Quote {
                    code,
                    ..Quote::default()
                },
            )
            .is_err()
        };
        assert!(
            bad(&[], 1, 1) && bad(&["a", "b"], 1, 1) && bad(&["a\nb"], 1, 1) && bad(&["a"], 0, 1) && bad(&["a"], 2, 1)
        );
    }
}
