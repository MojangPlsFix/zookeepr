//! The text of `git diff -p`: one section per file (two where its kind changed), in the order of the `--raw` records,
//! with its hunks. An older git records a file that only looks changed and gives it none, so a section says whose it is. A moved line is known by the colour git gave it in a second run, whose lines answer to these one for
//! one; only the first escape of a line is read, which is git's own, so text with escapes in it is text. Pure.

use zookeepr_proto::files::{DiffLine, Hunk, LineEnding, LineKind};

use crate::git::porcelain::unquote_c;

/// The colours the second run is given, and how git writes them at the start of a moved line.
pub const COLORS: [&str; 9] = [
    "color.diff.context=normal",
    "color.diff.meta=normal",
    "color.diff.frag=normal",
    "color.diff.func=normal",
    "color.diff.commit=normal",
    "color.diff.old=red",
    "color.diff.new=green",
    "color.diff.oldMoved=magenta",
    "color.diff.newMoved=cyan",
];
const MOVED: [&str; 2] = ["\x1b[35m", "\x1b[36m"];

/// What a line costs in an answer beside its text.
const LINE_COST: usize = 48;

/// One section.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Section {
    pub hunks: Vec<Hunk>,
    pub binary: bool,
    /// Not all of its lines are here.
    pub more: bool,
    /// The last hunk goes to the end of the file.
    pub ended: bool,
    /// What the line that begins it says after `diff --git `: the two names.
    pub name: String,
}

impl Section {
    /// Whether it is the section of the file `path`, by its new name (of a deleted one, its only name).
    #[must_use]
    pub fn names(&self, path: &str) -> bool {
        let Some(before) = self.name.strip_suffix(path) else {
            // A name git has to quote, or the path of an unmerged file alone.
            let quoted = self.name.rfind(" \"b/").map(|at| &self.name.as_bytes()[at + 1..]);
            return quoted.is_some_and(|name| unquote_c(name).strip_prefix("b/") == Some(path));
        };
        before.is_empty() || before.ends_with(" b/")
    }
}

/// The names of a line that [`starts_section`].
fn names_of(line: &str) -> &str {
    ["diff --git ", "diff --cc ", "* Unmerged path "]
        .iter()
        .find_map(|start| line.strip_prefix(start))
        .unwrap_or(line)
}

/// What may still be answered: of one file, and of all of them, in bytes of text and [`LINE_COST`] a line.
#[derive(Debug, Clone, Copy)]
pub struct Budget {
    pub file: usize,
    pub answer: usize,
}

/// `@@ -a[,n] +b[,m] @@[ title]` → the two starts, the two lengths and the title.
fn header(line: &str) -> Option<(u32, u32, u32, u32, &str)> {
    let rest = line.strip_prefix("@@ -")?;
    let (ranges, title) = rest.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let range = |range: &str| match range.split_once(',') {
        Some((start, len)) => Some((start.parse().ok()?, len.parse().ok()?)),
        None => Some((range.parse().ok()?, 1)),
    };
    let ((old_start, old_len), (new_start, new_len)) = (range(old)?, range(new)?);
    Some((
        old_start,
        new_start,
        old_len,
        new_len,
        title.strip_prefix(' ').unwrap_or(""),
    ))
}

/// Where a section begins: also the forms of an unmerged path, so that every record has its one.
fn starts_section(line: &str) -> bool {
    line.starts_with("diff --git ") || line.starts_with("diff --cc ") || line.starts_with("* Unmerged path ")
}

