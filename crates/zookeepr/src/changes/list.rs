//! `changes.list`: git's `--raw` names the files and their kinds; `--numstat` counts them without line endings, and
//! once with them, so that a file whose endings changed is known. Only such a file is read whole, to say how.

use std::collections::{HashMap, HashSet};
use std::thread;

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::files::{Against, Change, ChangeGroup, ChangeKind, Changes, EndingChange};
use zookeepr_proto::model::LineCount;

use super::parse::{self, Num, Raw, UNMERGED};
use super::{MAX_CHANGES, Range, new_lines, patch, runs, untracked};
use crate::git::view::{DIFF, View, succeeded};

/// The largest new file whose lines are counted, and what is read of all of them together.
const COUNT_FILE: usize = 4 * 1024 * 1024;
const COUNT_ALL: usize = 32 * 1024 * 1024;
/// The same for [`total`], which the status refresh runs.
const TOTAL_FILES: usize = 200;
const TOTAL_ALL: usize = 4 * 1024 * 1024;
/// Every line of a file.
const WHOLE: &str = "-U1000000000";

/// The counts of one `--numstat`, by path.
type Counts<'a> = HashMap<&'a str, Option<(u32, u32)>>;

/// What is still to be found out about an entry, once it is known to be answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Open {
    Nothing,
    /// Its line endings changed: from what to what.
    Endings,
    /// A new file: its lines.
    Lines,
    /// Unmerged: its lines against the last commit.
    Conflict,
}

fn kind(status: u8) -> ChangeKind {
    match status {
        b'A' | b'C' => ChangeKind::Added,
        b'M' => ChangeKind::Modified,
        b'D' => ChangeKind::Deleted,
        b'R' => ChangeKind::Renamed,
        UNMERGED => ChangeKind::Conflicted,
        _ => ChangeKind::Changed,
    }
}

fn change(group: ChangeGroup, path: &str, kind: ChangeKind) -> Change {
    Change {
        group,
        path: path.to_owned(),
        old_path: None,
        kind,
        added: None,
        removed: None,
        endings: None,
    }
}

fn counted(change: &mut Change, lines: Option<(u32, u32)>) {
    change.added = lines.map(|(added, _)| added);
    change.removed = lines.map(|(_, removed)| removed);
}

/// The entries of one comparison. `plain` counts endings too, `eol` does not, `shown` also not the spacing where that
/// is left out; a path one of them says nothing about has no line that differs for it.
fn assemble(
    group: ChangeGroup,
    raw: &[Raw<'_>],
    plain: &Counts<'_>,
    eol: &Counts<'_>,
    shown: Option<&Counts<'_>>,
    into: &mut Vec<(Change, Open)>,
) {
    let unmerged: HashSet<&str> = raw.iter().filter(|r| r.status == UNMERGED).map(|r| r.path).collect();
    for record in raw {
        if unmerged.contains(record.path) {
            if record.status == UNMERGED {
                into.push((change(group, record.path, ChangeKind::Conflicted), Open::Conflict));
            }
            continue;
        }
        let of = |counts: &Counts<'_>| counts.get(record.path).copied().unwrap_or(Some((0, 0)));
        let with_endings = of(plain);
        let without = with_endings.and(of(eol));
        let lines = without.and(shown.map_or(without, of));
        let endings = with_endings != without;
        // Spacing left out, and nothing else differs: not a change. A new mode is one.
        if shown.is_some()
            && record.status == b'M'
            && lines == Some((0, 0))
            && !endings
            && record.old_mode == record.new_mode
        {
            continue;
        }
        let mut entry = change(group, record.path, kind(record.status));
        entry.old_path = record.old_path.map(str::to_owned);
        counted(&mut entry, lines);
        into.push((entry, if endings { Open::Endings } else { Open::Nothing }));
    }
}

fn by_path<'a>(num: &[Num<'a>]) -> Counts<'a> {
    num.iter().map(|num| (num.path, num.lines)).collect()
}

/// The `--numstat` of `range` with `flags`, of `paths` or of all.
fn numstat(view: &View<'_>, range: &Range, flags: &[&str], paths: &[&str]) -> Result<(String, bool), ErrorBody> {
    let mut head = DIFF.to_vec();
    head.extend(["--no-color", "--numstat", "-z"]);
    head.extend_from_slice(flags);
    view.read(&range.command(&head, paths))
}

