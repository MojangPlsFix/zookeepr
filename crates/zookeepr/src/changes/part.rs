//! The patch of some lines of a file, made from git's own of the whole file, in its bytes: what `git apply --cached`
//! puts into the index, or with `--reverse` takes out of it. A line not asked for stays as the index has it: a removal
//! is context when staging and gone when unstaging, an addition the other way round. Pure.

use std::collections::HashSet;

use zookeepr_proto::files::Block;

/// Which way the patch is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// Onto the index, which has the old side.
    Stage,
    /// In reverse onto the index, which has the new side.
    Unstage,
}

/// Why no patch is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The blocks name no changed line.
    Nothing,
    /// The lines around those asked for also differ in ways the view left out.
    Hidden,
    /// git has no lines of it: binary, a link, a submodule.
    Whole,
}

/// A line of a hunk: ` `, `+` or `-`, its bytes without the newline, and whether it has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Line<'a> {
    tag: u8,
    text: &'a [u8],
    bare: bool,
}

struct Hunk<'a> {
    old_start: u32,
    new_start: u32,
    lines: Vec<Line<'a>>,
}

#[derive(Default)]
struct File<'a> {
    /// `new file mode …` or `deleted file mode …`.
    created: Option<&'a [u8]>,
    deleted: Option<&'a [u8]>,
    /// The names of `---` and `+++`, `/dev/null` for a side without the file.
    old_name: &'a [u8],
    new_name: &'a [u8],
    hunks: Vec<Hunk<'a>>,
}

/// The numbers of one side that `ranges` name.
fn holds(ranges: impl Iterator<Item = Option<(u32, u32)>>, number: u32) -> bool {
    ranges.flatten().any(|(first, last)| (first..=last).contains(&number))
}

/// `@@ -a[,n] +b[,m] @@…` → `(a, n, b, m)`.
fn header(line: &[u8]) -> Option<(u32, u32, u32, u32)> {
    let text = std::str::from_utf8(line.strip_prefix(b"@@ -")?.split(|&b| b == b'@').next()?).ok()?;
    let (old, new) = text.trim_end().split_once(" +")?;
    let range = |range: &str| match range.split_once(',') {
        Some((start, len)) => Some((start.parse().ok()?, len.parse().ok()?)),
        None => Some((range.parse().ok()?, 1)),
    };
    let ((old, old_len), (new, new_len)) = (range(old)?, range(new)?);
    Some((old, old_len, new, new_len))
}

/// The one file of `patch`; [`Refused::Whole`] for what has no lines to choose from.
fn read(patch: &[u8]) -> Result<File<'_>, Refused> {
    let mut file = File::default();
    let (mut old, mut new) = (0u32, 0u32);
    let mut sections = 0;
    for line in patch.split_inclusive(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        if line.starts_with(b"\\") {
            if let Some(last) = file.hunks.last_mut().and_then(|hunk| hunk.lines.last_mut()) {
                last.bare = true;
            }
            continue;
        }
        if old > 0 || new > 0 {
            let tag = line.first().copied().unwrap_or(b' ');
            old = old.saturating_sub(u32::from(tag != b'+'));
            new = new.saturating_sub(u32::from(tag != b'-'));
            if let Some(hunk) = file.hunks.last_mut() {
                let text = line.get(1..).unwrap_or_default();
                hunk.lines.push(Line { tag, text, bare: false });
            }
            continue;
        }
        if line.starts_with(b"diff --git ") {
            sections += 1;
        } else if let Some((old_start, old_len, new_start, new_len)) = header(line) {
            (old, new) = (old_len, new_len);
            file.hunks.push(Hunk {
                old_start,
                new_start,
                lines: Vec::new(),
            });
        } else if line.starts_with(b"new file mode ") {
            file.created = Some(line);
        } else if line.starts_with(b"deleted file mode ") {
            file.deleted = Some(line);
        } else if let Some(name) = line.strip_prefix(b"--- ") {
            file.old_name = name;
        } else if let Some(name) = line.strip_prefix(b"+++ ") {
            file.new_name = name;
        }
    }
    let special =
        |mode: Option<&[u8]>| mode.is_some_and(|mode| mode.ends_with(b" 120000") || mode.ends_with(b" 160000"));
    // Two sections: a file that became a link. No hunk: binary, or nothing but its name or mode changed.
    if sections != 1 || file.hunks.is_empty() || special(file.created) || special(file.deleted) {
        return Err(Refused::Whole);
    }
    Ok(file)
}