/// The sections of `patch`. `colored` is the same patch with colours, or empty; `budget` is spent as lines are kept.
#[must_use]
pub fn sections(patch: &str, colored: &str, budget: &mut Budget) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    let mut marks = colored.split('\n');
    // Lines of the hunk still to come, old and new; and what of the file's share is left.
    let (mut old, mut new) = (0u32, 0u32);
    let mut file = budget.file;
    // Whether the line before was kept, for the note that it has no line ending.
    let mut kept = false;
    for line in patch.split_terminator('\n') {
        let mark = marks.next().unwrap_or("");
        if line.starts_with('\\') {
            if kept
                && let Some(last) = sections
                    .last_mut()
                    .and_then(|section| section.hunks.last_mut())
                    .and_then(|hunk| hunk.lines.last_mut())
            {
                last.no_newline = true;
            }
            continue;
        }
        kept = false;
        if old == 0 && new == 0 {
            if starts_section(line) {
                sections.push(Section {
                    name: names_of(line).to_owned(),
                    ..Section::default()
                });
                file = budget.file;
            }
            let Some(section) = sections.last_mut() else { continue };
            if let Some((old_start, new_start, old_len, new_len, title)) = header(line) {
                (old, new) = (old_len, new_len);
                if !section.more {
                    section.hunks.push(Hunk {
                        old_start,
                        new_start,
                        title: title.to_owned(),
                        lines: Vec::new(),
                    });
                }
            } else if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
                section.binary = true;
            }
            continue;
        }
        let kind = match line.bytes().next() {
            Some(b'+') => LineKind::Added,
            Some(b'-') => LineKind::Removed,
            _ => LineKind::Same,
        };
        if kind != LineKind::Added {
            old = old.saturating_sub(1);
        }
        if kind != LineKind::Removed {
            new = new.saturating_sub(1);
        }
        let Some(section) = sections.last_mut() else { continue };
        let text = line.get(1..).unwrap_or("");
        let text = text.strip_suffix('\r').unwrap_or(text);
        let cost = text.len() + LINE_COST;
        if section.more || cost > file || cost > budget.answer {
            section.more = true;
            continue;
        }
        file -= cost;
        budget.answer -= cost;
        if let Some(hunk) = section.hunks.last_mut() {
            hunk.lines.push(DiffLine {
                kind,
                text: text.to_owned(),
                moved: kind != LineKind::Same && MOVED.iter().any(|code| mark.starts_with(code)),
                no_newline: false,
            });
            kept = true;
        }
    }
    for section in &mut sections {
        section.hunks.retain(|hunk| !hunk.lines.is_empty());
    }
    sections
}

/// How the lines of one side end, from how many end in CR LF and how many in LF alone.
fn ending(crlf: usize, lf: usize) -> LineEnding {
    match (crlf, lf) {
        (0, _) => LineEnding::Lf,
        (_, 0) => LineEnding::Crlf,
        _ => LineEnding::Mixed,
    }
}