/// Adds what `range` finds to `into`; `true` where git's list was cut.
fn compare(
    view: &View<'_>,
    range: &Range,
    ignore_spacing: bool,
    into: &mut Vec<(Change, Open)>,
) -> Result<bool, ErrorBody> {
    // Each is a diff of every file: they run side by side, as far as the runner lets them.
    let (plain, eol, shown) = thread::scope(|scope| {
        let pass = |flags: &'static [&str]| scope.spawn(move || numstat(view, range, flags, &[]));
        let eol = pass(&["--ignore-cr-at-eol"]);
        let shown = ignore_spacing.then(|| pass(&["--ignore-cr-at-eol", "-w"]));
        let joined = |pass: thread::ScopedJoinHandle<'_, _>| {
            pass.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        };
        (numstat(view, range, &["--raw"], &[]), joined(eol), shown.map(joined))
    });
    let ((plain, cut), (eol, _)) = (plain?, eol?);
    let shown = shown.transpose()?;
    let records = parse::records(&plain);
    assemble(
        range.group,
        &records.raw,
        &by_path(&records.num),
        &by_path(&parse::records(&eol).num),
        shown
            .as_ref()
            .map(|(out, _)| by_path(&parse::records(out).num))
            .as_ref(),
        into,
    );
    Ok(cut)
}

/// The lines of the unmerged files against the last commit, markers included.
fn count_conflicts(view: &View<'_>, entries: &mut [(Change, Open)]) -> Result<(), ErrorBody> {
    let paths: Vec<&str> = entries
        .iter()
        .filter(|(_, open)| *open == Open::Conflict)
        .map(|(change, _)| change.path.as_str())
        .collect();
    let head = Range {
        group: ChangeGroup::Unstaged,
        args: Some("HEAD".into()),
    };
    let mut outputs = Vec::new();
    for run in runs(&paths) {
        outputs.push(numstat(view, &head, &["--ignore-cr-at-eol"], run)?.0);
    }
    let counts: HashMap<String, Option<(u32, u32)>> = outputs
        .iter()
        .flat_map(|out| parse::records(out).num)
        .map(|num| (num.path.to_owned(), num.lines))
        .collect();
    for (change, open) in entries {
        if *open == Open::Conflict {
            counted(change, counts.get(&change.path).copied().flatten());
        }
    }
    Ok(())
}

/// How the line endings of the entries of `range` that are marked changed, from the files whole.
fn find_endings(view: &View<'_>, range: &Range, entries: &mut [(Change, Open)]) -> Result<(), ErrorBody> {
    let mut paths = Vec::new();
    for (change, open) in entries.iter() {
        if change.group == range.group && *open == Open::Endings {
            paths.push(change.path.as_str());
            paths.extend(change.old_path.as_deref());
        }
    }
    let mut found: HashMap<String, EndingChange> = HashMap::new();
    for run in runs(&paths) {
        let mut head = DIFF.to_vec();
        head.extend(["--no-color", "--raw", "-z", "-p", WHOLE]);
        let (out, _) = view.read(&range.command(&head, run))?;
        let records = parse::records(&out);
        let mut sections = patch::endings(records.patch).into_iter();
        for record in &records.raw {
            let Some((old, new)) = sections.next() else { break };
            // A file that became a link has two, and no line endings to compare.
            if record.status == b'T' {
                sections.next();
            } else {
                found.insert(record.path.to_owned(), EndingChange(old, new));
            }
        }
    }
    for (change, open) in entries {
        if change.group == range.group && *open == Open::Endings {
            change.endings = found.get(&change.path).copied();
        }
    }
    Ok(())
}

/// Adds the new files git does not know to the group `group`.
fn add_untracked(view: &View<'_>, group: ChangeGroup, into: &mut Vec<(Change, Open)>) -> Result<bool, ErrorBody> {
    let (names, cut) = untracked(view, &[])?;
    // A file taken out of the index is still in the folder: against a branch it has its one entry already.
    let listed: HashSet<&str> = into
        .iter()
        .filter(|(change, _)| change.group == group)
        .map(|(change, _)| change.path.as_str())
        .collect();
    let new: Vec<(Change, Open)> = names
        .iter()
        .filter(|name| !listed.contains(name.as_str()))
        .map(|name| (change(group, name, ChangeKind::Added), Open::Lines))
        .collect();
    into.extend(new);
    Ok(cut)
}