/// The changed lines of `file`: old numbers removed, new ones added.
fn changed(file: &File<'_>) -> (HashSet<u32>, HashSet<u32>) {
    let (mut removed, mut added) = (HashSet::new(), HashSet::new());
    for hunk in &file.hunks {
        let (mut old, mut new) = (hunk.old_start, hunk.new_start);
        for line in &hunk.lines {
            if line.tag == b'-' {
                removed.insert(old);
            } else if line.tag == b'+' {
                added.insert(new);
            }
            old += u32::from(line.tag != b'+');
            new += u32::from(line.tag != b'-');
        }
    }
    (removed, added)
}

/// The removed and the added line of `hunk` that differ in the newline at the file's end alone: a view that ignores
/// line endings shows them as one unchanged line, and nothing stands in another place for it. The line without the
/// newline is the last of its side; of the lines with the same text on the other side it is one that `shown`, that view,
/// has no change in. The two come to stand beside each other, with the lines around them that the view has around the one: git
/// has all removed lines before all added ones, and a line taken alone would land behind it.
fn newline_alone(hunk: &mut Hunk<'_>, shown: &(HashSet<u32>, HashSet<u32>)) -> Option<[usize; 2]> {
    let (mut old, mut new) = (hunk.old_start, hunk.new_start);
    let mut unseen = Vec::new();
    for (at, line) in hunk.lines.iter().enumerate() {
        let seen = match line.tag {
            b'-' => shown.0.contains(&old),
            b'+' => shown.1.contains(&new),
            _ => true,
        };
        if !seen {
            unseen.push((at, line));
        }
        old += u32::from(line.tag != b'+');
        new += u32::from(line.tag != b'-');
    }
    let &(at, bare) = unseen.iter().find(|(_, line)| line.bare)?;
    let bare_tag = bare.tag;
    let same = |(_, line): &&(usize, &Line<'_>)| line.tag != bare.tag && line.text == bare.text;
    let &(other, _) = unseen.iter().rfind(same)?;
    let (first, last) = (at.min(other), at.max(other));
    // Over an unchanged line the two are no pair: git holds other lines for the same than that view.
    if hunk.lines[first..last].iter().any(|line| line.tag == b' ') {
        return None;
    }
    // Before the first of the two are removed lines alone, and no unchanged one follows the last line of a side.
    let mut run: Vec<_> = (first..).zip(hunk.lines[first..].iter().copied()).collect();
    run.sort_by_key(|(place, line)| {
        let own = if line.tag == bare_tag { at } else { other };
        // Before the two, one of them, behind them.
        place.cmp(&own)
    });
    let two = first + run.iter().position(|(place, _)| [at, other].contains(place))?;
    for (to, (_, line)) in hunk.lines[first..].iter_mut().zip(run) {
        *to = line;
    }
    Some([two, two + 1])
}

/// The lines of `hunk` as the patch has them for `way`, and whether one of them changes anything. A removed or added
/// line must be one `shown` has too, once the hunk is touched.
fn choose<'a>(
    hunk: &mut Hunk<'a>,
    blocks: &[Block],
    way: Way,
    shown: &(HashSet<u32>, HashSet<u32>),
) -> Result<Option<Vec<Line<'a>>>, Refused> {
    let (mut old, mut new) = (hunk.old_start, hunk.new_start);
    let (mut lines, mut chosen, mut hidden) = (Vec::with_capacity(hunk.lines.len()), false, false);
    let same = newline_alone(hunk, shown);
    for (at, &line) in hunk.lines.iter().enumerate() {
        let context = Line { tag: b' ', ..line };
        let ends = same.is_some_and(|same| same.contains(&at));
        match line.tag {
            b'-' => {
                hidden |= !ends && !shown.0.contains(&old);
                if holds(blocks.iter().map(|b| b.old), old) {
                    chosen = true;
                    lines.push(line);
                } else if way == Way::Stage {
                    lines.push(context);
                }
                old += 1;
            }
            b'+' => {
                hidden |= !ends && !shown.1.contains(&new);
                if holds(blocks.iter().map(|b| b.new), new) {
                    chosen = true;
                    lines.push(line);
                } else if way == Way::Unstage {
                    lines.push(context);
                }
                new += 1;
            }
            _ => {
                lines.push(line);
                old += 1;
                new += 1;
            }
        }
    }
    match (chosen, hidden) {
        (false, _) => Ok(None),
        (true, true) => Err(Refused::Hidden),
        (true, false) => Ok(Some(lines)),
    }
}