/// The line endings of the old and the new side of each section of `patch`, which shows every line of its files, and
/// whether the newline at the file's end is all that changed.
#[must_use]
pub fn endings(patch: &str) -> Vec<(LineEnding, LineEnding, bool)> {
    // Per section: CR LF and LF alone, old then new.
    let mut counts: Vec<[usize; 4]> = Vec::new();
    // Per section: its removed and added lines, each with whether a newline is missing.
    let mut changed: Vec<[Vec<(&str, bool)>; 2]> = Vec::new();
    let (mut old, mut new) = (0u32, 0u32);
    let mut lines = patch.split_terminator('\n').peekable();
    while let Some(line) = lines.next() {
        if old == 0 && new == 0 {
            if starts_section(line) {
                counts.push([0; 4]);
                changed.push(Default::default());
            } else if let Some((_, _, old_len, new_len, _)) = header(line) {
                (old, new) = (old_len, new_len);
            }
            continue;
        }
        if line.starts_with('\\') {
            continue;
        }
        let (in_old, in_new) = (!line.starts_with('+'), !line.starts_with('-'));
        old = old.saturating_sub(u32::from(in_old));
        new = new.saturating_sub(u32::from(in_new));
        let bare = lines.peek().is_some_and(|next| next.starts_with('\\'));
        if in_old != in_new
            && let Some(changed) = changed.last_mut()
        {
            // Two of a side tell that more than the newline changed; no need for more.
            let side = &mut changed[usize::from(in_new)];
            if side.len() < 2 {
                side.push((line.get(1..).unwrap_or(""), bare));
            }
        }
        // The last line of a file without a line ending has none to count.
        if bare {
            continue;
        }
        let at = usize::from(!line.ends_with('\r'));
        if let Some(counts) = counts.last_mut() {
            counts[at] += usize::from(in_old);
            counts[2 + at] += usize::from(in_new);
        }
    }
    counts
        .into_iter()
        .zip(changed)
        .map(|([old_crlf, old_lf, new_crlf, new_lf], [removed, added])| {
            let newline = matches!((&removed[..], &added[..]), ([old], [new]) if old.0 == new.0 && old.1 != new.1);
            (ending(old_crlf, old_lf), ending(new_crlf, new_lf), newline)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newline_at_the_end_alone_is_told_apart_from_other_changes() {
        let section = |body: &str| format!("diff --git a/f b/f\n@@ -1,9 +1,9 @@\n{body}");
        let alone = |body: &str| endings(&section(body))[0].2;
        assert!(alone(" a\n-b\n+b\n\\ No newline at end of file\n"));
        assert!(alone(" a\n-b\n\\ No newline at end of file\n+b\n"));
        // Two lines that swapped their endings leave the file's counts alike, and are no newline at the end.
        assert!(!alone("-a\r\n-b\n+a\n+b\r\n"));
        assert!(!alone("-a\n+b\n\\ No newline at end of file\n"));
    }

    #[test]
    fn a_section_is_of_the_file_its_line_names() {
        let named = |name: &str, path: &str| {
            Section {
                name: name.into(),
                ..Section::default()
            }
            .names(path)
        };
        assert!(named("a/x b/y b/x b/y", "x b/y"));
        assert!(named("a/old b/new", "new"));
        assert!(!named("a/new b/newer", "new"));
        assert!(!named("a/b/x b/b/x", "a/b/x"));
        assert!(named("\"a/t\\tb\" \"b/t\\tb\"", "t\tb"));
        assert!(named("a/o \"b/\\303\\251\"", "é"));
        assert!(named("u", "u"), "an unmerged path");
    }

    const ROOMY: Budget = Budget {
        file: 1 << 20,
        answer: 1 << 20,
    };

    fn line(kind: LineKind, text: &str, moved: bool) -> DiffLine {
        DiffLine {
            kind,
            text: text.to_owned(),
            moved,
            no_newline: false,
        }
    }

    /// A file's own lines may look like headers, hunks and escapes; the counts of the hunk decide.
    #[test]
    fn lines_are_text_whatever_they_say() {
        let patch = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -7,3 +7,3 @@ fn main() {\n \
                     diff --git a/y b/y\n-@@ -1 +1 @@\n--- a/x\n+\x1b[36m+not moved\r\n+last\n\\ No newline at end of file\n";
        let colored =
            "\n\n\n\n\n\n\x1b[31m-@@\n\x1b[35m--- a/x\x1b[m\n\x1b[32m+\x1b[36m+not moved\n\x1b[36m+last\x1b[m\n";
        // The old side has three lines, the new one three: context, two removed, two added.
        let found = sections(patch, colored, &mut ROOMY.clone());
        assert_eq!(found.len(), 1);
        let hunk = &found[0].hunks[0];
        assert_eq!(
            (hunk.old_start, hunk.new_start, hunk.title.as_str()),
            (7, 7, "fn main() {")
        );
        let mut last = line(LineKind::Added, "last", true);
        last.no_newline = true;
        assert_eq!(
            hunk.lines,
            [
                line(LineKind::Same, "diff --git a/y b/y", false),
                line(LineKind::Removed, "@@ -1 +1 @@", false),
                line(LineKind::Removed, "-- a/x", true),
                line(LineKind::Added, "\x1b[36m+not moved", false),
                last,
            ]
        );
    }

    #[test]
    fn binary_files_and_sections_without_hunks() {
        let patch = "diff --git a/p b/p\nBinary files a/p and b/p differ\ndiff --git a/m b/m\nold mode 100644\n\
                     new mode 100755\ndiff --git a/t b/t\ndeleted file mode 120000\n@@ -1 +0,0 @@\n-x\n\
                     \\ No newline at end of file\ndiff --git a/t b/t\nnew file mode 100644\n@@ -0,0 +1 @@\n+y\n";
        let found = sections(patch, "", &mut ROOMY.clone());
        assert_eq!(found.len(), 4);
        assert!(found[0].binary && found[0].hunks.is_empty());
        assert!(found[1].hunks.is_empty() && !found[1].binary && found[1].names("m"));
        assert!(found[2].hunks[0].lines[0].no_newline);
        assert_eq!(found[3].hunks[0].lines[0].text, "y");
    }

    /// Too much of one file leaves the next ones their share; too much in all leaves them none.
    #[test]
    fn the_answer_is_bounded() {
        let big = format!("diff --git a/a b/a\n@@ -0,0 +1,3 @@\n+1\n+{}\n+3\n", "x".repeat(200));
        let patch = format!("{big}diff --git a/b b/b\n@@ -0,0 +1 @@\n+b\n");
        let found = sections(
            &patch,
            "",
            &mut Budget {
                file: 150,
                answer: 1000,
            },
        );
        assert_eq!(found[0].hunks[0].lines.len(), 1, "nothing after the line left out");
        assert!(found[0].more);
        assert!(!found[1].more && found[1].hunks[0].lines.len() == 1);
        let mut budget = Budget { file: 1000, answer: 50 };
        let found = sections(&patch, "", &mut budget);
        assert!(found[1].more && found[1].hunks.is_empty());
    }

    #[test]
    fn endings_of_both_sides() {
        let patch = "diff --git a/x b/x\n@@ -1,2 +1,2 @@\n-a\n-b\n+a\r\n+b\r\ndiff --git a/y b/y\n\
                     @@ -1,3 +1,3 @@\n c\r\n-d\n+d\r\n e\n\\ No newline at end of file\n";
        assert_eq!(
            endings(patch)
                .into_iter()
                .map(|(old, new, _)| (old, new))
                .collect::<Vec<_>>(),
            [
                (LineEnding::Lf, LineEnding::Crlf),
                (LineEnding::Mixed, LineEnding::Crlf)
            ]
        );
    }
}