/// What changed, by group, then by path.
///
/// # Errors
/// git's, or `bad_request` for a branch that is none.
pub fn list(view: &View<'_>, against: &Against, ignore_spacing: bool) -> Result<Changes, ErrorBody> {
    let ranges = Range::of(view, against)?;
    let mut entries = Vec::new();
    let mut more = false;
    for range in &ranges {
        more |= compare(view, range, ignore_spacing, &mut entries)?;
    }
    match against {
        Against::Commit => {
            // git names an unmerged path in both comparisons; it is not staged.
            entries.retain(|(change, open)| *open != Open::Conflict || change.group == ChangeGroup::Unstaged);
            more |= add_untracked(view, ChangeGroup::Unstaged, &mut entries)?;
        }
        // A branch: the ranges of anything else were refused.
        _ => {
            more |= add_untracked(view, ChangeGroup::Branch, &mut entries)?;
            let (unmerged, _) = view.read(&["ls-files", "-u", "-z"])?;
            let unmerged: HashSet<&str> = unmerged
                .split_terminator('\0')
                .filter_map(|record| record.split_once('\t'))
                .map(|(_, path)| path)
                .collect();
            for (change, _) in &mut entries {
                if unmerged.contains(change.path.as_str()) {
                    change.kind = ChangeKind::Conflicted;
                }
            }
        }
    }
    entries.sort_by(|(a, _), (b, _)| (a.group, &a.path).cmp(&(b.group, &b.path)));
    more |= entries.len() > MAX_CHANGES;
    entries.truncate(MAX_CHANGES);
    if entries.iter().any(|(_, open)| *open == Open::Conflict) {
        count_conflicts(view, &mut entries)?;
    }
    for range in &ranges {
        find_endings(view, range, &mut entries)?;
    }
    let (mut bytes, mut budget) = (Vec::new(), COUNT_ALL);
    for (change, open) in &mut entries {
        if *open == Open::Lines {
            let lines = new_lines(view, &change.path, COUNT_FILE.min(budget), &mut bytes);
            budget = budget.saturating_sub(bytes.len());
            counted(change, lines.map(|added| (added, 0)));
        }
    }
    Ok(Changes {
        files: entries.into_iter().map(|(change, _)| change).collect(),
        more,
    })
}

/// The lines of the files against the last commit, new files included; binary ones count for nothing.
///
/// # Errors
/// git's.
pub fn total(view: &View<'_>, new_files: bool) -> Result<LineCount, ErrorBody> {
    let range = |args: Option<&str>| Range {
        group: ChangeGroup::Unstaged,
        args: args.map(str::to_owned),
    };
    let mut outputs = Vec::new();
    let mut head = DIFF.to_vec();
    head.extend(["--no-color", "--numstat", "-z", "--ignore-cr-at-eol"]);
    let out = view.git(&range(Some("HEAD")).command(&head, &[]))?;
    if out.code == Some(0) {
        outputs.push(succeeded("diff", out)?.0);
    } else {
        // A branch without a commit: what is in the index, and what differs from it.
        for args in [Some("--cached"), None] {
            outputs.push(view.read(&range(args).command(&head, &[]))?.0);
        }
    }
    let mut total = LineCount::default();
    for (added, removed) in outputs
        .iter()
        .flat_map(|out| parse::records(out).num)
        .filter_map(|num| num.lines)
    {
        total.added = total.added.saturating_add(added);
        total.removed = total.removed.saturating_add(removed);
    }
    if new_files {
        let (names, _) = untracked(view, &[])?;
        let (mut bytes, mut budget) = (Vec::new(), TOTAL_ALL);
        for name in names.iter().take(TOTAL_FILES) {
            let lines = new_lines(view, name, budget, &mut bytes);
            budget = budget.saturating_sub(bytes.len());
            total.added = total.added.saturating_add(lines.unwrap_or(0));
        }
    }
    Ok(total)
}