/// Only the last line of a side can lack its newline: one that no longer is the last gets it, and one that is the last
/// of one side alone stands once as removed and once as added.
fn settle_ends(lines: Vec<Line<'_>>) -> Vec<Line<'_>> {
    let last_old = lines.iter().rposition(|line| line.tag != b'+');
    let last_new = lines.iter().rposition(|line| line.tag != b'-');
    let mut settled = Vec::with_capacity(lines.len() + 1);
    for (at, mut line) in lines.into_iter().enumerate() {
        if line.bare {
            let (old, new) = (Some(at) == last_old, Some(at) == last_new);
            match line.tag {
                b'-' => line.bare = old,
                b'+' => line.bare = new,
                _ if old != new => {
                    settled.push(Line {
                        tag: b'-',
                        bare: old,
                        ..line
                    });
                    line.tag = b'+';
                    line.bare = new;
                }
                _ => line.bare = old,
            }
        }
        settled.push(line);
    }
    settled
}

/// `name` of `---` or `+++` for the other side: `a/x` ↔ `b/x`, also quoted.
fn other_side(name: &[u8], from: u8, to: u8) -> Vec<u8> {
    let mut other = name.to_vec();
    let at = usize::from(other.first() == Some(&b'"'));
    if other.get(at..at + 2) == Some(&[from, b'/']) {
        other[at] = to;
    }
    other
}

/// The names of the patch's two sides. `whole` keeps a side without the file; else the file is on both.
fn names(file: &File<'_>, creates: bool, deletes: bool) -> (Vec<u8>, Vec<u8>) {
    let old = if file.created.is_some() {
        other_side(file.new_name, b'b', b'a')
    } else if file.deleted.is_some() {
        file.old_name.to_vec()
    } else {
        // A renamed file keeps its new name: its lines move, the rename stays where it is.
        other_side(file.new_name, b'b', b'a')
    };
    let new = if file.deleted.is_some() {
        other_side(file.old_name, b'a', b'b')
    } else {
        file.new_name.to_vec()
    };
    let null = b"/dev/null".to_vec();
    (
        if creates { null.clone() } else { old },
        if deletes { null } else { new },
    )
}

fn push_line(patch: &mut Vec<u8>, parts: &[&[u8]]) {
    for part in parts {
        patch.extend_from_slice(part);
    }
    patch.push(b'\n');
}

/// The patch of the lines `blocks` name, from `truth`, git's patch of the whole difference of one file, for
/// `git apply --cached` (and `--reverse` for [`Way::Unstage`]). `shown` is the patch as the view made it, without the
/// differences it leaves out: where `truth` has more around a chosen line, nothing is made.
///
/// # Errors
/// [`Refused`].
pub fn build(truth: &[u8], shown: &[u8], blocks: &[Block], way: Way) -> Result<Vec<u8>, Refused> {
    let mut file = read(truth)?;
    let shown = read(shown).map(|file| changed(&file)).unwrap_or_default();
    // Without the endings git may take other lines for the ones that stayed: what is asked for has to be a change in both, or
    // a part of it would be left out.
    let exact = changed(&file);
    let left_out = |side: fn(&Block) -> Option<(u32, u32)>, shown: &HashSet<u32>, exact: &HashSet<u32>| {
        shown
            .difference(exact)
            .any(|&number| holds(blocks.iter().map(side), number))
    };
    if left_out(|b| b.old, &shown.0, &exact.0) || left_out(|b| b.new, &shown.1, &exact.1) {
        return Err(Refused::Hidden);
    }
    let mut hunks = Vec::new();
    let mut all = std::mem::take(&mut file.hunks);
    for hunk in &mut all {
        if let Some(lines) = choose(hunk, blocks, way, &shown)? {
            hunks.push((&*hunk, settle_ends(lines)));
        }
    }
    if hunks.is_empty() {
        return Err(Refused::Nothing);
    }
    // The file stays absent on a side only if the patch still has no line of it.
    let has = |tag: u8| hunks.iter().any(|(_, lines)| lines.iter().any(|line| line.tag != tag));
    let creates = file.created.is_some() && !has(b'+');
    let deletes = file.deleted.is_some() && !has(b'-');
    let (old, new) = names(&file, creates, deletes);
    // `diff --git` names the file also on the side that does not have it; its lines end without the tab of `---`.
    let named = |name: &[u8], other: &[u8], from, to| {
        let name = if name == b"/dev/null" {
            other_side(other, from, to)
        } else {
            name.to_vec()
        };
        name.strip_suffix(b"\t").map_or_else(|| name.clone(), <[u8]>::to_vec)
    };
    let mut patch = Vec::new();
    push_line(
        &mut patch,
        &[
            b"diff --git ",
            &named(&old, &new, b'b', b'a'),
            b" ",
            &named(&new, &old, b'a', b'b'),
        ],
    );
    if let Some(mode) = file
        .created
        .filter(|_| creates)
        .or_else(|| file.deleted.filter(|_| deletes))
    {
        push_line(&mut patch, &[mode]);
    }
    push_line(&mut patch, &[b"--- ", &old]);
    push_line(&mut patch, &[b"+++ ", &new]);
    // How many lines the patch's earlier hunks add.
    let mut shift = 0i64;
    for (hunk, lines) in hunks {
        let old_len = lines.iter().filter(|line| line.tag != b'+').count() as i64;
        let new_len = lines.iter().filter(|line| line.tag != b'-').count() as i64;
        // A side without lines names the line before; the side the index has keeps git's own numbers.
        let first = |start: u32, len: i64| i64::from(start) + i64::from(len == 0);
        let (old_first, new_first) = match way {
            Way::Stage => {
                let old = first(
                    hunk.old_start,
                    hunk.lines.iter().filter(|l| l.tag != b'+').count() as i64,
                );
                (old, old + shift)
            }
            Way::Unstage => {
                let new = first(
                    hunk.new_start,
                    hunk.lines.iter().filter(|l| l.tag != b'-').count() as i64,
                );
                (new - shift, new)
            }
        };
        shift += new_len - old_len;
        let start = |first: i64, len: i64| first - i64::from(len == 0);
        let range = format!(
            "@@ -{},{old_len} +{},{new_len} @@",
            start(old_first, old_len),
            start(new_first, new_len)
        );
        push_line(&mut patch, &[range.as_bytes()]);
        for line in lines {
            push_line(&mut patch, &[&[line.tag], line.text]);
            if line.bare {
                push_line(&mut patch, &[b"\\ No newline at end of file"]);
            }
        }
    }
    Ok(patch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(old: Option<(u32, u32)>, new: Option<(u32, u32)>) -> Block {
        Block { old, new }
    }

    fn built(truth: &str, blocks: &[Block], way: Way) -> Result<String, Refused> {
        build(truth.as_bytes(), truth.as_bytes(), blocks, way).map(|patch| String::from_utf8(patch).unwrap())
    }

    const TWO: &str = "diff --git a/f b/f\nindex 1..2 100644\n--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n\
                       @@ -10,2 +10,3 @@\n j\n+k\n l\n";

    /// The last line lost its newline: the lines beside it go in before it or behind it, as they stand in the view, also when
    /// others read the same.
    #[test]
    fn a_last_line_without_its_newline_keeps_its_place() {
        let head = "diff --git a/f b/f\n--- a/f\n+++ b/f\n";
        let truth = format!("{head}@@ -1,5 +1,4 @@\n a\n-}}\n-b\n-}}\n-c\n+x\n+y\n+}}\n\\ No newline at end of file\n");
        let shown = format!("{head}@@ -1,5 +1,4 @@\n a\n-}}\n-b\n+x\n+y\n }}\n-c\n");
        let made = |block: Block, way: Way| {
            let patch = build(truth.as_bytes(), shown.as_bytes(), &[block], way).unwrap();
            let patch = String::from_utf8(patch).unwrap();
            patch.strip_prefix(head).unwrap().to_owned()
        };
        assert_eq!(
            made(block(None, Some((2, 3))), Way::Stage),
            "@@ -1,5 +1,7 @@\n a\n }\n b\n+x\n+y\n }\n c\n"
        );
        assert_eq!(
            made(block(Some((5, 5)), None), Way::Stage),
            "@@ -1,5 +1,4 @@\n a\n }\n b\n }\n-c\n"
        );
        assert_eq!(
            made(block(Some((3, 3)), None), Way::Unstage),
            "@@ -1,5 +1,4 @@\n a\n-b\n x\n y\n }\n\\ No newline at end of file\n"
        );
        // The last line of before got its newline, and one like it is new behind it.
        let grown = format!("{head}@@ -1,2 +1,4 @@\n a\n-}}\n\\ No newline at end of file\n+}}\n+b\n+}}\n");
        let shown = format!("{head}@@ -1,2 +1,4 @@\n a\n }}\n+b\n+}}\n");
        let patch = build(
            grown.as_bytes(),
            shown.as_bytes(),
            &[block(None, Some((3, 3)))],
            Way::Unstage,
        );
        assert_eq!(
            String::from_utf8(patch.unwrap()).unwrap(),
            format!("{head}@@ -1,3 +1,4 @@\n a\n }}\n+b\n }}\n")
        );
    }

    /// Without the endings git takes other lines for the ones that stayed: no line of such a place is taken alone, and none
    /// is left out without a word.
    #[test]
    fn a_line_that_only_the_view_has_as_changed_is_refused() {
        let head = "diff --git a/f b/f\n--- a/f\n+++ b/f\n";
        // `flask` went behind the last line, which got its newline.
        let moved = "@@ -1,3 +1,3 @@\n django\n+requests\n flask\n-requests\n\\ No newline at end of file\n";
        let seen = "@@ -1,3 +1,3 @@\n django\n-flask\n requests\n+flask\n";
        // The last two of three: the first is another, and the last lost its newline.
        let slid = "@@ -1,3 +1,3 @@\n-b\n-d\n+a\n d\n+d\n\\ No newline at end of file\n";
        let kept = "@@ -1,3 +1,3 @@\n-b\n+a\n d\n d\n\\ No newline at end of file\n";
        for (truth, shown, taken) in [
            (moved, seen, block(Some((2, 2)), None)),
            (moved, seen, block(None, Some((3, 3)))),
            (slid, kept, block(Some((1, 1)), Some((1, 1)))),
        ] {
            let (truth, shown) = (format!("{head}{truth}"), format!("{head}{shown}"));
            for way in [Way::Stage, Way::Unstage] {
                let made = build(truth.as_bytes(), shown.as_bytes(), &[taken], way);
                assert_eq!(made, Err(Refused::Hidden), "{shown}");
            }
        }
    }

    #[test]
    fn a_hunk_alone_and_its_place_after_the_others() {
        let head = "diff --git a/f b/f\n--- a/f\n+++ b/f\n";
        // The second alone: the first did not happen, so it stands where the index has it.
        assert_eq!(
            built(TWO, &[block(None, Some((11, 11)))], Way::Stage).unwrap(),
            format!("{head}@@ -10,2 +10,3 @@\n j\n+k\n l\n")
        );
        // One line of the first: the removal not asked for stays as context, the addition goes.
        assert_eq!(
            built(TWO, &[block(Some((2, 2)), None)], Way::Stage).unwrap(),
            format!("{head}@@ -1,3 +1,2 @@\n a\n-b\n c\n")
        );
        assert_eq!(
            built(
                TWO,
                &[block(None, Some((2, 2))), block(None, Some((11, 11)))],
                Way::Stage
            )
            .unwrap(),
            format!("{head}@@ -1,3 +1,4 @@\n a\n b\n+B\n c\n@@ -10,2 +11,3 @@\n j\n+k\n l\n")
        );
        // Out of the index: the other addition is context there, the removal is not mentioned.
        assert_eq!(
            built(TWO, &[block(Some((2, 2)), None)], Way::Unstage).unwrap(),
            format!("{head}@@ -1,4 +1,3 @@\n a\n-b\n B\n c\n")
        );
        // The index has the new side: the later hunk's old place follows what the earlier one takes out.
        assert_eq!(
            built(
                TWO,
                &[block(None, Some((2, 2))), block(None, Some((11, 11)))],
                Way::Unstage
            )
            .unwrap(),
            format!("{head}@@ -1,2 +1,3 @@\n a\n+B\n c\n@@ -9,2 +10,3 @@\n j\n+k\n l\n")
        );
        assert_eq!(
            built(TWO, &[block(None, Some((1, 1)))], Way::Stage),
            Err(Refused::Nothing)
        );
    }

    #[test]
    fn a_last_line_without_a_newline() {
        let truth = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1,2 @@\n-a\n\\ No newline at end of file\n+a\n+b\n";
        // Only the new line: the old last line needs its newline now.
        assert!(
            built(truth, &[block(None, Some((2, 2)))], Way::Stage)
                .unwrap()
                .ends_with("@@ -1,1 +1,2 @@\n-a\n\\ No newline at end of file\n+a\n+b\n")
        );
        let gone = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n-x\n-y\n+z\n\\ No newline at end of file\n";
        assert!(
            built(gone, &[block(Some((2, 2)), None)], Way::Stage)
                .unwrap()
                .ends_with("@@ -1,2 +1,1 @@\n x\n-y\n")
        );
    }

    #[test]
    fn the_newline_a_view_does_not_show_hides_nothing() {
        let truth = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,3 @@\n\
                     -a\n-b\n\\ No newline at end of file\n+z\n+b\n+c\n";
        let shown = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,3 @@\n-a\n+z\n b\n+c\n";
        let patch = build(
            truth.as_bytes(),
            shown.as_bytes(),
            &[block(None, Some((3, 3)))],
            Way::Stage,
        )
        .unwrap();
        assert!(
            String::from_utf8(patch)
                .unwrap()
                .ends_with("@@ -1,2 +1,3 @@\n a\n-b\n\\ No newline at end of file\n+b\n+c\n")
        );
    }

    #[test]
    fn the_newline_is_of_the_last_lines_even_where_their_text_was_removed_before() {
        // A `}` goes, and the last `}` gets its newline.
        let truth =
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,2 @@\n-}\n a\n-}\n\\ No newline at end of file\n+}\n";
        let shown = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,2 @@\n-}\n a\n }\n";
        let built = build(
            truth.as_bytes(),
            shown.as_bytes(),
            &[block(Some((1, 1)), None)],
            Way::Stage,
        );
        assert!(built.is_ok(), "{built:?}");
    }

    #[test]
    fn a_line_left_out_on_either_side_alone_refuses() {
        let head = "diff --git a/f b/f\n--- a/f\n+++ b/f\n";
        for (truth, shown, wanted) in [
            (
                "@@ -1,2 +1 @@\n-a\n-b\n+B\n",
                "@@ -2 +1 @@\n-b\n+B\n",
                block(Some((2, 2)), None),
            ),
            (
                "@@ -1 +1,2 @@\n-b\n+B\n+x\n",
                "@@ -1 +1 @@\n-b\n+B\n",
                block(None, Some((1, 1))),
            ),
        ] {
            let (truth, shown) = (format!("{head}{truth}"), format!("{head}{shown}"));
            let built = build(truth.as_bytes(), shown.as_bytes(), &[wanted], Way::Stage);
            assert_eq!(built, Err(Refused::Hidden), "{truth}");
        }
    }

    #[test]
    fn only_the_last_line_of_a_side_lacks_its_newline() {
        let lines = |spec: &[(u8, bool)]| -> Vec<Line<'static>> {
            let texts: [&[u8]; 3] = [b"a", b"b", b"c"];
            spec.iter()
                .zip(texts)
                .map(|(&(tag, bare), text)| Line { tag, text, bare })
                .collect()
        };
        let settled = |spec: &[(u8, bool)]| -> Vec<(u8, bool)> {
            settle_ends(lines(spec))
                .iter()
                .map(|line| (line.tag, line.bare))
                .collect()
        };
        // Last of both sides, or of its own: it stays as it is.
        assert_eq!(settled(&[(b' ', true)]), [(b' ', true)]);
        assert_eq!(settled(&[(b'-', true), (b'+', true)]), [(b'-', true), (b'+', true)]);
        assert_eq!(settled(&[(b'+', true), (b'-', false)]), [(b'+', true), (b'-', false)]);
        // No longer the last: it gets its newline.
        assert_eq!(settled(&[(b'-', true), (b'-', false)]), [(b'-', false), (b'-', false)]);
        assert_eq!(settled(&[(b'+', true), (b'+', false)]), [(b'+', false), (b'+', false)]);
        // Unchanged, but the last of one side alone.
        assert_eq!(
            settled(&[(b' ', true), (b'+', false)]),
            [(b'-', true), (b'+', false), (b'+', false)]
        );
        assert_eq!(
            settled(&[(b' ', true), (b'-', false)]),
            [(b'-', false), (b'+', true), (b'-', false)]
        );
    }

    #[test]
    fn a_new_or_gone_file_in_part_is_a_change_of_one() {
        let new =
            "diff --git a/f b/f\nnew file mode 100644\nindex 0..1\n--- /dev/null\n+++ b/f\n@@ -0,0 +1,2 @@\n+a\n+b\n";
        assert_eq!(
            built(new, &[block(None, Some((2, 2)))], Way::Stage).unwrap(),
            "diff --git a/f b/f\nnew file mode 100644\n--- /dev/null\n+++ b/f\n@@ -0,0 +1,1 @@\n+b\n"
        );
        assert_eq!(
            built(new, &[block(None, Some((2, 2)))], Way::Unstage).unwrap(),
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,1 +1,2 @@\n a\n+b\n"
        );
        let gone = "diff --git a/f b/f\ndeleted file mode 100644\n--- a/f\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-a\n-b\n";
        assert_eq!(
            built(gone, &[block(Some((1, 1)), None)], Way::Stage).unwrap(),
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,1 @@\n-a\n b\n"
        );
        assert_eq!(
            built(gone, &[block(Some((1, 2)), None)], Way::Stage).unwrap(),
            "diff --git a/f b/f\ndeleted file mode 100644\n--- a/f\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-a\n-b\n"
        );
        assert_eq!(
            built(gone, &[block(Some((2, 2)), None)], Way::Unstage).unwrap(),
            "diff --git a/f b/f\ndeleted file mode 100644\n--- a/f\n+++ /dev/null\n@@ -1,1 +0,0 @@\n-b\n"
        );
    }

    #[test]
    fn quoted_names_renames_and_bytes() {
        let truth = b"diff --git \"a/o\\tx\" \"b/n\\tx\"\nrename from \"o\\tx\"\nrename to \"n\\tx\"\n\
                      --- \"a/o\\tx\"\n+++ \"b/n\\tx\"\n@@ -1 +1 @@\n-\xff\r\n+\xfe\r\n";
        let patch = build(truth, truth, &[block(Some((1, 1)), Some((1, 1)))], Way::Unstage).unwrap();
        assert_eq!(
            patch,
            b"diff --git \"a/n\\tx\" \"b/n\\tx\"\n--- \"a/n\\tx\"\n+++ \"b/n\\tx\"\n@@ -1,1 +1,1 @@\n-\xff\r\n+\xfe\r\n"
        );
    }

    #[test]
    fn what_has_no_lines_or_hides_some_is_refused() {
        let binary = "diff --git a/f b/f\nBinary files a/f and b/f differ\n";
        let link = "diff --git a/f b/f\nnew file mode 120000\n--- /dev/null\n+++ b/f\n@@ -0,0 +1 @@\n+x\n";
        for patch in [binary, link, ""] {
            assert_eq!(
                built(patch, &[block(None, Some((1, 1)))], Way::Stage),
                Err(Refused::Whole)
            );
        }
        // The view left a change out of the hunk that is touched: nothing is made. Another hunk is free.
        let truth = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n-a\n-b \n+a\r\n+B\n@@ -9 +9 @@\n-i\n+I\n";
        let shown = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -2 +2 @@\n-b\n+B\n@@ -9 +9 @@\n-i\n+I\n";
        let try_block = |line| {
            let blocks = [block(Some((line, line)), Some((line, line)))];
            build(truth.as_bytes(), shown.as_bytes(), &blocks, Way::Stage).map(drop)
        };
        assert_eq!(try_block(2), Err(Refused::Hidden));
        assert_eq!(try_block(9), Ok(()));
    }
}
